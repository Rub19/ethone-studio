//! L'agent : tourne en fond (icône près de l'horloge), sans interface graphique.
//! Hors partie il ne fait presque rien ; en partie il garde les dernières minutes en mémoire.

pub mod audio;
mod capture;
mod match_tape;
mod overlay;
pub mod ffmpeg;
pub mod save;
pub mod screencap;
mod upload;
pub mod win;

use crate::clipper::{Hit, Request, Scheduler};
use crate::detect::{self, Stop};
use crate::games::{self, Source};
use crate::ipc::{self, Command, Status};
use crate::mic_dsp::MicConfig;
use crate::settings::Settings;
use capture::{Recorder, ScreenDetectOpts, StartOptions};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use win::{Key, UiEvent};

enum Msg {
    Ui(UiEvent),
    Hit(Hit),
    Ipc(Command, Sender<Status>),
    Saved(Result<PathBuf, String>),
    Uploaded(PathBuf, Result<String, String>),
    Tick,
}

/// Le jeu en cours : un jeu connu, un exécutable ajouté à la main, ou un jeu reconnu tout seul
/// (plein écran et installé par une boutique de jeux).
#[derive(Clone, PartialEq)]
struct Current {
    id: String,
    name: String,
    /// Exécutable d'un jeu reconnu automatiquement.
    exe: Option<String>,
}

impl Current {
    fn known(id: String) -> Self {
        Self { name: games::name(&id).to_string(), id, exe: None }
    }
}

struct Agent {
    s: Settings,
    tx: Sender<Msg>,
    hwnd: isize,
    ff: Arc<Mutex<Option<PathBuf>>>,
    probe: Arc<Mutex<Option<ffmpeg::Probe>>>,
    preparing: Arc<Mutex<Option<(u64, u64)>>>,
    prep_error: Arc<Mutex<Option<String>>>,
    rec: Option<Recorder>,
    game: Option<Current>,
    detectors: Vec<Stop>,
    calibrate: Arc<AtomicBool>,
    mic_gate: audio::MicGate,
    /// Partie entière en cours d'enregistrement.
    tape: Option<match_tape::Tape>,
    /// Clips de la partie en cours, pour le montage des meilleurs moments.
    session_clips: Vec<PathBuf>,
    /// Jeu dont le montage attend la fin des sauvegardes.
    montage_for: Option<String>,
    threshold_bits: Arc<AtomicU32>,
    fallback_ddagrab: bool,
    hit_tx: Sender<Hit>,
    sched: Scheduler,
    /// Clips demandés au raccourci, enregistrés une seconde plus tard (le temps que l'encodeur rattrape).
    delayed: Vec<(Instant, Request)>,
    error: Option<String>,
    retry_at: Option<Instant>,
    paused: bool,
    last_scan: Instant,
    last_tip: String,
    last_clip: Option<String>,
    clips: u32,
    saving: u32,
    queue: upload::Queue,
    uploading: bool,
    /// Jeux installés hors de la liste (exécutable en minuscules → nom), relus de temps en temps.
    installed: Arc<Mutex<std::collections::HashMap<String, String>>>,
}

