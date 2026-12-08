//! Lecture du texte affiché par le jeu (« VICTOIRE ROYALE », « ACE »…) avec l'OCR intégré à Windows.
//! Tout reste sur le PC : aucune image ne sort, et le jeu n'est jamais lu en mémoire.

use crate::clipper::Hit;
use crate::games::{self, Words};
use std::sync::mpsc::{Receiver, Sender, SyncSender, sync_channel};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;

/// Une bannière reste affichée plusieurs secondes : un seul clip par apparition.
const COOLDOWN: Duration = Duration::from_secs(20);

pub struct Frame {
    pub px: Arc<Vec<u8>>,
    pub w: usize,
    pub h: usize,
}

/// Démarre le lecteur ; il s'arrête quand l'émetteur renvoyé est lâché.
pub fn spawn(game: String, rules: Vec<&'static Words>, out: Sender<Hit>) -> Option<SyncSender<Frame>> {
    if rules.is_empty() {
        return None;
    }
    let (tx, rx) = sync_channel::<Frame>(1);
    std::thread::Builder::new().name("ocr".into()).spawn(move || run(&game, &rules, &rx, &out)).ok()?;
    Some(tx)
}

fn run(game: &str, rules: &[&'static Words], rx: &Receiver<Frame>, out: &Sender<Hit>) {
    let _ = wasapi::initialize_mta();
    let Ok(engine) = OcrEngine::TryCreateFromUserProfileLanguages() else { return };
    let mut last: Vec<(&str, Instant)> = Vec::new();
    while let Ok(f) = rx.recv() {
        let mut read: Vec<([f32; 4], String)> = Vec::new();
        for r in rules {
            if last.iter().any(|(e, t)| *e == r.event && t.elapsed() < COOLDOWN) {
                continue;
            }
            let text = match read.iter().find(|(roi, _)| *roi == r.roi) {
                Some((_, t)) => t.clone(),
                None => {
                    let t = games::normalize(&recognize(&engine, &f, r.roi).unwrap_or_default());
                    read.push((r.roi, t.clone()));
                    t
                }
            };
            if r.words.iter().any(|w| games::says(&text, w)) {
                last.retain(|(e, _)| *e != r.event);
                last.push((r.event, Instant::now()));
                if out.send(crate::detect::hit(game, r.event, r.label, r.weight, false)).is_err() {
                    return;
                }
            }
        }
    }
}

fn recognize(engine: &OcrEngine, f: &Frame, roi: [f32; 4]) -> Option<String> {
    let (x, y, w, h) = crate::detect::screen::rect(f.w, f.h, roi);
    let mut px = Vec::with_capacity(w * h);
    for row in y..y + h {
        px.extend_from_slice(&f.px[row * f.w + x..row * f.w + x + w]);
    }
    read_gray(engine, &px, w, h)
}

pub fn read_gray(engine: &OcrEngine, px: &[u8], w: usize, h: usize) -> Option<String> {
    let buf = CryptographicBuffer::CreateFromByteArray(px).ok()?;
    let bmp = SoftwareBitmap::CreateCopyFromBuffer(&buf, BitmapPixelFormat::Gray8, w as i32, h as i32).ok()?;
    let res = engine.RecognizeAsync(&bmp).ok()?.join().ok()?;
    Some(res.Text().ok()?.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lit une image grise brute produite par FFmpeg (`CLIP_OCR_SAMPLE=chemin:largeur:hauteur:attendu`).
    #[test]
    fn reads_sample_when_given() {
        let Ok(spec) = std::env::var("CLIP_OCR_SAMPLE") else { return };
        let mut it = spec.rsplitn(4, ':');
        let (want, h, w, path) = (it.next().unwrap(), it.next().unwrap(), it.next().unwrap(), it.next().unwrap());
        let (w, h): (usize, usize) = (w.parse().unwrap(), h.parse().unwrap());
        let px = std::fs::read(path).unwrap();
        let _ = wasapi::initialize_mta();
        let engine = OcrEngine::TryCreateFromUserProfileLanguages().unwrap();
        let text = games::normalize(&read_gray(&engine, &px, w, h).unwrap());
        assert!(games::says(&text, want), "lu : {text}");
    }
}
