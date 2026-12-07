//! Capture d'une petite zone de l'écran (GDI), pour la détection des jeux sans API.
//! Quelques fois par seconde, sur une zone de quelques centaines de pixels : coût négligeable.
//! Marche en plein écran fenêtré (le mode conseillé) ; en plein écran exclusif l'image peut être noire.

use crate::clipper::Hit;
use crate::detect::screen::{self, Trigger};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::core::BOOL;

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

/// Capture `roi` (fractions) de l'écran `monitor` : pixels BGRA, largeur, hauteur.
pub fn grab(monitor: usize, roi: [f32; 4]) -> Option<(Vec<u8>, usize, usize)> {
    let mons = monitors();
    let m = mons.get(monitor).or(mons.first())?;
    let (mw, mh) = ((m.right - m.left) as f32, (m.bottom - m.top) as f32);
    let x = m.left + (roi[0] * mw) as i32;
    let y = m.top + (roi[1] * mh) as i32;
    let w = ((roi[2] * mw) as i32).max(8);
    let h = ((roi[3] * mh) as i32).max(8);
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
            if BitBlt(mem, 0, 0, w, h, Some(screen), x, y, SRCCOPY).is_ok() && !bits.is_null() {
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

fn features(bgra: &[u8], w: usize, h: usize) -> screen::Gray {
    // Réduction pour viser ~160 px de large : assez de détail, presque rien à calculer.
    let step = (w / 160).max(1);
    screen::edges(&screen::gray(bgra, w, h, w * 4, step))
}

/// Surveille la zone tant que `stop` est faux. `calibrate` passé à vrai enregistre la zone comme modèle.
pub fn spawn(game: String, monitor: usize, roi: [f32; 4], threshold: f32, out: Sender<Hit>, stop: Arc<AtomicBool>, calibrate: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("ecran".into())
        .spawn(move || {
            let path = screen::template_path(&game);
            let mut template = screen::load_template(&path);
            let mut trigger = Trigger::default();
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(200));
                let Some((px, w, h)) = grab(monitor, roi) else { continue };
                let f = features(&px, w, h);
                if calibrate.swap(false, Ordering::Relaxed) {
                    if screen::save_template(&path, &f).is_ok() {
                        template = Some(f);
                        super::win::beep();
                    }
                    continue;
                }
                let Some(t) = &template else { continue };
                if trigger.update(screen::ncc(t, &f), threshold, Instant::now()) && out.send(crate::detect::hit(&game, "kill", if matches!(game.as_str(), "fortnite" | "apex") { "Élimination" } else { "Kill" }, 1, true)).is_err() {
                    return;
                }
            }
        })
        .ok();
}
