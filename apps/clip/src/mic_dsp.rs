//! Chaîne de traitement micro (multi-plateforme, testable hors Windows) :
//! mixage mono → passe-haut 80 Hz → rééchantillonnage 48 kHz → RNNoise (nnnoiseless) → noise gate → gain → limiteur doux.

use nnnoiseless::DenoiseState;

pub const TARGET_RATE: u32 = 48_000;
pub const FRAME_SIZE: usize = DenoiseState::FRAME_SIZE; // 480 échantillons (10 ms à 48 kHz)

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MicConfig {
    pub denoise: bool,
    /// Seuil d'ouverture du noise gate en dBFS. `<= -75.0` désactive le gate.
    pub gate_db: f32,
    /// Gain appliqué après débruitage, en dB (-12..=+18).
    pub gain_db: f32,
    /// Niveleur de voix : ramène la parole vers -20 dBFS (chuchotement comme cri).
    pub enhance: bool,
}

impl Default for MicConfig {
    fn default() -> Self {
        Self { denoise: true, gate_db: -55.0, gain_db: 0.0, enhance: true }
    }
}

/// Niveau visé pour la voix nivelée, et bornes du gain automatique (×0,5 à ×4).
const LEVEL_TARGET_RMS: f32 = 0.1;
const LEVEL_MIN: f32 = 0.5;
const LEVEL_MAX: f32 = 4.0;

pub struct MicChain {
    input_rate: u32,
    channels: usize,
    cfg: MicConfig,
    // Passe-haut 1er ordre (~80 Hz) à la fréquence d'entrée
    hp_alpha: f32,
    hp_prev_in: f32,
    hp_prev_out: f32,
    // Rééchantillonneur linéaire vers 48 kHz
    resample_pos: f64,
    resample_prev: f32,
    has_prev: bool,
    // Tampons réutilisés pour éviter toute allocation sur le thread audio
    mono_buf: Vec<f32>,
    out_buf: Vec<f32>,
    // Tampon d'entrée en trames de 480 échantillons (48 kHz)
    pending: Vec<f32>,
    denoise: Box<DenoiseState<'static>>,
    warmup_left: usize,
    // Enveloppe du noise gate
    gate_gain: f32,
    gate_hold_frames: usize,
    // Niveleur : probabilité de voix de RNNoise sur la trame, gain lissé
    vad: f32,
    level_gain: f32,
}

impl MicChain {
    pub fn new(input_rate: u32, channels: u16, cfg: MicConfig) -> Self {
        let rate = input_rate.max(8_000);
        let ch = usize::from(channels.max(1));
        let dt = 1.0 / rate as f32;
        let rc = 1.0 / (std::f32::consts::TAU * 80.0);
        let hp_alpha = rc / (rc + dt);
        Self {
            input_rate: rate,
            channels: ch,
            cfg,
            hp_alpha,
            hp_prev_in: 0.0,
            hp_prev_out: 0.0,
            resample_pos: 0.0,
            resample_prev: 0.0,
            has_prev: false,
            mono_buf: Vec::with_capacity(2_048),
            out_buf: Vec::with_capacity(2_048),
            pending: Vec::with_capacity(FRAME_SIZE * 2),
            denoise: DenoiseState::new(),
            warmup_left: 1,
            gate_gain: 1.0,
            gate_hold_frames: 0,
            vad: 1.0,
            level_gain: 1.0,
        }
    }

    pub fn set_config(&mut self, cfg: MicConfig) {
        self.cfg = cfg;
    }

    /// Traite un bloc d'échantillons entrelacés `[-1.0, 1.0]` à `input_rate` sans réallocation par appel.
    pub fn process_into(&mut self, interleaved: &[f32]) -> &[f32] {
        self.mono_buf.clear();
        for frame in interleaved.chunks_exact(self.channels) {
            let sum: f32 = frame.iter().copied().sum();
            let x = sum / self.channels as f32;
            // Passe-haut 80 Hz pour couper le ronflement et le continu
            let y = self.hp_alpha * (self.hp_prev_out + x - self.hp_prev_in);
            self.hp_prev_in = x;
            self.hp_prev_out = y;
            self.mono_buf.push(y);
        }

        if self.input_rate == TARGET_RATE {
            self.pending.extend_from_slice(&self.mono_buf);
        } else {
            let step = f64::from(self.input_rate) / f64::from(TARGET_RATE);
            push_resampled_slice(
                &self.mono_buf,
                step,
                &mut self.resample_pos,
                &mut self.resample_prev,
                &mut self.has_prev,
                &mut self.pending,
            );
        }

        self.out_buf.clear();
        let mut frame_in = [0.0f32; FRAME_SIZE];
        let mut frame_out = [0.0f32; FRAME_SIZE];
        let mut offset = 0;

        while self.pending.len() - offset >= FRAME_SIZE {
            let slice = &self.pending[offset..offset + FRAME_SIZE];
            offset += FRAME_SIZE;

            if self.cfg.denoise {
                for (dst, &src) in frame_in.iter_mut().zip(slice) {
                    *dst = src * 32767.0;
                }
                self.vad = self.denoise.process_frame(&mut frame_out, &frame_in);
                if self.warmup_left > 0 {
                    self.warmup_left -= 1;
                    self.out_buf.extend(std::iter::repeat_n(0.0, FRAME_SIZE));
                    continue;
                }
                for s in &mut frame_out {
                    *s /= 32767.0;
                }
            } else {
                self.vad = 1.0;
                frame_out.copy_from_slice(slice);
            }

            self.apply_gate_and_gain(&mut frame_out);
            self.out_buf.extend_from_slice(&frame_out);
        }

        if offset > 0 {
            self.pending.drain(..offset);
        }
        &self.out_buf
    }

