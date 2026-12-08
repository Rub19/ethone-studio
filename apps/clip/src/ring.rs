//! Tampons circulaires en mémoire : la vidéo déjà encodée (MPEG-TS, découpée aux images clés)
//! et le son en PCM 16 bits. Rien ne touche le disque avant qu'un clip soit demandé.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub const TS: usize = 188;

/// Un groupe d'images qui commence par une image clé : on ne peut couper qu'à ces frontières.
struct Gop {
    at: Instant,
    data: Vec<u8>,
}

pub struct VideoRing {
    gops: VecDeque<Gop>,
    keep: Duration,
    pending: Vec<u8>,
    pat: Option<[u8; TS]>,
    pmt: Option<[u8; TS]>,
    pmt_pid: Option<u16>,
    bytes: usize,
}

impl VideoRing {
    pub fn new(keep: Duration) -> Self {
        Self { gops: VecDeque::new(), keep, pending: Vec::with_capacity(TS * 64), pat: None, pmt: None, pmt_pid: None, bytes: 0 }
    }

    pub fn set_keep(&mut self, keep: Duration) {
        self.keep = keep;
    }

    /// Ajoute ce que l'encodeur vient d'écrire (des paquets TS, éventuellement coupés n'importe où).
    pub fn push(&mut self, buf: &[u8], now: Instant) {
        self.pending.extend_from_slice(buf);
        let mut i = 0;
        while self.pending.len() - i >= TS {
            if self.pending[i] != 0x47 {
                // Désynchronisé : on cherche le prochain octet de synchro.
                i += 1;
                continue;
            }
            let mut p = [0u8; TS];
            p.copy_from_slice(&self.pending[i..i + TS]);
            self.packet(&p, now);
            i += TS;
        }
        self.pending.drain(..i);
        self.trim(now);
    }

    fn packet(&mut self, p: &[u8; TS], now: Instant) {
        let pid = (u16::from(p[1] & 0x1f) << 8) | u16::from(p[2]);
        let pusi = p[1] & 0x40 != 0;
        if pid == 0 && pusi {
            self.pat = Some(*p);
            self.pmt_pid = parse_pat(p);
        } else if Some(pid) == self.pmt_pid && pusi {
            self.pmt = Some(*p);
        }
        let has_af = p[3] & 0x20 != 0;
        let random_access = has_af && p[4] > 0 && p[5] & 0x40 != 0;
        if pusi && random_access {
            self.gops.push_back(Gop { at: now, data: Vec::with_capacity(self.gops.back().map_or(TS * 1024, |g| g.data.len() + TS * 64)) });
        }
        if let Some(g) = self.gops.back_mut() {
            g.data.extend_from_slice(p);
            self.bytes += TS;
        }
    }

    fn trim(&mut self, now: Instant) {
        while self.gops.len() > 1 && now.saturating_duration_since(self.gops[1].at) > self.keep {
            if let Some(g) = self.gops.pop_front() {
                self.bytes -= g.data.len();
            }
        }
    }

