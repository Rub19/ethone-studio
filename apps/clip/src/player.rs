//! Lecture réelle d'un clip dans l'éditeur : FFmpeg décode l'image (réduite, 30 i/s) et le son
//! (pistes mixées selon les réglages). L'image part dans une texture, le son vers la sortie Windows.
//! Rien n'est écrit sur le disque, et tout s'arrête dès que le lecteur est lâché.

use crate::agent::ffmpeg;
use crate::editor::TrackMix;
use std::collections::VecDeque;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use wasapi::{DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat, initialize_mta};

const FPS: f32 = 30.0;
const RATE: usize = 48_000;

pub struct Player {
    from: f32,
    /// Démarre à la première image décodée, pour que le son et l'image partent ensemble.
    clock: Arc<OnceLock<Instant>>,
    frames: Receiver<(f32, Vec<u8>)>,
    pending: Option<(f32, Vec<u8>)>,
    pub size: [usize; 2],
    stop: Arc<AtomicBool>,
    children: Arc<Mutex<Vec<Child>>>,
}

/// Taille d'affichage : au plus 960 de large, paire, au format de la source.
pub fn out_size(src: [u32; 2]) -> [usize; 2] {
    let (w, h) = if src[0] == 0 || src[1] == 0 { (1920.0, 1080.0) } else { (src[0] as f32, src[1] as f32) };
    let ow = w.min(960.0);
    let oh = (ow * h / w / 2.0).round() * 2.0;
    [(ow as usize) & !1, (oh as usize).max(2)]
}

/// Filtre audio : pistes actives, chacune à son volume, mélangées en une.
pub fn audio_graph(tracks: &[TrackMix]) -> Option<String> {
    let active: Vec<&TrackMix> = tracks.iter().filter(|t| !t.muted && t.volume > 0.01).collect();
    if active.is_empty() {
        return None;
    }
    let mut g: Vec<String> = active.iter().enumerate().map(|(k, t)| format!("[0:a:{}]volume={:.2}[a{k}]", t.index, t.volume.clamp(0.0, 2.0))).collect();
    if active.len() == 1 {
        g[0] = g[0].replace("[a0]", "[a]");
    } else {
        let ins: String = (0..active.len()).map(|k| format!("[a{k}]")).collect();
        g.push(format!("{ins}amix=inputs={}:normalize=0[a]", active.len()));
    }
    Some(g.join(";"))
}

