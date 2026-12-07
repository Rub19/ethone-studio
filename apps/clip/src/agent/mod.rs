//! L'agent : tourne en fond (icône près de l'horloge), sans interface graphique.
//! Hors partie il ne fait presque rien ; en partie il garde les dernières minutes en mémoire.

mod audio;
mod capture;
mod ffmpeg;
mod save;
mod screencap;
mod upload;
pub mod win;

use crate::clipper::{Hit, Request, Scheduler};
use crate::detect::{self, Stop};
use crate::games::{self, Source};
use crate::ipc::{self, Command, Status};
use crate::settings::Settings;
use capture::Recorder;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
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

/// Le jeu en cours : un jeu connu, ou un exécutable ajouté à la main.
#[derive(Clone, PartialEq)]
struct Current {
    id: String,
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
    sched: Scheduler,
    /// Clips demandés au raccourci, enregistrés une seconde plus tard (le temps que l'encodeur rattrape).
    delayed: Vec<(Instant, Request)>,
    error: Option<String>,
    retry_at: Option<Instant>,
    paused: bool,
    last_scan: Instant,
    last_clip: Option<String>,
    clips: u32,
    saving: u32,
    queue: upload::Queue,
    uploading: bool,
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
        sched: Scheduler::default(),
        delayed: Vec::new(),
        error: None,
        retry_at: None,
        paused: false,
        last_scan: Instant::now() - Duration::from_secs(60),
        last_clip: None,
        clips: 0,
        saving: 0,
        queue: upload::Queue::load(),
        uploading: false,
    };
    a.prepare();
    a.event_loop(rx);
}

