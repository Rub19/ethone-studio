//! FFmpeg fait la capture (ddagrab, en mémoire vidéo) et l'encodage matériel (NVENC, AMF, Quick Sync).
//! Il est téléchargé au premier lancement depuis la page des versions, empreinte SHA-256 vérifiée.

use crate::settings::{self, Settings};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;

pub const NO_WINDOW: u32 = 0x0800_0000;
const URL: &str = "https://github.com/Rub19/ethone-studio/releases/latest/download/ffmpeg-windows-x64.exe";

fn downloaded() -> PathBuf {
    settings::dir().join("ffmpeg").join("ffmpeg.exe")
}

/// FFmpeg déjà présent : à côté de clip.exe, téléchargé, ou dans le PATH.
pub fn locate() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok()?.parent()?.join("ffmpeg.exe");
    if beside.is_file() {
        return Some(beside);
    }
    if studio_core::fetch::fetched(&downloaded()) {
        return Some(downloaded());
    }
    std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join("ffmpeg.exe")).find(|p| p.is_file()))
}

/// Trouve FFmpeg ou le télécharge (`progress(reçu, total)`).
pub fn ensure(progress: impl Fn(u64, u64)) -> Result<PathBuf, String> {
    if let Some(p) = locate() {
        return Ok(p);
    }
    let (Some(sha), Some(size)) = (option_env!("CLIP_FFMPEG_SHA256"), option_env!("CLIP_FFMPEG_SIZE").and_then(|s| s.parse().ok())) else {
        return Err("FFmpeg introuvable : place ffmpeg.exe à côté de clip.exe".into());
    };
    studio_core::fetch::fetch(URL, &downloaded(), sha, size, &AtomicBool::new(false), progress)?;
    Ok(downloaded())
}

pub fn command(ff: &Path) -> Command {
    let mut c = Command::new(ff);
    c.creation_flags(NO_WINDOW).stdin(Stdio::null());
    c
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Vendor {
    Nvidia,
    Amd,
    Intel,
}

#[derive(Clone, Debug)]
pub struct Encoder {
    pub vendor: Vendor,
    pub name: String,
}

impl Encoder {
    pub fn label(&self) -> String {
        let v = match self.vendor {
            Vendor::Nvidia => "NVENC",
            Vendor::Amd => "AMF",
            Vendor::Intel => "Quick Sync",
        };
        let c = if self.name.starts_with("hevc") { "HEVC" } else if self.name.starts_with("av1") { "AV1" } else { "H.264" };
        format!("{v} {c}")
    }
}

/// Ce que cette machine sait faire, testé une fois.
#[derive(Clone, Debug, Default)]
pub struct Probe {
    pub encoders: Vec<Encoder>,
    pub scale_d3d11: bool,
}

pub fn probe(ff: &Path) -> Probe {
    let filters = command(ff).args(["-hide_banner", "-filters"]).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let mut encoders = Vec::new();
    for (vendor, suffix) in [(Vendor::Nvidia, "nvenc"), (Vendor::Amd, "amf"), (Vendor::Intel, "qsv")] {
        for codec in ["hevc", "h264", "av1"] {
            let name = format!("{codec}_{suffix}");
            // Un vrai essai : l'encodeur doit s'ouvrir sur ce GPU, pas seulement exister dans FFmpeg.
            let ok = command(ff)
                .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "color=black:s=256x144:r=30", "-frames:v", "3", "-c:v", &name, "-f", "null", "-"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if ok {
                encoders.push(Encoder { vendor, name });
            }
        }
    }
    Probe { encoders, scale_d3d11: filters.contains("scale_d3d11") }
}

/// L'encodeur choisi dans les réglages, ou le meilleur disponible.
pub fn pick(p: &Probe, s: &Settings) -> Option<Encoder> {
    let vendor = match s.encoder {
        1 => Some(Vendor::Nvidia),
        2 => Some(Vendor::Amd),
        3 => Some(Vendor::Intel),
        _ => None,
    };
    let codecs: &[&str] = match s.codec {
        1 => &["h264"],
        2 => &["hevc", "h264"],
        3 => &["av1", "hevc", "h264"],
        _ => &["hevc", "h264"],
    };
    codecs.iter().find_map(|c| p.encoders.iter().find(|e| e.name.starts_with(c) && vendor.is_none_or(|v| e.vendor == v)).cloned())
}

/// Arguments de l'enregistreur : capture GPU → encodeur GPU → MPEG-TS sur la sortie standard.
pub fn record_args(enc: &Encoder, p: &Probe, s: &Settings) -> Vec<String> {
    let fps = s.fps.clamp(24, 240);
    let br = s.bitrate_mbps.clamp(2, 150);
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostats", "-fflags", "nobuffer", "-f", "lavfi", "-i"].map(String::from).to_vec();
    a.push(format!("ddagrab=output_idx={}:framerate={fps}:draw_mouse=1", s.monitor));
    let mut vf = Vec::new();
    if s.height > 0 && p.scale_d3d11 {
        vf.push(format!("scale_d3d11=w=-2:h={}", s.height));
    }
    if enc.vendor == Vendor::Intel {
        vf.push("hwmap=derive_device=qsv".into());
        vf.push("format=qsv".into());
    }
    if !vf.is_empty() {
        a.extend(["-vf".into(), vf.join(",")]);
    }
    a.extend(["-c:v".into(), enc.name.clone()]);
    let rate = |a: &mut Vec<String>| a.extend(["-b:v", &format!("{br}M"), "-maxrate", &format!("{br}M"), "-bufsize", &format!("{}M", br * 2)].map(String::from));
    match enc.vendor {
        Vendor::Nvidia => {
            a.extend(["-preset", "p4", "-tune", "hq", "-rc", "cbr"].map(String::from));
            rate(&mut a);
            a.extend(["-bf", "0"].map(String::from));
        }
        Vendor::Amd => {
            a.extend(["-usage", "lowlatency", "-quality", "balanced", "-rc", "cbr"].map(String::from));
            rate(&mut a);
        }
        Vendor::Intel => {
            a.extend(["-preset", "medium"].map(String::from));
            rate(&mut a);
            a.extend(["-bf", "0"].map(String::from));
        }
    }
    // Une image clé par seconde : un clip peut commencer à la seconde près.
    a.extend(["-g".into(), fps.to_string(), "-an".into()]);
    a.extend(["-f", "mpegts", "-mpegts_flags", "+resend_headers", "-muxdelay", "0", "-flush_packets", "1", "pipe:1"].map(String::from));
    a
}