pub fn run() {
    let Some(_single) = win::Single::acquire() else { return };
    let (tx, rx) = mpsc::channel::<Msg>();

    let ui_tx = tx.clone();
    let (utx, urx) = mpsc::channel::<UiEvent>();
    std::thread::spawn(move || {
        for e in urx {
            if ui_tx.send(Msg::Ui(e)).is_err() {
                break;
            }
        }
    });
    let s = Settings::load();
    let Some(hwnd) = win::spawn(utx, keys(&s)) else { return };

    let ipc_tx = Mutex::new(tx.clone());
    if ipc::serve(move |cmd| {
        let (rtx, rrx) = mpsc::channel();
        let _ = ipc_tx.lock().map(|t| t.send(Msg::Ipc(cmd, rtx)));
        rrx.recv_timeout(Duration::from_secs(2)).unwrap_or_default()
    })
    .is_err()
    {
        return;
    }

    let tick = tx.clone();
    std::thread::spawn(move || {
        while tick.send(Msg::Tick).is_ok() {
            std::thread::sleep(Duration::from_millis(400));
        }
    });

    if let Some(steam) = win::steam_path() {
        detect::gsi::install(&steam);
    }
    win::set_autostart(s.autostart);

    let (htx, hrx) = mpsc::channel::<Hit>();
    let fwd = tx.clone();
    std::thread::spawn(move || {
        for h in hrx {
            if fwd.send(Msg::Hit(h)).is_err() {
                break;
            }
        }
    });

    let mut a = Agent {
        s,
        tx: tx.clone(),
        hwnd,
        ff: Arc::default(),
        probe: Arc::default(),
        preparing: Arc::default(),
        prep_error: Arc::default(),
        rec: None,
        game: None,
        detectors: Vec::new(),
        calibrate: Arc::default(),
        mic_gate: audio::MicGate::default(),
        tape: None,
        session_clips: Vec::new(),
        montage_for: None,
        threshold_bits: Arc::new(AtomicU32::new(0.82f32.to_bits())),
        fallback_ddagrab: false,
        hit_tx: htx,
        sched: Scheduler::default(),
        delayed: Vec::new(),
        error: None,
        retry_at: None,
        paused: false,
        last_scan: Instant::now() - Duration::from_secs(60),
        last_tip: String::new(),
        last_clip: None,
        clips: 0,
        saving: 0,
        queue: upload::Queue::load(),
        uploading: false,
        installed: Arc::default(),
    };
    let inst = a.installed.clone();
    std::thread::Builder::new()
        .name("jeux-installes".into())
        .spawn(move || {
            loop {
                let found = crate::installed_games::scan().extras.into_iter().map(|g| (g.exe_name.to_ascii_lowercase(), g.name)).collect();
                if let Ok(mut m) = inst.lock() {
                    *m = found;
                }
                std::thread::sleep(Duration::from_secs(30 * 60));
            }
        })
        .ok();
    a.set_ptt();
    a.prepare();
    a.event_loop(rx);
}

fn keys(s: &Settings) -> Vec<(Key, String)> {
    let h = &s.hotkeys;
    vec![
        (Key::Short, h.short.clone()),
        (Key::Long, h.long.clone()),
        (Key::Marker, h.marker.clone()),
        (Key::Calibrate, h.calibrate.clone()),
        (Key::Screenshot, h.screenshot.clone()),
        (Key::MicMute, h.mic_mute.clone()),
    ]
}

impl Agent {
    /// FFmpeg prêt (téléchargé si besoin) et encodeurs testés, en arrière-plan.
    fn prepare(&self) {
        let (ff, probe, prep, err) = (self.ff.clone(), self.probe.clone(), self.preparing.clone(), self.prep_error.clone());
        std::thread::spawn(move || {
            let p2 = prep.clone();
            match ffmpeg::ensure(move |a, b| {
                let _ = p2.lock().map(|mut p| *p = Some((a, b)));
            }) {
                Ok(path) => {
                    let pr = ffmpeg::probe(&path);
                    let _ = probe.lock().map(|mut p| *p = Some(pr));
                    let _ = ff.lock().map(|mut f| *f = Some(path));
                }
                Err(e) => {
                    let _ = err.lock().map(|mut x| *x = Some(e));
                }
            }
            let _ = prep.lock().map(|mut p| *p = None);
        });
    }