impl Player {
    pub fn start(ff: &Path, video: &Path, from: f32, to: f32, src: [u32; 2], tracks: &[TrackMix]) -> Result<Self, String> {
        let size = out_size(src);
        let dur = format!("{:.2}", (to - from).max(0.1));
        let ss = format!("{:.2}", from.max(0.0));
        let stop = Arc::new(AtomicBool::new(false));
        let clock: Arc<OnceLock<Instant>> = Arc::default();
        let children: Arc<Mutex<Vec<Child>>> = Arc::default();

        let mut vchild = ffmpeg::command(ff)
            .args(["-hide_banner", "-loglevel", "error", "-hwaccel", "auto", "-ss", &ss, "-t", &dur, "-i"])
            .arg(video)
            .args(["-an", "-vf", &format!("fps={FPS},scale={}:{}:flags=bilinear", size[0], size[1]), "-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("lecture : {e}"))?;
        let mut vout = vchild.stdout.take().ok_or("lecture : pas de sortie")?;
        let (tx, frames) = sync_channel(3);
        let (st, ck) = (stop.clone(), clock.clone());
        let frame_bytes = size[0] * size[1] * 4;
        std::thread::Builder::new()
            .name("lecture-image".into())
            .spawn(move || {
                for k in 0u32.. {
                    let mut buf = vec![0u8; frame_bytes];
                    if st.load(Ordering::Relaxed) || vout.read_exact(&mut buf).is_err() {
                        return;
                    }
                    ck.get_or_init(Instant::now);
                    if tx.send((from + k as f32 / FPS, buf)).is_err() {
                        return;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        if let Ok(mut c) = children.lock() {
            c.push(vchild);
        }

        if let Some(graph) = audio_graph(tracks)
            && let Ok(mut achild) = ffmpeg::command(ff)
                .args(["-hide_banner", "-loglevel", "error", "-ss", &ss, "-t", &dur, "-i"])
                .arg(video)
                .args(["-vn", "-filter_complex", &graph, "-map", "[a]", "-f", "f32le", "-ar", "48000", "-ac", "2", "pipe:1"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
        {
            if let Some(aout) = achild.stdout.take() {
                let (st, ck) = (stop.clone(), clock.clone());
                let _ = std::thread::Builder::new().name("lecture-son".into()).spawn(move || {
                    let _ = play_audio(aout, &st, &ck);
                });
            }
            if let Ok(mut c) = children.lock() {
                c.push(achild);
            }
        }

        Ok(Self { from, clock, frames, pending: None, size, stop, children })
    }

    /// Position dans le clip, en secondes.
    pub fn pos(&self) -> f32 {
        self.from + self.clock.get().map_or(0.0, |t| t.elapsed().as_secs_f32())
    }

    /// L'image à afficher maintenant, si elle a changé. Les images en retard sont sautées.
    pub fn frame(&mut self) -> Option<Vec<u8>> {
        let now = self.pos();
        let mut out = None;
        loop {
            let f = match self.pending.take() {
                Some(f) => f,
                None => match self.frames.try_recv() {
                    Ok(f) => f,
                    Err(_) => break,
                },
            };
            if f.0 <= now + 0.5 / FPS {
                out = Some(f.1);
            } else {
                self.pending = Some(f);
                break;
            }
        }
        out
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Ok(mut c) = self.children.lock() {
            for ch in c.iter_mut() {
                let _ = ch.kill();
                let _ = ch.wait();
            }
        }
    }
}

fn play_audio(mut src: impl Read, stop: &AtomicBool, clock: &OnceLock<Instant>) -> Result<(), String> {
    let e = |e: wasapi::WasapiError| e.to_string();
    let _ = initialize_mta();
    let device = DeviceEnumerator::new().map_err(e)?.get_default_device(Direction::Render).map_err(e)?;
    let mut client = device.get_iaudioclient().map_err(e)?;
    let fmt = WaveFormat::new(32, 32, SampleType::Float, RATE, 2, None);
    client
        .initialize_client(&fmt, Direction::Render, StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 1_000_000 }, None)
        .map_err(e)?;
    let event = client.set_get_eventhandle().map_err(e)?;
    let render = client.get_audiorenderclient().map_err(e)?;
    let mut dq: VecDeque<u8> = VecDeque::with_capacity(64 * 1024);
    let mut chunk = [0u8; 16 * 1024];
    let mut eof = false;
    let mut started = false;
    while !stop.load(Ordering::Relaxed) {
        let space = client.get_available_space_in_frames().map_err(e)? as usize;
        while !eof && dq.len() < space * 8 {
            match src.read(&mut chunk) {
                Ok(0) | Err(_) => eof = true,
                Ok(n) => dq.extend(&chunk[..n]),
            }
        }
        let n = (dq.len() / 8).min(space);
        if n > 0 {
            render.write_to_device_from_deque(n, &mut dq, None).map_err(e)?;
        }
        if !started {
            // Le son attend la première image.
            while clock.get().is_none() {
                if stop.load(Ordering::Relaxed) {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            client.start_stream().map_err(e)?;
            started = true;
        }
        if eof && dq.len() < 8 {
            std::thread::sleep(Duration::from_millis(150));
            break;
        }
        let _ = event.wait_for_event(200);
    }
    let _ = client.stop_stream();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(index: usize, volume: f32, muted: bool) -> TrackMix {
        TrackMix { index, name: String::new(), volume, muted }
    }

    #[test]
    fn sizes_and_graphs() {
        assert_eq!(out_size([1920, 1080]), [960, 540]);
        assert_eq!(out_size([1280, 1024]), [960, 768]);
        assert_eq!(out_size([0, 0]), [960, 540]);
        assert_eq!(out_size([640, 360]), [640, 360]);
        assert_eq!(audio_graph(&[t(0, 1.0, true)]), None);
        assert_eq!(audio_graph(&[t(0, 1.0, true), t(1, 0.5, false)]).unwrap(), "[0:a:1]volume=0.50[a]");
        assert_eq!(audio_graph(&[t(0, 1.0, false), t(2, 1.5, false)]).unwrap(), "[0:a:0]volume=1.00[a0];[0:a:2]volume=1.50[a1];[a0][a1]amix=inputs=2:normalize=0[a]");
    }
}
