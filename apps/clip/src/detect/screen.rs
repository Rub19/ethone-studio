//! Détection à l'écran (Valorant, Fortnite, Apex…) : une petite zone de l'image est comparée,
//! quelques fois par seconde, à la bannière de kill enregistrée lors de la calibration.
//! La comparaison porte sur les contours, pour ne pas dépendre du décor derrière la bannière.

/// Image en niveaux de gris, réduite.
#[derive(Clone, Debug, PartialEq)]
pub struct Gray {
    pub w: usize,
    pub h: usize,
    pub px: Vec<f32>,
}

/// BGRA (comme GDI le donne) → gris réduit d'un facteur `step`.
#[cfg(test)]
pub fn gray(bgra: &[u8], w: usize, h: usize, stride: usize, step: usize) -> Gray {
    let (gw, gh) = (w / step, h / step);
    let mut px = Vec::with_capacity(gw * gh);
    for y in 0..gh {
        for x in 0..gw {
            let mut acc = 0.0;
            for dy in 0..step {
                let row = (y * step + dy) * stride;
                for dx in 0..step {
                    let i = row + (x * step + dx) * 4;
                    acc += 0.114 * f32::from(bgra[i]) + 0.587 * f32::from(bgra[i + 1]) + 0.299 * f32::from(bgra[i + 2]);
                }
            }
            px.push(acc / (step * step) as f32);
        }
    }
    Gray { w: gw, h: gh, px }
}

/// Zone `roi` (fractions) d'une image grise `w` × `h`, en pixels entiers : x, y, largeur, hauteur.
pub fn rect(w: usize, h: usize, roi: [f32; 4]) -> (usize, usize, usize, usize) {
    let x = ((roi[0].clamp(0.0, 0.98) * w as f32) as usize).min(w - 1);
    let y = ((roi[1].clamp(0.0, 0.98) * h as f32) as usize).min(h - 1);
    let cw = ((roi[2] * w as f32) as usize).clamp(1, w - x);
    let ch = ((roi[3] * h as f32) as usize).clamp(1, h - y);
    (x, y, cw, ch)
}

/// Découpe `roi` d'une image grise et la ramène à `ow` × `oh` (moyenne par case).
pub fn crop(px: &[u8], w: usize, h: usize, roi: [f32; 4], ow: usize, oh: usize) -> Gray {
    let (x0, y0, cw, ch) = rect(w, h, roi);
    let mut out = Vec::with_capacity(ow * oh);
    for oy in 0..oh {
        let (ya, yb) = (y0 + oy * ch / oh, y0 + ((oy + 1) * ch / oh).max(oy * ch / oh + 1));
        for ox in 0..ow {
            let (xa, xb) = (x0 + ox * cw / ow, x0 + ((ox + 1) * cw / ow).max(ox * cw / ow + 1));
            let mut acc = 0u32;
            for y in ya..yb.min(h) {
                acc += px[y * w + xa..y * w + xb.min(w)].iter().map(|&v| u32::from(v)).sum::<u32>();
            }
            out.push(acc as f32 / ((yb - ya) * (xb - xa)).max(1) as f32);
        }
    }
    Gray { w: ow, h: oh, px: out }
}

/// BGRA → gris 8 bits, même taille.
pub fn luma(bgra: &[u8]) -> Vec<u8> {
    bgra.chunks_exact(4).map(|p| ((29 * u32::from(p[0]) + 150 * u32::from(p[1]) + 77 * u32::from(p[2])) >> 8) as u8).collect()
}

/// Norme du gradient (Sobel simplifié).
pub fn edges(g: &Gray) -> Gray {
    let mut px = vec![0.0; g.w * g.h];
    for y in 1..g.h.saturating_sub(1) {
        for x in 1..g.w.saturating_sub(1) {
            let at = |dx: isize, dy: isize| g.px[(y as isize + dy) as usize * g.w + (x as isize + dx) as usize];
            let gx = at(1, 0) - at(-1, 0);
            let gy = at(0, 1) - at(0, -1);
            px[y * g.w + x] = (gx * gx + gy * gy).sqrt();
        }
    }
    Gray { w: g.w, h: g.h, px }
}

