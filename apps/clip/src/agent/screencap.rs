//! Détection visuelle des kills pour les jeux sans API :
//! - Mode principal : alimenté directement par le flux `rawvideo` BGRA de FFmpeg (marche même fenêtre masquée ou plein écran exclusif).
//! - Mode repli : capture GDI d'une petite zone de l'écran quand l'enregistreur FFmpeg ne tourne pas.

use super::ffmpeg::{DETECT_H, DETECT_W};
use crate::clipper::Hit;
use crate::detect::ocr;
use crate::detect::screen::{self, Trigger};
use crate::games::Words;
use std::io::Read;
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Sender, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::core::BOOL;

pub struct ScreenDetector {
    game: String,
    roi: [f32; 4],
    ocr: Option<SyncSender<ocr::Frame>>,
    frames: u32,
    path: std::path::PathBuf,
    template: Option<screen::Gray>,
    trigger: Trigger,
    learn: screen::AutoLearn,
    threshold_bits: Arc<AtomicU32>,
    calibrate: Arc<AtomicBool>,
    out: Sender<Hit>,
}

impl ScreenDetector {
    pub fn new(game: String, roi: [f32; 4], words: Vec<&'static Words>, threshold_bits: Arc<AtomicU32>, calibrate: Arc<AtomicBool>, out: Sender<Hit>) -> Self {
        let path = screen::template_path(&game);
        let template = screen::load_template(&path);
        let ocr = ocr::spawn(game.clone(), words, out.clone());
        Self {
            game,
            roi,
            ocr,
            frames: 0,
            path,
            template,
            trigger: Trigger::default(),
            learn: screen::AutoLearn::default(),
            threshold_bits,
            calibrate,
            out,
        }
    }

    fn label(&self) -> &'static str {
        match self.game.as_str() {
            "fortnite" | "apex" => "Élimination",
            g if crate::games::by_id(g).is_none() => "Action",
            _ => "Kill",
        }
    }

    /// Évalue une image grise entière (`w` × `h`). Renvoie `false` si le canal de sortie est fermé.
    pub fn push_frame(&mut self, px: &[u8], w: usize, h: usize) -> bool {
        self.frames = self.frames.wrapping_add(1);
        // Texte lu deux fois par seconde ; si le lecteur est encore occupé, l'image est sautée.
        if self.frames % 2 == 0
            && let Some(tx) = &self.ocr
        {
            let _ = tx.try_send(ocr::Frame { px: Arc::new(px.to_vec()), w, h });
        }
        let f = screen::edges(&screen::crop(px, w, h, self.roi, 160, 96));
        if self.calibrate.swap(false, Ordering::Relaxed) {
            if screen::save_template(&self.path, &f).is_ok() {
                self.template = Some(f);
                super::win::beep();
            }
            return true;
        }
        let Some(t) = &self.template else {
            // Pas encore de modèle : il s'apprend seul au fil des kills.
            if let Some(t) = self.learn.feed(&f, Instant::now()) {
                let _ = screen::save_template(&self.path, &t);
                self.template = Some(t);
                return self.out.send(crate::detect::hit(&self.game, "kill", self.label(), 1, true)).is_ok();
            }
            return true;
        };
        let threshold = f32::from_bits(self.threshold_bits.load(Ordering::Relaxed)).clamp(0.5, 0.98);
        if self.trigger.update(screen::ncc(t, &f), threshold, Instant::now()) {
            return self.out.send(crate::detect::hit(&self.game, "kill", self.label(), 1, true)).is_ok();
        }
        true
    }
}

/// Lit les trames `DETECT_W × DETECT_H` grises envoyées par FFmpeg sur `listener`.
pub fn spawn_ffmpeg_consumer(listener: TcpListener, mut detector: ScreenDetector, stop: Arc<AtomicBool>) {
    let _ = listener.set_nonblocking(true);
    std::thread::Builder::new()
        .name("detect-ffmpeg".into())
        .spawn(move || {
            let mut stream = loop {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                match listener.accept() {
                    Ok((s, _)) => break s,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    Err(_) => return,
                }
            };
            let _ = stream.set_nonblocking(false);
            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            let frame_bytes = DETECT_W * DETECT_H;
            let mut buf = vec![0u8; frame_bytes];
            while !stop.load(Ordering::Relaxed) {
                let mut read = 0;
                while read < frame_bytes {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    match stream.read(&mut buf[read..]) {
                        Ok(0) => return,
                        Ok(n) => read += n,
                        Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
                        Err(_) => return,
                    }
                }
                if !detector.push_frame(&buf, DETECT_W, DETECT_H) {
                    return;
                }
            }
        })
        .ok();
}

/// Rectangles des écrans, dans l'ordre de Windows.
fn monitors() -> Vec<RECT> {
    unsafe extern "system" fn cb(_: HMONITOR, _: HDC, r: *mut RECT, data: LPARAM) -> BOOL {
        unsafe { (*(data.0 as *mut Vec<RECT>)).push(*r) };
        true.into()
    }
    let mut v: Vec<RECT> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

/// Capture `roi` (fractions) de l'écran `monitor`, ramenée à `ow` × `oh` (0 = taille réelle) : pixels BGRA, largeur, hauteur.
pub fn grab(monitor: usize, roi: [f32; 4], ow: i32, oh: i32) -> Option<(Vec<u8>, usize, usize)> {
    let mons = monitors();
    let m = mons.get(monitor).or(mons.first())?;
    let (mw, mh) = ((m.right - m.left) as f32, (m.bottom - m.top) as f32);
    let x = m.left + (roi[0] * mw) as i32;
    let y = m.top + (roi[1] * mh) as i32;
    let w = ((roi[2] * mw) as i32).max(8);
    let h = ((roi[3] * mh) as i32).max(8);
    let (sw, sh) = (w, h);
    let (w, h) = if ow > 0 && oh > 0 { (ow, oh) } else { (w, h) };
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let dib = CreateDIBSection(Some(mem), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok();
        let mut out = None;
        if let Some(dib) = dib {
            let old = SelectObject(mem, dib.into());
            let ok = if (w, h) == (sw, sh) {
                BitBlt(mem, 0, 0, w, h, Some(screen), x, y, SRCCOPY).is_ok()
            } else {
                SetStretchBltMode(mem, HALFTONE);
                StretchBlt(mem, 0, 0, w, h, Some(screen), x, y, sw, sh, SRCCOPY).as_bool()
            };
            if ok && !bits.is_null() {
                let len = (w * h * 4) as usize;
                out = Some((std::slice::from_raw_parts(bits as *const u8, len).to_vec(), w as usize, h as usize));
            }
            SelectObject(mem, old);
            let _ = DeleteObject(dib.into());
        }
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        out
    }
}

/// Repli GDI quand FFmpeg ne tourne pas (ex. calibration sans enregistrement actif).
pub fn spawn_gdi_fallback(monitor: usize, mut detector: ScreenDetector, stop: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("ecran".into())
        .spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(250));
                let Some((px, w, h)) = grab(monitor, [0.0, 0.0, 1.0, 1.0], DETECT_W as i32, DETECT_H as i32) else { continue };
                if !detector.push_frame(&screen::luma(&px), w, h) {
                    return;
                }
            }
        })
        .ok();
}
