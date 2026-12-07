//! L'enregistreur : un processus FFmpeg dont la sortie remplit le tampon vidéo, plus le son.

use super::audio;
use super::ffmpeg::{self, Encoder, Probe};
use crate::ring::VideoRing;
use crate::settings::Settings;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct Recorder {
    child: Child,
    pub video: Arc<Mutex<VideoRing>>,
    pub audio: audio::Capture,
    pub encoder: Encoder,
    last_error: Arc<Mutex<String>>,
    /// Paramètres qui demandent de relancer FFmpeg s'ils changent.
    pub key: String,
}

pub struct Snapshot {
    pub start: Instant,
    pub end: Instant,
    pub ts: Vec<u8>,
    pub game: Option<(Vec<i16>, u32, u16)>,
    pub mic: Option<(Vec<i16>, u32, u16)>,
}

pub fn key(s: &Settings) -> String {
    format!("{}:{}:{}:{}:{}:{}:{}:{}", s.fps, s.height, s.codec, s.encoder, s.bitrate_mbps, s.monitor, s.audio_game, s.audio_mic)
}

impl Recorder {
    pub fn start(ff: &Path, probe: &Probe, s: &Settings) -> Result<Self, String> {
        let encoder = ffmpeg::pick(probe, s).ok_or("aucun encodeur matériel disponible (NVIDIA, AMD ou Intel)")?;
        let mut child = ffmpeg::command(ff)
            .args(ffmpeg::record_args(&encoder, probe, s))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("FFmpeg : {e}"))?;
        super::win::lower_priority(&child);
        let keep = Duration::from_secs(u64::from(s.buffer_secs.clamp(10, 600)));
        let video = Arc::new(Mutex::new(VideoRing::new(keep)));
        let mut out = child.stdout.take().ok_or("sortie FFmpeg")?;
        let v = video.clone();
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
        let audio = audio::start(keep, s.audio_game, s.audio_mic);
        Ok(Self { child, video, audio, encoder, last_error, key: key(s) })
    }

    /// `Err` si FFmpeg s'est arrêté (écran débranché, pilote…).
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
        Some(Snapshot { start, end, ts, game: pcm(&self.audio.game), mic: pcm(&self.audio.mic) })
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