/// Corrélation normalisée, de −1 à 1. 0 si les tailles diffèrent ou si une image est uniforme.
pub fn ncc(a: &Gray, b: &Gray) -> f32 {
    if a.w != b.w || a.h != b.h || a.px.is_empty() {
        return 0.0;
    }
    let n = a.px.len() as f32;
    let (ma, mb) = (a.px.iter().sum::<f32>() / n, b.px.iter().sum::<f32>() / n);
    let (mut num, mut da, mut db) = (0.0, 0.0, 0.0);
    for (x, y) in a.px.iter().zip(&b.px) {
        let (u, v) = (x - ma, y - mb);
        num += u * v;
        da += u * u;
        db += v * v;
    }
    if da < 1e-6 || db < 1e-6 { 0.0 } else { num / (da * db).sqrt() }
}

/// Front montant avec délai : un kill = une détection, même si la bannière reste affichée.
pub struct Trigger {
    above: bool,
    last: Option<std::time::Instant>,
    pub cooldown: std::time::Duration,
}

impl Default for Trigger {
    fn default() -> Self {
        Self { above: false, last: None, cooldown: std::time::Duration::from_millis(1200) }
    }
}

impl Trigger {
    pub fn update(&mut self, score: f32, threshold: f32, now: std::time::Instant) -> bool {
        let was = self.above;
        // Hystérésis : il faut redescendre nettement sous le seuil pour réarmer.
        self.above = if was { score > threshold - 0.12 } else { score > threshold };
        let fire = self.above && !was && self.last.is_none_or(|t| now.duration_since(t) >= self.cooldown);
        if fire {
            self.last = Some(now);
        }
        fire
    }
}

/// Calibration automatique : une bannière de kill est un motif qui surgit dans la zone puis revient
/// à l'identique. Quand le même motif est apparu `NEED` fois, il devient le modèle.
#[derive(Default)]
pub struct AutoLearn {
    base: f32,
    prev: Option<Gray>,
    /// Images à attendre avant de prendre l'échantillon (la bannière finit de s'animer).
    countdown: Option<u8>,
    quiet_until: Option<std::time::Instant>,
    cands: Vec<(Gray, u8)>,
}

impl AutoLearn {
    pub const NEED: u8 = 3;

    pub fn feed(&mut self, f: &Gray, now: std::time::Instant) -> Option<Gray> {
        let energy = f.px.iter().sum::<f32>() / f.px.len().max(1) as f32;
        let changed = self.prev.as_ref().is_none_or(|p| ncc(p, f) < 0.6);
        self.prev = Some(f.clone());
        if let Some(n) = self.countdown {
            if n > 0 {
                self.countdown = Some(n - 1);
                return None;
            }
            self.countdown = None;
            return if energy > self.base * 1.3 { self.sample(f) } else { None };
        }
        let quiet = self.quiet_until.is_some_and(|t| now < t);
        if self.base > 0.0 && !quiet && changed && energy > self.base * 1.5 + 2.0 {
            self.countdown = Some(1);
            self.quiet_until = Some(now + std::time::Duration::from_millis(2500));
            return None;
        }
        self.base = if self.base == 0.0 { energy } else { self.base * 0.95 + energy * 0.05 };
        None
    }

    fn sample(&mut self, f: &Gray) -> Option<Gray> {
        if let Some(c) = self.cands.iter_mut().find(|(g, _)| ncc(g, f) > 0.8) {
            c.1 += 1;
            return (c.1 >= Self::NEED).then(|| c.0.clone());
        }
        if self.cands.len() >= 12 {
            // On oublie le motif le moins vu.
            if let Some(i) = self.cands.iter().enumerate().min_by_key(|(_, c)| c.1).map(|(i, _)| i) {
                self.cands.remove(i);
            }
        }
        self.cands.push((f.clone(), 1));
        None
    }
}