    pub fn buffered(&self, now: Instant) -> Duration {
        self.gops.front().map_or(Duration::ZERO, |g| now.saturating_duration_since(g.at))
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Copie de `from` à `to` : commence à la dernière image clé avant `from`, avec PAT et PMT en tête
    /// pour que le morceau soit lisible seul. Renvoie l'instant réel du début.
    pub fn snapshot(&self, from: Instant, to: Instant) -> Option<(Instant, Vec<u8>)> {
        let first = self.gops.iter().rposition(|g| g.at <= from).unwrap_or(0);
        let start = self.gops.get(first)?.at;
        let mut out = Vec::new();
        if let (Some(pat), Some(pmt)) = (&self.pat, &self.pmt) {
            out.extend_from_slice(pat);
            out.extend_from_slice(pmt);
        }
        for g in self.gops.iter().skip(first).take_while(|g| g.at <= to) {
            out.extend_from_slice(&g.data);
        }
        Some((start, out))
    }
}

/// PID de la PMT du premier programme annoncé par la PAT.
fn parse_pat(p: &[u8; TS]) -> Option<u16> {
    let mut i = 4;
    if p[3] & 0x20 != 0 {
        i += 1 + p[4] as usize;
    }
    i += 1 + *p.get(i)? as usize; // pointer_field
    // table_id(1) section_length(2) tsid(2) version(1) section(1) last(1)
    let section_len = (usize::from(p.get(i + 1)? & 0x0f) << 8) | usize::from(*p.get(i + 2)?);
    let end = (i + 3 + section_len).saturating_sub(4).min(TS);
    let mut j = i + 8;
    while j + 4 <= end {
        let program = u16::from_be_bytes([p[j], p[j + 1]]);
        let pid = (u16::from(p[j + 2] & 0x1f) << 8) | u16::from(p[j + 3]);
        if program != 0 {
            return Some(pid);
        }
        j += 4;
    }
    None
}

/// Son PCM entrelacé, 16 bits. `end` est l'instant du dernier échantillon reçu.
pub struct PcmRing {
    pub rate: u32,
    pub channels: u16,
    data: VecDeque<i16>,
    cap: usize,
    end: Option<Instant>,
}

impl PcmRing {
    pub fn new(rate: u32, channels: u16, keep: Duration) -> Self {
        let cap = (keep.as_secs_f64() * f64::from(rate) * f64::from(channels)) as usize;
        Self { rate, channels, data: VecDeque::with_capacity(cap), cap, end: None }
    }

    pub fn push(&mut self, samples: &[f32], now: Instant) {
        for s in samples {
            self.data.push_back((s.clamp(-1.0, 1.0) * 32767.0) as i16);
        }
        if self.data.len() > self.cap {
            let extra = self.data.len() - self.cap;
            self.data.drain(..extra);
        }
        self.end = Some(now);
    }

