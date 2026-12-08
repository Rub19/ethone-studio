//! Capture audio séparée via WASAPI :
//! - son du jeu : boucle de processus sur l'exécutable du jeu, ou tout le PC sauf le chat vocal ;
//! - Discord / chat vocal : boucle de processus séparée (suivi dynamique si Discord démarre en partie) ;
//! - micro : entrée choisie (ou par défaut) passée dans la chaîne DSP (RNNoise + gate + gain + limiteur),
//!   coupée au raccourci ou ouverte seulement pendant l'appui (appuyer-pour-parler).

use super::win;
use crate::mic_dsp::{self, MicChain, MicConfig};
use crate::ring::PcmRing;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use wasapi::{AudioClient, DeviceEnumerator, Direction, SampleType, StreamMode, WasapiError, WaveFormat, initialize_mta};

pub type Ring = Arc<Mutex<PcmRing>>;

const GAME_RATE: u32 = 48_000;
const GAME_CHANNELS: u16 = 2;

pub struct AudioConfig {
    pub keep: Duration,
    pub game: bool,
    pub game_exes: Vec<String>,
    /// Tout le son du PC (musique, navigateur…) au lieu du seul jeu, toujours sans le chat vocal.
    pub whole_pc: bool,
    pub discord: bool,
    pub chat_exes: Vec<String>,
    pub mic: bool,
    pub mic_cfg: MicConfig,
    pub mic_device: String,
    pub mic_gate: MicGate,
}

/// Micro coupé, et touche d'appuyer-pour-parler (0 = micro toujours ouvert). Partagé avec l'agent.
#[derive(Clone, Default)]
pub struct MicGate {
    pub muted: Arc<AtomicBool>,
    pub ptt_vk: Arc<AtomicU32>,
}

impl MicGate {
    fn open(&self) -> bool {
        if self.muted.load(Ordering::Relaxed) {
            return false;
        }
        let vk = self.ptt_vk.load(Ordering::Relaxed);
        vk == 0 || unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk as i32) } < 0
    }
}

/// Micros branchés : identifiant Windows et nom.
pub fn list_mics() -> Vec<(String, String)> {
    let _ = initialize_mta();
    let Ok(e) = DeviceEnumerator::new() else { return Vec::new() };
    let Ok(col) = e.get_device_collection(Direction::Capture) else { return Vec::new() };
    (&col).into_iter().flatten().filter_map(|d| Some((d.get_id().ok()?, d.get_friendlyname().ok()?))).collect()
}

pub struct Capture {
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
    pub game: Option<Ring>,
    pub discord: Option<Ring>,
    pub mic: Option<Ring>,
    pub mic_cfg: Arc<Mutex<MicConfig>>,
    pub mic_level: Arc<AtomicU32>,
    pub game_level: Arc<AtomicU32>,
    pub discord_level: Arc<AtomicU32>,
    pub errors: Vec<String>,
}