    fn event_loop(&mut self, rx: Receiver<Msg>) {
        while let Ok(msg) = rx.recv() {
            match msg {
                Msg::Tick => self.tick(),
                Msg::Hit(h) => self.on_hit(h),
                Msg::Ui(e) => match e {
                    UiEvent::Key(Key::Short) => self.clip_now(self.s.hotkeys.short_secs, "Clip"),
                    UiEvent::Key(Key::Long) => self.clip_now(self.s.hotkeys.long_secs, "Clip long"),
                    UiEvent::Key(Key::Marker) => self.mark(),
                    UiEvent::Key(Key::Calibrate) => self.calibrate.store(true, Ordering::Relaxed),
                    UiEvent::Key(Key::Screenshot) => self.screenshot(),
                    UiEvent::Key(Key::MicMute) => {
                        let muted = !self.mic_gate.muted.fetch_xor(true, Ordering::Relaxed);
                        if self.s.overlay {
                            overlay::show(if muted { "Micro coupé" } else { "Micro ouvert" }, if muted { "Ta voix n'est plus enregistrée" } else { "Ta voix est de nouveau enregistrée" });
                        }
                    }
                    UiEvent::OpenApp => win::open_app(),
                    UiEvent::ClipNow => self.clip_now(30, "Clip"),
                    UiEvent::MarkNow => self.mark(),
                    UiEvent::TogglePause => {
                        self.paused = !self.paused;
                        if self.paused {
                            self.stop_recording();
                        }
                        self.last_scan = Instant::now() - Duration::from_secs(60);
                    }
                    UiEvent::Quit => break,
                },
                Msg::Ipc(cmd, reply) => {
                    let quit = cmd == Command::Quit;
                    match cmd {
                        Command::Status | Command::Quit => {}
                        Command::Reload => self.reload(),
                        Command::RetryPrep => {
                            if let Ok(mut e) = self.prep_error.lock() {
                                *e = None;
                            }
                            self.prepare();
                        }
                        Command::Clip(n) => self.clip_now(n, "Clip"),
                        Command::Mark => self.mark(),
                        Command::Upload(p) => {
                            self.queue.push(PathBuf::from(p));
                        }
                    }
                    let _ = reply.send(self.status());
                    if quit {
                        break;
                    }
                }
                Msg::Saved(r) => {
                    self.saving = self.saving.saturating_sub(1);
                    match r {
                        Ok(p) => {
                            self.clips += 1;
                            if self.s.sound {
                                win::beep();
                            }
                            if self.s.cloud.enabled && self.s.cloud.upload == 0 {
                                self.queue.push(p.clone());
                            }
                            if self.game.is_some() || self.montage_for.is_some() {
                                self.session_clips.push(p.clone());
                            }
                            self.last_clip = Some(p.display().to_string());
                        }
                        Err(e) => self.error = Some(e),
                    }
                    self.maybe_montage();
                }
                Msg::Uploaded(p, r) => {
                    self.uploading = false;
                    if r.is_err() {
                        // On réessaiera plus tard (fin de la prochaine partie ou redémarrage).
                        self.queue.items.push(p);
                    }
                }
            }
        }
        self.stop_recording();
    }

    fn reload(&mut self) {
        let old = std::mem::replace(&mut self.s, Settings::load());
        if keys(&old) != keys(&self.s) {
            win::reload_keys(self.hwnd, keys(&self.s));
        }
        self.set_ptt();
        if old.autostart != self.s.autostart {
            win::set_autostart(self.s.autostart);
        }
        if old.capture_mode != self.s.capture_mode {
            self.fallback_ddagrab = false;
        }
        let (hwnd, detect_roi, _) = self.capture_target();
        if let Some(r) = &self.rec {
            if r.key != capture::key(&self.s, hwnd, detect_roi) {
                self.stop_recording();
            } else {
                r.set_keep(Duration::from_secs(u64::from(self.s.buffer_secs)));
                r.audio.update_mic(MicConfig {
                    denoise: self.s.mic_denoise,
                    gate_db: self.s.mic_gate_db,
                    gain_db: self.s.mic_gain_db,
                    enhance: self.s.mic_enhance,
                });
            }
        }
        // Les détecteurs repartent avec les nouveaux réglages (zones, pseudo…).
        self.detectors.clear();
        if let Some(g) = self.game.clone() {
            self.game = None;
            self.enter_game(g);
        }
        self.last_scan = Instant::now() - Duration::from_secs(60);
    }

    fn tick(&mut self) {
        let now = Instant::now();
        self.pump_tape();
        if now.duration_since(self.last_scan) >= Duration::from_secs(3) {
            self.last_scan = now;
            let found = self.detect_game();
            if found != self.game {
                if let Some(old) = self.game.take() {
                    self.leave_game(&old);
                }
                if let Some(g) = found {
                    self.enter_game(g);
                }
            }
            if let Some(r) = &self.rec
                && self.s.capture_mode == 0
                && !self.fallback_ddagrab
                && r.hwnd.is_none()
                && !self.game_exes().is_empty()
            {
                let (hwnd, detect_roi, _) = self.capture_target();
                if hwnd.is_some() && r.key != capture::key(&self.s, hwnd, detect_roi) {
                    self.stop_recording();
                }
            }
            let want = !self.paused && (self.game.is_some() || self.s.record_mode == 1);
            if want && self.rec.is_none() && self.retry_at.is_none_or(|t| now >= t) {
                self.start_recording();
            } else if !want && self.rec.is_some() {
                self.stop_recording();
            }
            if let Some(r) = &mut self.rec
                && let Err(e) = r.check()
            {
                let quick_fail = r.hwnd.is_some() && r.started_at.elapsed() < Duration::from_secs(5);
                self.rec = None;
                if quick_fail && !self.fallback_ddagrab {
                    self.fallback_ddagrab = true;
                    self.error = None;
                    self.retry_at = Some(now + Duration::from_secs(1));
                } else {
                    self.error = Some(e);
                    self.retry_at = Some(now + Duration::from_secs(10));
                }
            }
            self.pump_uploads();
            let tip = self.tip();
            if tip != self.last_tip {
                win::set_tip(self.hwnd, &tip);
                self.last_tip = tip;
            }
        }
        let (before, after) = self.windows();
        if let Some(req) = self.sched.due(now, before, after) {
            self.save(req);
        }
        let ready: Vec<Request> = {
            let (r, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.delayed).into_iter().partition(|(t, _)| *t <= now);
            self.delayed = keep;
            r.into_iter().map(|(_, q)| q).collect()
        };
        for q in ready {
            self.save(q);
        }
    }

