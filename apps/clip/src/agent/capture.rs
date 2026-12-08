//! L'enregistreur : un processus FFmpeg dont la sortie remplit le tampon vidéo, plus les flux audio séparés
//! et la branche de détection d'écran optionnelle.

use super::audio::{self, AudioConfig};
use super::ffmpeg::{self, Encoder, Probe, RecordTarget};
use super::screencap::{self, ScreenDetector};
use crate::clipper::Hit;
use crate::mic_dsp::MicConfig;
use crate::ring::VideoRing;
use crate::settings::Settings;
use std::io::{BufRead, BufReader, Read};
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct Recorder {
    child: Child,
    detect_stop: Arc<AtomicBool>,
    pub video: Arc<Mutex<VideoRing>>,
    /// Copie du flux vidéo pour la partie entière, quand elle est demandée.
    pub tape: Arc<Mutex<Option<std::io::BufWriter<std::fs::File>>>>,
    pub audio: audio::Capture,
    pub encoder: Encoder,
    pub hwnd: Option<isize>,
    pub started_at: Instant,
    last_error: Arc<Mutex<String>>,
    /// Paramètres qui demandent de relancer FFmpeg s'ils changent.
    pub key: String,
}

pub struct Snapshot {
    pub start: Instant,
    pub end: Instant,
    pub ts: Vec<u8>,
    pub game: Option<(Vec<i16>, u32, u16)>,
    pub discord: Option<(Vec<i16>, u32, u16)>,
    pub mic: Option<(Vec<i16>, u32, u16)>,
}

pub struct StartOptions {
    pub game_exes: Vec<String>,
    pub hwnd: Option<isize>,
    pub detect_screen: Option<ScreenDetectOpts>,
    pub mic_gate: audio::MicGate,
}

pub struct ScreenDetectOpts {
    pub game_id: String,
    pub roi: [f32; 4],
    pub words: Vec<&'static crate::games::Words>,
    pub threshold: Arc<AtomicU32>,
    pub calibrate: Arc<AtomicBool>,
    pub hit_tx: Sender<Hit>,
}

pub fn key(s: &Settings, hwnd: Option<isize>, detect_roi: Option<[f32; 4]>) -> String {
    let roi = detect_roi.map(|r| format!("{:.3},{:.3},{:.3},{:.3}", r[0], r[1], r[2], r[3])).unwrap_or_default();
    format!(
        "{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{:?}:{}:{}",
        s.fps, s.height, s.codec, s.encoder, s.bitrate_mbps, s.capture_mode, s.monitor, s.capture_cursor, s.software_fallback, s.audio_game, s.audio_whole_pc, s.audio_discord, s.audio_mic, hwnd, roi, s.mic_device
    )
}

impl Recorder {
    pub fn start(ff: &Path, probe: &Probe, s: &Settings, opts: StartOptions) -> Result<Self, String> {
        let encoder = ffmpeg::pick(probe, s).ok_or("aucun encodeur matériel disponible (NVIDIA, AMD ou Intel)")?;
        let detect_stop = Arc::new(AtomicBool::new(false));
        let mut target = RecordTarget { hwnd: opts.hwnd, detect: None };

        let mut detect_listener = None;
        let mut detect_opts = opts.detect_screen;
        if let Some(ref d) = detect_opts
            && let Ok(listener) = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            && let Ok(addr) = listener.local_addr()
        {
            target.detect = Some((addr, d.roi));
            detect_listener = Some(listener);
        }

        let mut child = ffmpeg::command_low_prio(ff)
            .args(ffmpeg::record_args(&encoder, probe, s, &target))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("FFmpeg : {e}"))?;

        if let (Some(listener), Some(d)) = (detect_listener, detect_opts.take()) {
            let det = ScreenDetector::new(d.game_id, d.roi, d.words, d.threshold, d.calibrate, d.hit_tx);
            screencap::spawn_ffmpeg_consumer(listener, det, detect_stop.clone());
        }

        let keep = Duration::from_secs(u64::from(s.buffer_secs.clamp(10, 600)));
        let video = Arc::new(Mutex::new(VideoRing::new(keep)));
        let mut out = child.stdout.take().ok_or("sortie FFmpeg")?;
        let v = video.clone();
        let tape: Arc<Mutex<Option<std::io::BufWriter<std::fs::File>>>> = Arc::default();
        let tp = tape.clone();
        std::thread::Builder::new()
            .name("video".into())
            .spawn(move || {
                let mut buf = vec![0u8; 256 * 1024];
                while let Ok(n) = out.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let now = Instant::now();
                    if let Ok(mut r) = v.lock() {
                        r.push(&buf[..n], now);
                    }
                    if let Ok(mut t) = tp.lock()
                        && let Some(f) = t.as_mut()
                        && std::io::Write::write_all(f, &buf[..n]).is_err()
                    {
                        *t = None;
                    }
                }
            })
            .map_err(|e| e.to_string())?;

        let last_error = Arc::new(Mutex::new(String::new()));
        if let Some(err) = child.stderr.take() {
            let le = last_error.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    if let Ok(mut l) = le.lock() {
                        *l = line;
                    }
                }
            });
        }

        let audio = audio::start(AudioConfig {
            keep,
            game: s.audio_game,
            game_exes: opts.game_exes,
            whole_pc: s.audio_whole_pc,
            discord: s.audio_discord,
            chat_exes: s.effective_chat_apps().into_iter().map(str::to_string).collect(),
            mic: s.audio_mic,
            mic_cfg: MicConfig { denoise: s.mic_denoise, gate_db: s.mic_gate_db, gain_db: s.mic_gain_db, enhance: s.mic_enhance },
            mic_device: s.mic_device.clone(),
            mic_gate: opts.mic_gate,
        });

        let roi = target.detect.map(|(_, r)| r);
        Ok(Self {
            child,
            detect_stop,
            video,
            tape,
            audio,
            encoder,
            hwnd: opts.hwnd,
            started_at: Instant::now(),
            last_error,
            key: key(s, opts.hwnd, roi),
        })
    }

    /// `Err` si FFmpeg s'est arrêté (écran débranché, fenêtre fermée, pilote…).
    pub fn check(&mut self) -> Result<(), String> {
        if let Ok(None) = self.child.try_wait() {
            return Ok(());
        }
        let e = self.last_error.lock().map(|e| e.clone()).unwrap_or_default();
        Err(if e.is_empty() { "l'enregistreur s'est arrêté".into() } else { e })
    }

    pub fn set_keep(&self, keep: Duration) {
        if let Ok(mut v) = self.video.lock() {
            v.set_keep(keep);
        }
    }

    pub fn buffered(&self) -> (Duration, usize) {
        self.video.lock().map(|v| (v.buffered(Instant::now()), v.bytes())).unwrap_or_default()
    }

    pub fn snapshot(&self, from: Instant, to: Instant) -> Option<Snapshot> {
        let (start, ts) = self.video.lock().ok()?.snapshot(from, to)?;
        if ts.len() < 188 * 50 {
            return None;
        }
        let end = to.min(Instant::now());
        let pcm = |r: &Option<audio::Ring>| r.as_ref().and_then(|r| r.lock().ok().map(|g| (g.snapshot(start, end), g.rate, g.channels)));
        Some(Snapshot {
            start,
            end,
            ts,
            game: pcm(&self.audio.game),
            discord: pcm(&self.audio.discord),
            mic: pcm(&self.audio.mic),
        })
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.detect_stop.store(true, Ordering::Relaxed);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