/// Crête lissée d'un bloc d'échantillons, rangée dans `level` (0..1).
fn store_level(level: &AtomicU32, smoothed: &mut f32, samples: &[f32]) {
    let peak = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    *smoothed = peak.max(*smoothed * 0.85);
    level.store(smoothed.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
}

/// Écrit dans l'anneau et met à jour le niveau affiché.
fn sink(ring: Ring, level: Arc<AtomicU32>) -> impl FnMut(&[f32]) {
    let mut smoothed = 0.0f32;
    move |samples| {
        store_level(&level, &mut smoothed, samples);
        if let Ok(mut g) = ring.lock() {
            g.push(samples, Instant::now());
        }
    }
}

impl Capture {
    pub fn update_mic(&self, cfg: MicConfig) {
        if let Ok(mut g) = self.mic_cfg.lock() {
            *g = cfg;
        }
    }

    pub fn mic_peak(&self) -> f32 {
        f32::from_bits(self.mic_level.load(Ordering::Relaxed))
    }

    pub fn game_peak(&self) -> f32 {
        f32::from_bits(self.game_level.load(Ordering::Relaxed))
    }

    pub fn discord_peak(&self) -> f32 {
        f32::from_bits(self.discord_level.load(Ordering::Relaxed))
    }

    pub fn track_names(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.game.is_some() {
            out.push("Jeu".into());
        }
        if self.discord.is_some() {
            out.push("Discord".into());
        }
        if self.mic.is_some() {
            out.push("Micro".into());
        }
        out
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

pub fn start(cfg: AudioConfig) -> Capture {
    let stop = Arc::new(AtomicBool::new(false));
    let mic_cfg = Arc::new(Mutex::new(cfg.mic_cfg));
    let mic_level = Arc::new(AtomicU32::new(0.0f32.to_bits()));
    let mut c = Capture {
        stop: stop.clone(),
        threads: Vec::new(),
        game: None,
        discord: None,
        mic: None,
        mic_cfg: mic_cfg.clone(),
        mic_level: mic_level.clone(),
        game_level: Arc::new(AtomicU32::new(0)),
        discord_level: Arc::new(AtomicU32::new(0)),
        errors: Vec::new(),
    };

    let mut system_loopback = false;
    if cfg.game {
        let ring = Arc::new(Mutex::new(PcmRing::new(GAME_RATE, GAME_CHANNELS, cfg.keep + Duration::from_secs(5))));
        let chat = if cfg.discord { cfg.chat_exes.clone() } else { Vec::new() };
        match start_game_stream(ring.clone(), &cfg.game_exes, cfg.whole_pc, chat, c.game_level.clone(), stop.clone()) {
            Ok((h, fallback)) => {
                system_loopback = fallback;
                c.threads.push(h);
                c.game = Some(ring);
            }
            Err(e) => c.errors.push(format!("son du jeu : {e}")),
        }
    }

    // Si le son du jeu capte déjà toute la sortie système, Discord est déjà dedans.
    if cfg.discord && !system_loopback && !cfg.chat_exes.is_empty() {
        let ring = Arc::new(Mutex::new(PcmRing::new(GAME_RATE, GAME_CHANNELS, cfg.keep + Duration::from_secs(5))));
        let h = start_discord_watcher(ring.clone(), cfg.chat_exes.clone(), c.discord_level.clone(), stop.clone());
        c.threads.push(h);
        c.discord = Some(ring);
    }

    if cfg.mic {
        let ring = Arc::new(Mutex::new(PcmRing::new(mic_dsp::TARGET_RATE, 1, cfg.keep + Duration::from_secs(5))));
        match start_mic_stream(ring.clone(), mic_cfg, mic_level, cfg.mic_device, cfg.mic_gate, stop) {
            Ok(h) => {
                c.threads.push(h);
                c.mic = Some(ring);
            }
            Err(e) => c.errors.push(format!("micro : {e}")),
        }
    }

    c
}

fn start_game_stream(ring: Ring, game_exes: &[String], whole_pc: bool, chat_exes: Vec<String>, level: Arc<AtomicU32>, stop: Arc<AtomicBool>) -> Result<(JoinHandle<()>, bool), String> {
    let exes = game_exes.to_vec();
    let (tx, rx) = mpsc::channel::<Result<bool, String>>();
    let h = std::thread::Builder::new()
        .name("audio-jeu".into())
        .spawn(move || {
            let _ = initialize_mta();
            let fmt = WaveFormat::new(32, 32, SampleType::Float, GAME_RATE as usize, usize::from(GAME_CHANNELS), None);
            let mut push = sink(ring, level);

            // 1. Le jeu seul (boucle de processus, Windows 10 20348+ / Windows 11).
            let refs: Vec<&str> = exes.iter().map(String::as_str).collect();
            if !whole_pc
                && let Some(pid) = win::root_pid_for_exes(&refs)
                && let Ok(mut client) = AudioClient::new_application_loopback_client(pid, true)
                && init_and_run_init(&mut client, &fmt, 400_000).is_ok()
            {
                let _ = tx.send(Ok(false));
                run_client_loop(client, &stop, &mut push);
                return;
            }

            // 2. Tout le PC sauf le chat vocal, qui garde sa propre piste.
            // ponytail: le chat lancé après le début de l'enregistrement reste dans cette piste jusqu'au jeu suivant.
            let chat: Vec<&str> = chat_exes.iter().map(String::as_str).collect();
            let excluded = win::root_pid_for_exes(&chat).unwrap_or_else(std::process::id);
            if let Ok(mut client) = AudioClient::new_application_loopback_client(excluded, false)
                && init_and_run_init(&mut client, &fmt, 400_000).is_ok()
            {
                let _ = tx.send(Ok(false));
                run_client_loop(client, &stop, &mut push);
                return;
            }

            // 3. Windows trop ancien : toute la sortie par défaut (le chat vocal compris).
            match open_default_device(Direction::Render, &fmt) {
                Ok(client) => {
                    let _ = tx.send(Ok(true));
                    run_client_loop(client, &stop, &mut push);
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                }
            }
        })
        .map_err(|e| e.to_string())?;
    let fallback = rx.recv().map_err(|_| "initialisation audio interrompue".to_string())??;
    Ok((h, fallback))
}

fn start_discord_watcher(ring: Ring, chat_exes: Vec<String>, level: Arc<AtomicU32>, stop: Arc<AtomicBool>) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name("audio-discord".into())
        .spawn(move || {
            let _ = initialize_mta();
            let fmt = WaveFormat::new(32, 32, SampleType::Float, GAME_RATE as usize, usize::from(GAME_CHANNELS), None);
            let mut push = sink(ring, level.clone());
            while !stop.load(Ordering::Relaxed) {
                let refs: Vec<&str> = chat_exes.iter().map(String::as_str).collect();
                if let Some(pid) = win::root_pid_for_exes(&refs)
                    && let Ok(mut client) = AudioClient::new_application_loopback_client(pid, true)
                    && init_and_run_init(&mut client, &fmt, 400_000).is_ok()
                {
                    run_client_loop(client, &stop, &mut push);
                }
                level.store(0, Ordering::Relaxed);
                for _ in 0..30 {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        })
        .expect("thread audio-discord")
}

fn start_mic_stream(ring: Ring, mic_cfg: Arc<Mutex<MicConfig>>, mic_level: Arc<AtomicU32>, device: String, gate: MicGate, stop: Arc<AtomicBool>) -> Result<JoinHandle<()>, String> {
    let (tx, rx) = mpsc::channel::<Result<(), String>>();
    let h = std::thread::Builder::new()
        .name("audio-micro".into())
        .spawn(move || {
            let _ = initialize_mta();
            let fmt = WaveFormat::new(32, 32, SampleType::Float, mic_dsp::TARGET_RATE as usize, 1, None);
            let client = match open_device(Direction::Capture, &device, &fmt) {
                Ok(c) => {
                    let _ = tx.send(Ok(()));
                    c
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                    return;
                }
            };
            let initial = mic_cfg.lock().map(|g| *g).unwrap_or_default();
            let mut chain = MicChain::new(mic_dsp::TARGET_RATE, 1, initial);
            let mut last_cfg = initial;
            let mut smoothed_peak = 0.0f32;
            run_client_loop(client, &stop, |samples| {
                if let Ok(g) = mic_cfg.lock()
                    && *g != last_cfg
                {
                    last_cfg = *g;
                    chain.set_config(*g);
                }
                let processed = chain.process_into(samples);
                let silence;
                let processed = if gate.open() {
                    processed
                } else {
                    silence = vec![0.0; processed.len()];
                    &silence[..]
                };
                if !processed.is_empty() {
                    store_level(&mic_level, &mut smoothed_peak, processed);
                    if let Ok(mut g) = ring.lock() {
                        g.push(processed, Instant::now());
                    }
                }
            });
            mic_level.store(0.0f32.to_bits(), Ordering::Relaxed);
        })
        .map_err(|e| e.to_string())?;
    rx.recv().map_err(|_| "initialisation micro interrompue".to_string())??;
    Ok(h)
}

fn open_default_device(dir: Direction, fmt: &WaveFormat) -> Result<AudioClient, String> {
    open_device(dir, "", fmt)
}

/// Périphérique `id`, ou celui par défaut si `id` est vide ou débranché.
fn open_device(dir: Direction, id: &str, fmt: &WaveFormat) -> Result<AudioClient, String> {
    let enumerator = DeviceEnumerator::new().map_err(|e| e.to_string())?;
    let chosen = (!id.is_empty()).then(|| enumerator.get_device(id).ok()).flatten();
    let device = match chosen {
        Some(d) => d,
        None => enumerator.get_default_device(dir).map_err(|e| e.to_string())?,
    };
    let mut client = device.get_iaudioclient().map_err(|e| e.to_string())?;
    let (_, min_time) = client.get_device_period().unwrap_or((200_000, 100_000));
    init_and_run_init(&mut client, fmt, min_time).map_err(|e| e.to_string())?;
    Ok(client)
}

fn init_and_run_init(client: &mut AudioClient, fmt: &WaveFormat, buffer_duration_hns: i64) -> Result<(), WasapiError> {
    let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns };
    client.initialize_client(fmt, Direction::Capture, mode, None)
}

fn run_client_loop(client: AudioClient, stop: &AtomicBool, mut on_samples: impl FnMut(&[f32])) {
    let Ok(h_event) = client.set_get_eventhandle() else { return };
    let Ok(capture) = client.get_audiocaptureclient() else { return };
    if client.start_stream().is_err() {
        return;
    }
    let mut bytes = VecDeque::<u8>::with_capacity(16_384);
    let mut floats = Vec::<f32>::with_capacity(4_096);
    while !stop.load(Ordering::Relaxed) {
        loop {
            match capture.get_next_packet_size() {
                Ok(Some(0)) | Ok(None) => break,
                Ok(Some(_)) => {
                    if capture.read_from_device_to_deque(&mut bytes).is_err() {
                        let _ = client.stop_stream();
                        return;
                    }
                }
                Err(_) => {
                    // Certains pilotes loopback ne supportent pas GetNextPacketSize : tentative de lecture directe.
                    let _ = capture.read_from_device_to_deque(&mut bytes);
                    break;
                }
            }
        }
        if !bytes.is_empty() {
            let slice = bytes.make_contiguous();
            let usable = slice.len() / 4 * 4;
            floats.clear();
            for chunk in slice[..usable].chunks_exact(4) {
                floats.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            }
            if !floats.is_empty() {
                on_samples(&floats);
            }
            bytes.drain(..usable);
        }
        match h_event.wait_for_event(250) {
            Ok(()) | Err(WasapiError::EventTimeout) => {}
            Err(_) => break,
        }
    }
    let _ = client.stop_stream();
}