    /// Traite un bloc d'échantillons entrelacés `[-1.0, 1.0]` à `input_rate` et renvoie des échantillons mono à 48 kHz.
    #[cfg(test)]
    pub fn process(&mut self, interleaved: &[f32]) -> Vec<f32> {
        self.process_into(interleaved).to_vec()
    }
}

fn push_resampled_slice(mono: &[f32], step: f64, pos: &mut f64, prev: &mut f32, has_prev: &mut bool, pending: &mut Vec<f32>) {
    if mono.is_empty() {
        return;
    }
    let mut start = 0usize;
    if !*has_prev {
        *prev = mono[0];
        *has_prev = true;
        start = 1;
    }
    for &cur in &mono[start..] {
        while *pos < 1.0 {
            let t = *pos as f32;
            pending.push(*prev + (cur - *prev) * t);
            *pos += step;
        }
        *pos -= 1.0;
        *prev = cur;
    }
}

impl MicChain {

    fn apply_gate_and_gain(&mut self, frame: &mut [f32; FRAME_SIZE]) {
        let gate_active = self.cfg.gate_db > -75.0;
        let target_gate = if gate_active {
            let mean_sq = frame.iter().map(|s| s * s).sum::<f32>() / FRAME_SIZE as f32;
            let rms_db = if mean_sq > 1e-12 { 10.0 * mean_sq.log10() } else { -120.0 };
            if rms_db >= self.cfg.gate_db {
                self.gate_hold_frames = 15; // 150 ms de maintien avant fermeture
                1.0
            } else if self.gate_hold_frames > 0 {
                self.gate_hold_frames -= 1;
                1.0
            } else {
                0.0
            }
        } else {
            1.0
        };

        if self.cfg.enhance {
            // N'apprend que sur la parole : le silence et le bruit ne font pas remonter le gain.
            let rms = (frame.iter().map(|s| s * s).sum::<f32>() / FRAME_SIZE as f32).sqrt();
            if target_gate > 0.0 && self.vad > 0.6 && rms > 1e-4 {
                let want = (LEVEL_TARGET_RMS / rms).clamp(LEVEL_MIN, LEVEL_MAX);
                // Baisse vite (un cri), remonte lentement (~1 s)
                let k = if want < self.level_gain { 0.3 } else { 0.01 };
                self.level_gain += (want - self.level_gain) * k;
            }
        } else {
            self.level_gain = 1.0;
        }
        let linear_gain = 10.0f32.powf(self.cfg.gain_db.clamp(-12.0, 18.0) / 20.0) * self.level_gain;
        // Attaque rapide (10 ms), relâchement doux (~120 ms)
        let coeff = if target_gate > self.gate_gain { 0.65 } else { 0.08 };
        for s in frame.iter_mut() {
            self.gate_gain += (target_gate - self.gate_gain) * coeff;
            let boosted = *s * self.gate_gain * linear_gain;
            *s = soft_limit(boosted);
        }
    }
}