    fn windows(&self) -> (Duration, Duration) {
        let (b, a) = if let Some(g) = &self.game {
            let gs = self.s.game(&g.id);
            (gs.before_secs.unwrap_or(self.s.before_secs), gs.after_secs.unwrap_or(self.s.after_secs))
        } else {
            (self.s.before_secs, self.s.after_secs)
        };
        (Duration::from_secs(u64::from(b)), Duration::from_secs(u64::from(a)))
    }

    fn detect_game(&self) -> Option<Current> {
        let mut exes: Vec<&str> = Vec::new();
        let mut ids: Vec<String> = Vec::new();
        for g in games::GAMES {
            if self.s.game(g.id).enabled {
                for &e in g.exes {
                    exes.push(e);
                    ids.push(g.id.to_string());
                }
            }
        }
        for x in &self.s.extra_games {
            let id = games::extra_id(x);
            if self.s.game(&id).enabled {
                exes.push(x.as_str());
                ids.push(id);
            }
        }
        // Un jeu reconnu tout seul le reste tant qu'il tourne, même en arrière-plan (Alt+Tab).
        let sticky = self.game.as_ref().filter(|g| g.exe.is_some());
        if let Some(g) = sticky
            && let Some(e) = &g.exe
        {
            exes.push(e.as_str());
            ids.push(String::new());
        }
        if let Some(idx) = win::first_running_index(&exes) {
            let id = ids.swap_remove(idx);
            return if id.is_empty() { sticky.cloned() } else { Some(Current::known(id)) };
        }
        if !self.s.auto_detect {
            return None;
        }
        let (exe, path) = win::fullscreen_foreground()?;
        let low = exe.to_ascii_lowercase();
        let listed = self.installed.lock().ok().and_then(|m| m.get(&low).cloned());
        if listed.is_none() && !win::is_game_path(&path) {
            return None;
        }
        let stem = games::extra_id(&low);
        if !self.s.game(&stem).enabled {
            return None;
        }
        let name = listed.unwrap_or_else(|| {
            let dir = std::path::Path::new(&path).parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned());
            dir.filter(|d| !matches!(d.to_ascii_lowercase().as_str(), "bin" | "win64" | "binaries" | "game" | "x64")).unwrap_or_else(|| exe.trim_end_matches(".exe").to_string())
        });
        Some(Current { id: stem, name, exe: Some(exe) })
    }

    fn game_exes(&self) -> Vec<String> {
        let Some(g) = &self.game else { return Vec::new() };
        if let Some(e) = &g.exe {
            return vec![e.clone()];
        }
        if let Some(game) = games::by_id(&g.id) {
            game.exes.iter().map(|s| (*s).to_string()).collect()
        } else {
            vec![format!("{}.exe", g.id)]
        }
    }

    fn capture_target(&self) -> (Option<isize>, Option<[f32; 4]>, Option<ScreenDetectOpts>) {
        let exes = self.game_exes();
        let refs: Vec<&str> = exes.iter().map(String::as_str).collect();
        let hwnd = if self.s.capture_mode == 0 && !self.fallback_ddagrab {
            win::find_window_for_exes(&refs)
        } else {
            None
        };
        let mut detect_roi = None;
        let mut detect_opts = None;
        if let Some(g) = &self.game
            && let Some(roi) = self.screen_roi(&g.id)
        {
            let gs = self.s.game(&g.id);
            self.threshold_bits.store(gs.sensitivity.clamp(0.5, 0.98).to_bits(), Ordering::Relaxed);
            detect_roi = Some(roi);
            detect_opts = Some(ScreenDetectOpts {
                game_id: g.id.clone(),
                roi,
                words: self.word_rules(&g.id),
                threshold: self.threshold_bits.clone(),
                calibrate: self.calibrate.clone(),
                hit_tx: self.hit_tx.clone(),
            });
        }
        (hwnd, detect_roi, detect_opts)
    }

    /// Bannières à lire pour ce jeu (le choix par moment est appliqué à l'arrivée, dans `on_hit`).
    fn word_rules(&self, id: &str) -> Vec<&'static games::Words> {
        let gs = self.s.game(id);
        match games::by_id(id) {
            Some(g) if gs.enabled && gs.auto_clip => g.words.iter().collect(),
            _ => Vec::new(),
        }
    }

    /// Zone surveillée à l'écran : jeux de la liste détectés à l'image, et tout jeu hors liste en auto-clip.
    fn screen_roi(&self, id: &str) -> Option<[f32; 4]> {
        let gs = self.s.game(id);
        match games::by_id(id) {
            Some(game) if game.source == Source::Screen => Some(gs.roi.unwrap_or(game.roi)),
            Some(_) => None,
            None if gs.enabled && gs.auto_clip => Some(gs.roi.unwrap_or(games::GENERIC_ROI)),
            None => None,
        }
    }

    fn enter_game(&mut self, g: Current) {
        self.fallback_ddagrab = false;
        let tx = self.hit_tx.clone();
        if games::by_id(&g.id).is_none()
            && let Some(roi) = self.screen_roi(&g.id)
            && self.ff.lock().ok().and_then(|f| f.as_ref().map(|_| ())).is_none()
        {
            let (stop, flag) = Stop::new();
            self.threshold_bits.store(self.s.game(&g.id).sensitivity.clamp(0.5, 0.98).to_bits(), Ordering::Relaxed);
            let det = screencap::ScreenDetector::new(g.id.clone(), roi, Vec::new(), self.threshold_bits.clone(), self.calibrate.clone(), tx.clone());
            screencap::spawn_gdi_fallback(self.s.monitor as usize, det, flag);
            self.detectors.push(stop);
        }
        if let Some(game) = games::by_id(&g.id) {
            let gs = self.s.game(game.id);
            let (stop, flag) = Stop::new();
            match game.source {
                Source::LiveClient => detect::lol::spawn(tx, flag),
                Source::Gsi => {
                    let _ = detect::gsi::spawn(tx, flag);
                }
                Source::StatsApi => detect::rl::spawn(tx, flag, gs.player.clone()),
                Source::Screen => {
                    self.threshold_bits.store(gs.sensitivity.clamp(0.5, 0.98).to_bits(), Ordering::Relaxed);
                    // Repli GDI tant que FFmpeg n'est pas encore démarré.
                    if self.ff.lock().ok().and_then(|f| f.as_ref().map(|_| ())).is_none() {
                        let det = screencap::ScreenDetector::new(game.id.into(), gs.roi.unwrap_or(game.roi), self.word_rules(game.id), self.threshold_bits.clone(), self.calibrate.clone(), tx);
                        screencap::spawn_gdi_fallback(self.s.monitor as usize, det, flag);
                    }
                }
            }
            self.detectors.push(stop);
        }
        self.game = Some(g);
    }

    fn leave_game(&mut self, old: &Current) {
        self.end_tape();
        self.detectors.clear();
        self.fallback_ddagrab = false;
        // Ce qui restait en attente part tout de suite.
        let (before, after) = self.windows();
        if let Some(req) = self.sched.due(Instant::now() + after, before, after) {
            self.save(req);
        }
        if self.s.montage {
            self.montage_for = Some(old.id.clone());
            self.maybe_montage();
        } else {
            self.session_clips.clear();
        }
        if self.s.cloud.enabled && self.s.cloud.upload == 0 {
            self.pump_uploads();
        }
    }

    /// Démarre, alimente ou clôt la partie entière.
    fn pump_tape(&mut self) {
        if self.s.full_match
            && self.tape.is_none()
            && let (Some(g), Some(r)) = (&self.game, &self.rec)
        {
            self.tape = match_tape::Tape::start(r, &g.id, &self.s);
        }
        let Some(t) = &mut self.tape else { return };
        match &self.rec {
            Some(r) if t.same_recorder(r) && self.s.full_match => t.pump(r, false),
            _ => self.end_tape(),
        }
    }

    fn end_tape(&mut self) {
        let ff = self.ff.lock().ok().and_then(|f| f.clone());
        if let (Some(t), Some(ff)) = (self.tape.take(), ff) {
            t.finish(self.rec.as_ref(), ff, self.s.clone());
        }
    }

    /// Une fois la partie finie et ses clips enregistrés, les met bout à bout.
    fn maybe_montage(&mut self) {
        if self.saving > 0 || !self.delayed.is_empty() {
            return;
        }
        let Some(game) = self.montage_for.take() else { return };
        let clips = std::mem::take(&mut self.session_clips);
        let Some(ff) = self.ff.lock().ok().and_then(|f| f.clone()) else { return };
        if clips.len() < 2 {
            return;
        }
        let s = self.s.clone();
        std::thread::Builder::new()
            .name("montage".into())
            .spawn(move || {
                let _ = match_tape::montage(&ff, &clips, &game, &s);
            })
            .ok();
    }

    fn start_recording(&mut self) {
        let ff = self.ff.lock().ok().and_then(|f| f.clone());
        let probe = self.probe.lock().ok().and_then(|p| p.clone());
        let (Some(ff), Some(probe)) = (ff, probe) else { return };
        let (hwnd, _, detect_screen) = self.capture_target();
        let opts = StartOptions { game_exes: self.game_exes(), hwnd, detect_screen, mic_gate: self.mic_gate.clone() };
        match Recorder::start(&ff, &probe, &self.s, opts) {
            Ok(r) => {
                if !r.audio.errors.is_empty() {
                    self.error = Some(r.audio.errors.join(" · "));
                } else {
                    self.error = None;
                }
                self.rec = Some(r);
                self.retry_at = None;
            }
            Err(e) => {
                self.error = Some(e);
                self.retry_at = Some(Instant::now() + Duration::from_secs(30));
            }
        }
    }

    fn stop_recording(&mut self) {
        self.rec = None;
    }

    fn on_hit(&mut self, h: Hit) {
        let Some(g) = &self.game else { return };
        if h.game != g.id || !self.s.wants(&h.game, &h.event) {
            return;
        }
        if let Some(t) = &mut self.tape {
            t.mark(h.at, &h.label);
        }
        let (before, after) = self.windows();
        let merge = Duration::from_secs(u64::from(self.s.merge_secs));
        if let Some(req) = self.sched.hit(h, merge, before, after) {
            self.save(req);
        }
    }

    fn mark(&mut self) {
        let game = self.game.as_ref().map_or_else(|| "pc".to_string(), |g| g.id.clone());
        let h = Hit { game, event: "marker".into(), label: "Marqueur".into(), weight: 1, kill: false, at: Instant::now() };
        if let Some(t) = &mut self.tape {
            t.mark(h.at, &h.label);
        }
        let (before, after) = self.windows();
        if let Some(req) = self.sched.hit(h, Duration::from_secs(u64::from(self.s.merge_secs)), before, after) {
            self.save(req);
        }
    }

    /// Touche d'appuyer-pour-parler lue par le flux micro (0 = micro toujours ouvert).
    fn set_ptt(&self) {
        let vk = if self.s.mic_ptt { win::parse_hotkey(&self.s.hotkeys.ptt).map_or(0, |(_, vk)| vk) } else { 0 };
        self.mic_gate.ptt_vk.store(vk, Ordering::Relaxed);
    }

    /// Capture d'écran : dernière image enregistrée, ou l'écran lui-même si rien ne tourne.
    fn screenshot(&mut self) {
        let ts = self.rec.as_ref().and_then(|r| r.snapshot(Instant::now() - Duration::from_secs(3), Instant::now())).map(|s| {
            let secs = s.end.saturating_duration_since(s.start).as_secs_f32();
            (s.ts, secs)
        });
        let ff = self.ff.lock().ok().and_then(|f| f.clone());
        let game = self.game.as_ref().map_or_else(|| "PC".to_string(), |g| g.name.clone());
        let s = self.s.clone();
        std::thread::Builder::new()
            .name("capture".into())
            .spawn(move || {
                let r = save::screenshot(ff.as_deref(), ts, &game, &s);
                if r.is_ok() {
                    if s.sound {
                        win::beep();
                    }
                    if s.overlay {
                        overlay::show("Capture d'écran enregistrée", &game);
                    }
                }
            })
            .ok();
    }

    fn clip_now(&mut self, secs: u32, label: &str) {
        let now = Instant::now();
        let game = self.game.as_ref().map_or_else(|| "pc".to_string(), |g| g.id.clone());
        let req = Request { game, label: label.into(), from: now - Duration::from_secs(u64::from(secs)), to: now, marks: vec![(now, label.into())] };
        self.delayed.push((now + Duration::from_millis(800), req));
    }

    fn save(&mut self, req: Request) {
        let (Some(rec), Some(ff)) = (&self.rec, self.ff.lock().ok().and_then(|f| f.clone())) else { return };
        let Some(snap) = rec.snapshot(req.from, req.to) else { return };
        let game = self.game.as_ref().filter(|g| g.id == req.game).map_or(req.game, |g| g.name.clone());
        let label = req.label.clone();
        let job = save::Job { snap, game, label: req.label, marks: req.marks };
        let (s, tx) = (self.s.clone(), self.tx.clone());
        self.saving += 1;
        std::thread::Builder::new()
            .name("sauvegarde".into())
            .spawn(move || {
                let r = save::save(&ff, job, &s);
                if r.is_ok() && s.overlay {
                    overlay::show("Clip enregistré", &label);
                }
                let _ = tx.send(Msg::Saved(r));
            })
            .ok();
    }

    fn pump_uploads(&mut self) {
        // Pas d'envoi en pleine partie : la bande passante reste au jeu.
        if self.uploading || self.game.is_some() || !self.s.cloud.enabled || self.s.cloud.key.is_empty() {
            return;
        }
        let Some(p) = self.queue.take() else { return };
        if !p.is_file() {
            return;
        }
        self.uploading = true;
        let (s, tx) = (self.s.clone(), self.tx.clone());
        std::thread::spawn(move || {
            let r = upload::upload(&p, &s);
            let _ = tx.send(Msg::Uploaded(p, r));
        });
    }

    fn tip(&self) -> String {
        match (&self.rec, &self.game) {
            _ if self.paused => "Ethone Clip · en pause".into(),
            (Some(r), Some(g)) => format!("Ethone Clip · enregistre {} · {} s", g.name, r.buffered().0.as_secs()),
            (Some(_), None) => "Ethone Clip · enregistre".into(),
            _ => "Ethone Clip · en veille".into(),
        }
    }

    fn status(&self) -> Status {
        let preparing = self.preparing.lock().ok().and_then(|p| *p);
        let prep_error = self.prep_error.lock().ok().and_then(|e| e.clone());
        let (buffered, bytes) = self.rec.as_ref().map(|r| r.buffered()).unwrap_or_default();
        let state = if self.paused {
            "pause"
        } else if preparing.is_some() {
            "prepare"
        } else if self.rec.is_some() {
            "enregistre"
        } else if prep_error.is_some() || self.error.is_some() {
            "erreur"
        } else {
            "veille"
        };
        Status {
            state: state.into(),
            game: self.game.as_ref().map(|g| g.name.clone()),
            auto_game: self.game.as_ref().is_some_and(|g| g.exe.is_some()),
            buffered_secs: buffered.as_secs_f32(),
            buffer_mb: bytes as f32 / 1_048_576.0,
            encoder: self.rec.as_ref().map(|r| r.encoder.label()).unwrap_or_default(),
            error: prep_error.or_else(|| self.error.clone()),
            preparing,
            last_clip: self.last_clip.clone(),
            clips_session: self.clips,
            uploads_pending: self.queue.items.len() as u32 + u32::from(self.uploading),
            mic_level: self.rec.as_ref().map_or(0.0, |r| r.audio.mic_peak()),
            game_level: self.rec.as_ref().map_or(0.0, |r| r.audio.game_peak()),
            discord_level: self.rec.as_ref().map_or(0.0, |r| r.audio.discord_peak()),
            active_tracks: self.rec.as_ref().map(|r| r.audio.track_names()).unwrap_or_default(),
            version: env!("CARGO_PKG_VERSION").into(),
        }
    }
}