/// Modèle enregistré : contours de la zone au moment de la calibration.
pub fn save_template(path: &std::path::Path, g: &Gray) -> std::io::Result<()> {
    let mut v = Vec::with_capacity(8 + g.px.len() * 4);
    v.extend_from_slice(&(g.w as u32).to_le_bytes());
    v.extend_from_slice(&(g.h as u32).to_le_bytes());
    for p in &g.px {
        v.extend_from_slice(&p.to_le_bytes());
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(path, v)
}

pub fn load_template(path: &std::path::Path) -> Option<Gray> {
    let v = std::fs::read(path).ok()?;
    let w = u32::from_le_bytes(v.get(0..4)?.try_into().ok()?) as usize;
    let h = u32::from_le_bytes(v.get(4..8)?.try_into().ok()?) as usize;
    let px: Vec<f32> = v.get(8..)?.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    (px.len() == w * h).then_some(Gray { w, h, px })
}

pub fn template_path(game: &str) -> std::path::PathBuf {
    crate::settings::dir().join("calibration").join(format!("{game}.bin"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn banner(bg: u8, with: bool) -> Vec<u8> {
        let (w, h) = (64, 32);
        let mut v = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                // Décor différent à chaque fond, comme dans un vrai jeu.
                let noise = ((x * 7 + y * 13 + x * y * usize::from(bg)) % 23) as u8;
                let mut c = bg.wrapping_add(noise);
                if with && (8..24).contains(&y) && (10..54).contains(&x) && (x / 4 + y / 4) % 2 == 0 {
                    c = 250;
                }
                v[i..i + 3].copy_from_slice(&[c, c, c]);
            }
        }
        v
    }

    #[test]
    fn edge_ncc_finds_the_banner_on_any_background() {
        let t = edges(&gray(&banner(40, true), 64, 32, 64 * 4, 2));
        let same_dark = edges(&gray(&banner(10, true), 64, 32, 64 * 4, 2));
        let other_bg = edges(&gray(&banner(120, true), 64, 32, 64 * 4, 2));
        let nothing = edges(&gray(&banner(120, false), 64, 32, 64 * 4, 2));
        let (a, b, c) = (ncc(&t, &same_dark), ncc(&t, &other_bg), ncc(&t, &nothing));
        assert!(a > 0.7 && b > 0.7, "{a} {b}");
        assert!(c < 0.3, "{c}");
    }

    #[test]
    fn trigger_fires_once_per_banner() {
        let t0 = Instant::now();
        let mut tr = Trigger::default();
        let ms = |m| t0 + Duration::from_millis(m);
        assert!(tr.update(0.9, 0.8, ms(0)));
        assert!(!tr.update(0.9, 0.8, ms(250)));
        assert!(!tr.update(0.75, 0.8, ms(500)), "hystérésis");
        assert!(!tr.update(0.2, 0.8, ms(750)));
        assert!(!tr.update(0.9, 0.8, ms(1000)), "délai");
        assert!(!tr.update(0.2, 0.8, ms(1300)));
        assert!(tr.update(0.9, 0.8, ms(1500)));
    }

    #[test]
    fn learns_a_banner_that_comes_back() {
        let t0 = Instant::now();
        let mut l = AutoLearn::default();
        let frame = |bg: u8, with: bool| edges(&gray(&banner(bg, with), 64, 32, 64 * 4, 1));
        let mut ms = 0u64;
        let mut learned = None;
        for kill in 0..3u8 {
            for k in 0..12u8 {
                ms += 250;
                assert!(l.feed(&frame(30 + k % 3, false), t0 + Duration::from_millis(ms)).is_none());
            }
            for _ in 0..4 {
                ms += 250;
                if let Some(t) = l.feed(&frame(30 + kill, true), t0 + Duration::from_millis(ms)) {
                    learned = Some((kill, t));
                }
            }
        }
        let (kill, t) = learned.expect("modèle appris");
        assert_eq!(kill, 2, "au troisième passage");
        assert!(ncc(&t, &frame(80, true)) > 0.7);
        assert!(ncc(&t, &frame(80, false)) < 0.3);
    }

    #[test]
    fn crop_reads_the_right_rows_anywhere_on_screen() {
        // Chaque ligne vaut son numéro : une zone en bas de l'image doit le refléter, sans paniquer.
        let (w, h) = (320, 180);
        let px: Vec<u8> = (0..w * h).map(|i| (i / w) as u8).collect();
        let g = crop(&px, w, h, [0.30, 0.55, 0.40, 0.30], 8, 4);
        assert_eq!(g.px.len(), 32);
        assert!(g.px.iter().all(|&v| (99.0..154.0).contains(&v)), "{:?}", g.px);
        assert!(g.px[31] > g.px[0]);
    }

    #[test]
    fn template_roundtrip() {
        let g = Gray { w: 2, h: 1, px: vec![1.5, -2.0] };
        let p = std::env::temp_dir().join(format!("clip-tpl-{}.bin", std::process::id()));
        save_template(&p, &g).unwrap();
        assert_eq!(load_template(&p), Some(g));
        std::fs::remove_file(p).unwrap();
    }
}
