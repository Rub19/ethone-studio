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
    fn template_roundtrip() {
        let g = Gray { w: 2, h: 1, px: vec![1.5, -2.0] };
        let p = std::env::temp_dir().join(format!("clip-tpl-{}.bin", std::process::id()));
        save_template(&p, &g).unwrap();
        assert_eq!(load_template(&p), Some(g));
        std::fs::remove_file(p).unwrap();
    }
}