    /// Échantillons entre `from` et `to`. Ce qui manque au début est complété par du silence,
    /// pour que le son reste calé sur l'image.
    pub fn snapshot(&self, from: Instant, to: Instant) -> Vec<i16> {
        let ch = usize::from(self.channels);
        let per_sec = f64::from(self.rate) * ch as f64;
        let want = ((to.saturating_duration_since(from)).as_secs_f64() * per_sec) as usize / ch * ch;
        let Some(end) = self.end else { return vec![0; want] };
        // Position (en échantillons depuis la fin) de `from` et de `to`.
        let back = |t: Instant| -> isize {
            if t <= end { (end.duration_since(t).as_secs_f64() * per_sec) as isize / ch as isize * ch as isize } else { -((t.duration_since(end).as_secs_f64() * per_sec) as isize / ch as isize * ch as isize) }
        };
        let len = self.data.len() as isize;
        let (a, b) = (len - back(from), len - back(to));
        let mut out = Vec::with_capacity(want);
        for i in a..b {
            out.push(if (0..len).contains(&i) { self.data[i as usize] } else { 0 });
        }
        out
    }
}

/// Écrit un fichier WAV 16 bits directement dans un flux (sans tampon intermédiaire).
pub fn write_wav(mut w: impl std::io::Write, samples: &[i16], rate: u32, channels: u16) -> std::io::Result<()> {
    let data_len = (samples.len() * 2) as u32;
    w.write_all(b"RIFF")?;
    w.write_all(&(36 + data_len).to_le_bytes())?;
    w.write_all(b"WAVEfmt ")?;
    w.write_all(&16u32.to_le_bytes())?;
    w.write_all(&1u16.to_le_bytes())?;
    w.write_all(&channels.to_le_bytes())?;
    w.write_all(&rate.to_le_bytes())?;
    w.write_all(&(rate * u32::from(channels) * 2).to_le_bytes())?;
    w.write_all(&(channels * 2).to_le_bytes())?;
    w.write_all(&16u16.to_le_bytes())?;
    w.write_all(b"data")?;
    w.write_all(&data_len.to_le_bytes())?;
    for s in samples {
        w.write_all(&s.to_le_bytes())?;
    }
    Ok(())
}

/// Fichier WAV 16 bits à partir d'échantillons entrelacés.
pub fn wav(samples: &[i16], rate: u32, channels: u16) -> Vec<u8> {
    let mut v = Vec::with_capacity(44 + samples.len() * 2);
    let _ = write_wav(&mut v, samples, rate, channels);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkt(pid: u16, pusi: bool, key: bool) -> [u8; TS] {
        let mut p = [0xffu8; TS];
        p[0] = 0x47;
        p[1] = (if pusi { 0x40 } else { 0 }) | ((pid >> 8) as u8 & 0x1f);
        p[2] = pid as u8;
        if key {
            p[3] = 0x30;
            p[4] = 1;
            p[5] = 0x40;
        } else {
            p[3] = 0x10;
        }
        p
    }

    fn pat(pmt: u16) -> [u8; TS] {
        let mut p = [0xffu8; TS];
        p[..5].copy_from_slice(&[0x47, 0x40, 0x00, 0x10, 0x00]);
        // table 0, section_length 13, tsid 1, version, sec 0, last 0, program 1 -> pmt, crc
        p[5..21].copy_from_slice(&[0x00, 0xb0, 0x0d, 0x00, 0x01, 0xc1, 0x00, 0x00, 0x00, 0x01, 0xe0 | (pmt >> 8) as u8, pmt as u8, 0, 0, 0, 0]);
        p
    }

    #[test]
    fn pat_gives_pmt_pid() {
        assert_eq!(parse_pat(&pat(0x1000)), Some(0x1000));
    }

    #[test]
    fn keeps_whole_gops_and_headers() {
        let t0 = Instant::now();
        let mut r = VideoRing::new(Duration::from_secs(3));
        let mut stream = Vec::new();
        stream.extend_from_slice(&pkt(0x100, true, false)); // avant la 1re image clé : ignoré
        r.push(&stream, t0);
        assert_eq!(r.bytes(), 0);
        for s in 0..10u64 {
            let at = t0 + Duration::from_secs(s);
            let mut b = Vec::new();
            b.extend_from_slice(&pat(0x1000));
            b.extend_from_slice(&pkt(0x1000, true, false));
            b.extend_from_slice(&pkt(0x100, true, true));
            b.extend_from_slice(&pkt(0x100, false, false));
            // coupé au milieu d'un paquet, comme un tuyau
            r.push(&b[..300], at);
            r.push(&b[300..], at);
        }
        let now = t0 + Duration::from_secs(9);
        assert!(r.buffered(now) <= Duration::from_secs(4));
        let (start, data) = r.snapshot(now - Duration::from_millis(1500), now).unwrap();
        assert_eq!(start, t0 + Duration::from_secs(7));
        assert_eq!(data.len() % TS, 0);
        assert_eq!(data[0], 0x47);
        // PAT + PMT, puis 3 GOP de 2 paquets (+ PAT/PMT des tours suivants)
        assert_eq!(&data[..TS], &pat(0x1000)[..]);
        assert!(data.len() >= TS * (2 + 3 * 2));
    }

    #[test]
    fn pcm_is_aligned_and_padded() {
        let t0 = Instant::now();
        let mut r = PcmRing::new(1000, 2, Duration::from_secs(2));
        let one_sec: Vec<f32> = (0..2000).map(|i| if i % 2 == 0 { 0.5 } else { -0.5 }).collect();
        r.push(&one_sec, t0 + Duration::from_secs(1));
        // 2 s demandées alors qu'1 s existe : 1 s de silence devant
        let s = r.snapshot(t0 - Duration::from_secs(1), t0 + Duration::from_secs(1));
        assert_eq!(s.len(), 4000);
        assert_eq!(s[0], 0);
        assert_eq!(s[3998], 16383);
        assert_eq!(s[3999], -16383);
        let w = wav(&s, 1000, 2);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(w.len(), 44 + 8000);
    }
}