/// Limiteur doux au-dessus de 0,85 pour éviter tout écrêtage dur.
#[inline]
fn soft_limit(x: f32) -> f32 {
    let ax = x.abs();
    if ax <= 0.85 {
        x
    } else {
        let excess = (ax - 0.85) / 0.15;
        x.signum() * (0.85 + 0.14 * excess.tanh())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rms(samples: &[f32]) -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn silence_stays_silent() {
        let mut chain = MicChain::new(48_000, 1, MicConfig::default());
        let input = vec![0.0f32; FRAME_SIZE * 10];
        let out = chain.process(&input);
        assert_eq!(out.len(), input.len());
        assert!(rms(&out) < 1e-4);
    }

    #[test]
    fn rnnoise_attenuates_broadband_noise() {
        let mut chain = MicChain::new(48_000, 1, MicConfig { denoise: true, gate_db: -80.0, gain_db: 0.0, enhance: false });
        let mut bypass = MicChain::new(48_000, 1, MicConfig { denoise: false, gate_db: -80.0, gain_db: 0.0, enhance: false });
        // Bruit de fond filtré (type ventilateur / souffle micro) sur 1 seconde
        let mut seed = 0x1234_5678u32;
        let mut lp = 0.0f32;
        let mut noise = Vec::with_capacity(FRAME_SIZE * 100);
        for _ in 0..(FRAME_SIZE * 100) {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let u = (seed >> 8) as f32 / (1u32 << 24) as f32;
            lp = lp * 0.85 + (u * 2.0 - 1.0) * 0.06;
            noise.push(lp);
        }
        let denoised = chain.process(&noise);
        let raw = bypass.process(&noise);
        let tail_raw = rms(&raw[FRAME_SIZE * 60..]);
        let tail_out = rms(&denoised[FRAME_SIZE * 60..]);
        assert!(tail_out < tail_raw * 0.65, "raw={tail_raw:.4}, out={tail_out:.4}");
    }

    #[test]
    fn voice_like_tone_survives_denoiser() {
        let mut chain = MicChain::new(48_000, 1, MicConfig { denoise: true, gate_db: -60.0, gain_db: 0.0, enhance: false });
        let n = FRAME_SIZE * 30;
        let voice: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / TARGET_RATE as f32;
                0.25 * (t * 220.0 * std::f32::consts::TAU).sin()
                    + 0.15 * (t * 440.0 * std::f32::consts::TAU).sin()
                    + 0.08 * (t * 660.0 * std::f32::consts::TAU).sin()
            })
            .collect();
        let out = chain.process(&voice);
        let tail = rms(&out[FRAME_SIZE * 10..]);
        assert!(tail > 0.08, "signal vocal trop atténué: {tail:.4}");
    }

    #[test]
    fn gate_mutes_below_threshold_and_opens_above() {
        let mut chain = MicChain::new(48_000, 1, MicConfig { denoise: false, gate_db: -40.0, gain_db: 0.0, enhance: false });
        let quiet: Vec<f32> = (0..FRAME_SIZE * 20).map(|i| 0.002 * (i as f32 * 0.05).sin()).collect();
        let out_quiet = chain.process(&quiet);
        assert!(rms(&out_quiet[FRAME_SIZE * 15..]) < 0.0005);

        let loud: Vec<f32> = (0..FRAME_SIZE * 10).map(|i| 0.25 * (i as f32 * 0.05).sin()).collect();
        let out_loud = chain.process(&loud);
        assert!(rms(&out_loud[FRAME_SIZE * 3..]) > 0.12);
    }

    #[test]
    fn leveler_brings_quiet_and_loud_voice_closer() {
        let tone = |amp: f32| -> Vec<f32> { (0..FRAME_SIZE * 300).map(|i| amp * (i as f32 * 220.0 * std::f32::consts::TAU / 48_000.0).sin()).collect() };
        let cfg = MicConfig { denoise: false, gate_db: -80.0, gain_db: 0.0, enhance: true };
        let quiet = MicChain::new(48_000, 1, cfg).process(&tone(0.02));
        let loud = MicChain::new(48_000, 1, cfg).process(&tone(0.4));
        let (q, l) = (rms(&quiet[FRAME_SIZE * 250..]), rms(&loud[FRAME_SIZE * 250..]));
        assert!(q > 0.02 * 0.707 * 3.0, "voix faible pas remontée : {q:.4}");
        assert!(l < 0.4 * 0.707 * 0.6, "voix forte pas baissée : {l:.4}");
        let off = MicChain::new(48_000, 1, MicConfig { enhance: false, ..cfg }).process(&tone(0.02));
        assert!((rms(&off[FRAME_SIZE * 250..]) - 0.02 * 0.707).abs() < 0.002);
    }

    #[test]
    fn resamples_44100_stereo_to_48k_mono_and_limits_peaks() {
        let mut chain = MicChain::new(44_100, 2, MicConfig { denoise: false, gate_db: -80.0, gain_db: 18.0, enhance: false });
        let mut stereo = Vec::with_capacity(44_100 * 2);
        for i in 0..44_100 {
            let s = 0.7 * (i as f32 * 440.0 * std::f32::consts::TAU / 44_100.0).sin();
            stereo.push(s);
            stereo.push(s);
        }
        let out = chain.process(&stereo);
        // 1 s à 48 kHz ≈ 48 000 échantillons (arrondi aux trames de 480)
        assert!((46_500..=48_500).contains(&out.len()), "len={}", out.len());
        assert!(out.iter().all(|s| s.abs() <= 1.0));
    }
}