fn keys(s: &Settings) -> Vec<(Key, String)> {
    let h = &s.hotkeys;
    vec![(Key::Short, h.short.clone()), (Key::Long, h.long.clone()), (Key::Marker, h.marker.clone()), (Key::Calibrate, h.calibrate.clone())]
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
        let (htx, hrx) = mpsc::channel::<Hit>();
        let fwd = self.tx.clone();
        std::thread::spawn(move || {
            for h in hrx {
                if fwd.send(Msg::Hit(h)).is_err() {
                    break;
                }
            }
        });
        let mut hit_tx = htx;
        while let Ok(msg) = rx.recv() {
            match msg {
                Msg::Tick => self.tick(&mut hit_tx),
                Msg::Hit(h) => self.on_hit(h),
                Msg::Ui(e) => match e {
                    UiEvent::Key(Key::Short) => self.clip_now(self.s.hotkeys.short_secs, "Clip"),
                    UiEvent::Key(Key::Long) => self.clip_now(self.s.hotkeys.long_secs, "Clip long"),
                    UiEvent::Key(Key::Marker) => self.mark(),
                    UiEvent::Key(Key::Calibrate) => self.calibrate.store(true, Ordering::Relaxed),
                    UiEvent::OpenApp => win::open_app(),
                    UiEvent::ClipNow => self.clip_now(30, "Clip"),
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
                            self.last_clip = Some(p.display().to_string());
                        }
                        Err(e) => self.error = Some(e),
                    }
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
        if old.autostart != self.s.autostart {
            win::set_autostart(self.s.autostart);
        }
        if let Some(r) = &self.rec {
            if r.key != capture::key(&self.s) {
                self.stop_recording();
            } else {
                r.set_keep(Duration::from_secs(u64::from(self.s.buffer_secs)));
            }
        }
        // Les détecteurs repartent avec les nouveaux réglages (zones, pseudo…).
        self.detectors.clear();
        if let Some(g) = self.game.clone() {
            self.game = None;
            self.enter_game(g, &mut None);
        }
        self.last_scan = Instant::now() - Duration::from_secs(60);
    }

    fn tick(&mut self, hit_tx: &mut Sender<Hit>) {
        let now = Instant::now();
        if now.duration_since(self.last_scan) >= Duration::from_secs(2) {
            self.last_scan = now;
            let found = self.detect_game();
            if found != self.game {
                if let Some(old) = self.game.take() {
                    self.leave_game(&old);
                }
                if let Some(g) = found {
                    let mut tx = Some(hit_tx.clone());
                    self.enter_game(g, &mut tx);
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
                self.error = Some(e);
                self.rec = None;
                self.retry_at = Some(now + Duration::from_secs(10));
            }
            self.pump_uploads();
            win::set_tip(self.hwnd, &self.tip());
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
        (Duration::from_secs(u64::from(self.s.before_secs)), Duration::from_secs(u64::from(self.s.after_secs)))
    }

    fn detect_game(&self) -> Option<Current> {
        let exes = win::running_exes();
        for g in games::GAMES {
            if self.s.game(g.id).enabled && exes.iter().any(|e| g.exes.iter().any(|x| x.eq_ignore_ascii_case(e))) {
                return Some(Current { id: g.id.to_string() });
            }
        }
        self.s.extra_games.iter().find(|x| exes.iter().any(|e| e.eq_ignore_ascii_case(x))).map(|x| Current { id: x.trim_end_matches(".exe").to_string() })
    }

    fn enter_game(&mut self, g: Current, tx: &mut Option<Sender<Hit>>) {
        let Some(tx) = tx.take().or_else(|| self.hit_sender()) else { return };
        if let Some(game) = games::by_id(&g.id) {
            let gs = self.s.game(game.id);
            let (stop, flag) = Stop::new();
            match game.source {
                Source::LiveClient => detect::lol::spawn(tx, flag),
                Source::Gsi => {
                    let _ = detect::gsi::spawn(tx, flag);
                }
                Source::StatsApi => detect::rl::spawn(tx, flag, gs.player.clone()),
                Source::Screen => screencap::spawn(game.id.into(), self.s.monitor as usize, gs.roi.unwrap_or(game.roi), gs.sensitivity.clamp(0.5, 0.98), tx, flag, self.calibrate.clone()),
            }
            self.detectors.push(stop);
        }
        self.game = Some(g);
    }

    /// Un nouvel émetteur pour les détecteurs relancés après un changement de réglages.
    fn hit_sender(&self) -> Option<Sender<Hit>> {
        let (htx, hrx) = mpsc::channel::<Hit>();
        let fwd = self.tx.clone();
        std::thread::spawn(move || {
            for h in hrx {
                if fwd.send(Msg::Hit(h)).is_err() {
                    break;
                }
            }
        });
        Some(htx)
    }

    fn leave_game(&mut self, _old: &Current) {
        self.detectors.clear();
        // Ce qui restait en attente part tout de suite.
        let (before, after) = self.windows();
        if let Some(req) = self.sched.due(Instant::now() + after, before, after) {
            self.save(req);
        }
        if self.s.cloud.enabled && self.s.cloud.upload == 0 {
            self.pump_uploads();
        }
    }

    fn start_recording(&mut self) {
        let ff = self.ff.lock().ok().and_then(|f| f.clone());
        let probe = self.probe.lock().ok().and_then(|p| p.clone());
        let (Some(ff), Some(probe)) = (ff, probe) else { return };
        match Recorder::start(&ff, &probe, &self.s) {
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
        let (before, after) = self.windows();
        let merge = Duration::from_secs(u64::from(self.s.merge_secs));
        if let Some(req) = self.sched.hit(h, merge, before, after) {
            self.save(req);
        }
    }

    fn mark(&mut self) {
        let game = self.game.as_ref().map_or_else(|| "pc".to_string(), |g| g.id.clone());
        let h = Hit { game, event: "marker".into(), label: "Marqueur".into(), weight: 1, kill: false, at: Instant::now() };
        let (before, after) = self.windows();
        if let Some(req) = self.sched.hit(h, Duration::from_secs(u64::from(self.s.merge_secs)), before, after) {
            self.save(req);
        }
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
        let job = save::Job { snap, game: req.game, label: req.label, marks: req.marks };
        let (s, tx) = (self.s.clone(), self.tx.clone());
        self.saving += 1;
        std::thread::Builder::new()
            .name("sauvegarde".into())
            .spawn(move || {
                let _ = tx.send(Msg::Saved(save::save(&ff, job, &s)));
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
            (Some(r), Some(g)) => format!("Ethone Clip · enregistre {} · {} s", games::name(&g.id), r.buffered().0.as_secs()),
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
            game: self.game.as_ref().map(|g| games::name(&g.id).to_string()),
            buffered_secs: buffered.as_secs_f32(),
            buffer_mb: bytes as f32 / 1_048_576.0,
            encoder: self.rec.as_ref().map(|r| r.encoder.label()).unwrap_or_default(),
            error: prep_error.or_else(|| self.error.clone()),
            preparing,
            last_clip: self.last_clip.clone(),
            clips_session: self.clips,
            uploads_pending: self.queue.items.len() as u32 + u32::from(self.uploading),
            version: env!("CARGO_PKG_VERSION").into(),
        }
    }
}
