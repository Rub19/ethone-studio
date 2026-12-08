//! FFmpeg fait la capture GPU (`gfxcapture` sur la fenêtre du jeu ou `ddagrab` sur l'écran)
//! et l'encodage matériel (NVENC, AMF, Quick Sync). Il peut aussi alimenter la détection d'écran.
//! Il est téléchargé au premier lancement depuis la page des versions, empreinte SHA-256 vérifiée.

use crate::settings::{self, Settings};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::SocketAddr;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;

pub const NO_WINDOW: u32 = 0x0800_0000;
pub const BELOW_NORMAL: u32 = 0x0000_4000;
const URL: &str = "https://github.com/Rub19/ethone-studio/releases/latest/download/ffmpeg-windows-x64.exe";
const FFMPEG_91_ZIP_URL: &str = "https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.zip";
const FFMPEG_91_ZIP_SHA256: &str = "b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd";

pub const DETECT_W: usize = 960;
pub const DETECT_H: usize = 540;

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
    let dest = downloaded();
    if let (Some(sha), Some(size)) = (option_env!("CLIP_FFMPEG_SHA256"), option_env!("CLIP_FFMPEG_SIZE").and_then(|s| s.parse().ok())) {
        studio_core::fetch::fetch(URL, &dest, sha, size, &AtomicBool::new(false), progress)?;
        return Ok(dest);
    }
    download_ffmpeg_91(&dest, progress)?;
    Ok(dest)
}

fn download_ffmpeg_91(dest: &Path, progress: impl Fn(u64, u64)) -> Result<(), String> {
    let dir = dest.parent().ok_or("dossier ffmpeg invalide")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let zip_path = dir.join("ffmpeg-9.1.zip");
    let extract_dir = dir.join("extract");
    let _ = std::fs::remove_dir_all(&extract_dir);

    let res = ureq::get(FFMPEG_91_ZIP_URL).call().map_err(|e| format!("téléchargement FFmpeg 9.1 : {e}"))?;
    let total: u64 = res.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|s| s.parse().ok()).unwrap_or(95 << 20);
    let mut body = res.into_body();
    let mut reader = body.with_config().limit(u64::MAX).reader();
    let mut file = std::fs::File::create(&zip_path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        progress(done, total.max(done));
    }
    drop(file);

    let digest = studio_core::hex(&hasher.finalize());
    if !digest.eq_ignore_ascii_case(FFMPEG_91_ZIP_SHA256) {
        let _ = std::fs::remove_file(&zip_path);
        return Err("FFmpeg 9.1 corrompu (empreinte SHA-256 différente)".into());
    }

    std::fs::create_dir_all(&extract_dir).map_err(|e| e.to_string())?;
    let status = Command::new("tar")
        .creation_flags(NO_WINDOW)
        .args(["-xf"])
        .arg(&zip_path)
        .arg("-C")
        .arg(&extract_dir)
        .status()
        .map_err(|e| format!("extraction FFmpeg : {e}"))?;
    let _ = std::fs::remove_file(&zip_path);
    if !status.success() {
        let _ = std::fs::remove_dir_all(&extract_dir);
        return Err("extraction de l'archive FFmpeg 9.1 échouée".into());
    }

    let found = find_file_recursive(&extract_dir, "ffmpeg.exe").ok_or("ffmpeg.exe introuvable dans l'archive")?;
    let _ = std::fs::remove_file(dest);
    std::fs::rename(&found, dest).or_else(|_| std::fs::copy(&found, dest).map(|_| ())).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&extract_dir);

    let ok_mark = PathBuf::from(format!("{}.ok", dest.display()));
    std::fs::write(&ok_mark, FFMPEG_91_ZIP_SHA256).map_err(|e| e.to_string())?;
    Ok(())
}

fn find_file_recursive(dir: &Path, target: &str) -> Option<PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if let Some(found) = find_file_recursive(&p, target) {
                return Some(found);
            }
        } else if p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(target)) {
            return Some(p);
        }
    }
    None
}

pub fn command(ff: &Path) -> Command {
    let mut c = Command::new(ff);
    c.creation_flags(NO_WINDOW).stdin(Stdio::null());
    c
}

/// Lance FFmpeg en basse priorité pour ne jamais prendre de CPU au jeu.
pub fn command_low_prio(ff: &Path) -> Command {
    let mut c = Command::new(ff);
    c.creation_flags(NO_WINDOW | BELOW_NORMAL).stdin(Stdio::null());
    c
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Vendor {
    Nvidia,
    Amd,
    Intel,
    Software,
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
            Vendor::Software => "CPU",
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
    pub gfxcapture: bool,
    pub software_x264: bool,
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
    let software_x264 = command(ff)
        .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "color=black:s=256x144:r=30", "-frames:v", "3", "-c:v", "libx264", "-f", "null", "-"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    // Un vrai essai aussi : sur certains pilotes scale_d3d11 existe mais ne crée pas sa texture,
    // et tout l'enregistrement échouerait. Sans lui, on garde la résolution native.
    let scale_d3d11 = filters.contains("scale_d3d11")
        && command(ff)
            .args(["-hide_banner", "-loglevel", "error", "-init_hw_device", "d3d11va=d", "-filter_hw_device", "d", "-f", "lavfi", "-i", "color=black:s=256x144,format=bgra", "-vf", &format!("hwupload,{}", scale_d3d11_to_height(72)), "-frames:v", "1", "-f", "null", "-"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
    Probe {
        encoders,
        scale_d3d11,
        gfxcapture: filters.contains("gfxcapture"),
        software_x264,
    }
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
    codecs
        .iter()
        .find_map(|c| p.encoders.iter().find(|e| e.name.starts_with(c) && vendor.is_none_or(|v| e.vendor == v)).cloned())
        .or_else(|| (s.software_fallback && p.software_x264).then(|| Encoder { vendor: Vendor::Software, name: "libx264".into() }))
}

#[derive(Clone, Debug, Default)]
pub struct RecordTarget {
    /// Fenêtre de jeu cible (capture `gfxcapture`), ou `None` pour l'écran complet (`ddagrab`).
    pub hwnd: Option<isize>,
    /// Adresse TCP locale et ROI `[x, y, w, h]` pour la branche détection alimentée par FFmpeg.
    pub detect: Option<(SocketAddr, [f32; 4])>,
}

/// Arguments de l'enregistreur : capture GPU (`gfxcapture` ou `ddagrab`) → encodeur GPU → MPEG-TS sur `pipe:1`
/// (+ sortie brute 5 i/s optionnelle pour la détection à l'écran).
/// Mise à l'échelle GPU à une hauteur donnée. Ce filtre ne connaît ni w/h ni -2 :
/// la largeur paire se calcule, et le format de sortie doit être donné.
fn scale_d3d11_to_height(h: u32) -> String {
    format!("scale_d3d11=width=trunc(iw*{h}/ih/2)*2:height={h}:format=bgra")
}

pub fn record_args(enc: &Encoder, p: &Probe, s: &Settings, target: &RecordTarget) -> Vec<String> {
    let fps = s.fps.clamp(24, 240);
    let br = s.bitrate_mbps.clamp(2, 150);
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostats", "-fflags", "nobuffer", "-threads", "1"].map(String::from).to_vec();

    let cur = u8::from(s.capture_cursor);
    let src = if s.capture_mode == 0 && p.gfxcapture && let Some(hwnd) = target.hwnd {
        format!("gfxcapture=hwnd={hwnd}:max_framerate={fps}:capture_cursor={cur},fps={fps}")
    } else {
        format!("ddagrab=output_idx={}:framerate={fps}:draw_mouse={cur}", s.monitor)
    };

    let mut vf = Vec::new();
    if s.height > 0 && p.scale_d3d11 {
        vf.push(scale_d3d11_to_height(s.height));
    }
    match enc.vendor {
        Vendor::Intel => {
            vf.push("hwmap=derive_device=qsv".into());
            vf.push("format=qsv".into());
        }
        Vendor::Software => {
            vf.push("hwdownload".into());
            vf.push("format=bgra".into());
            if s.height > 0 && !p.scale_d3d11 {
                vf.push(format!("scale=-2:{}", s.height));
            }
            vf.push("format=yuv420p".into());
        }
        _ => {}
    }

    if let Some((addr, _)) = target.detect {
        // Réduction GPU avant hwdownload pour limiter le transfert PCIe et le CPU (surtout en 1440p/4K).
        let pre_scale = if p.scale_d3d11 { "scale_d3d11=width=960:height=trunc(ih*960/iw/2)*2:format=bgra," } else { "" };
        // Image entière en gris : la zone du kill est découpée côté Rust, et le texte des bannières y est lu.
        let det_branch = format!("[det_in]fps=4,{pre_scale}hwdownload,format=bgra,scale={DETECT_W}:{DETECT_H}:flags=fast_bilinear,format=gray[det]");
        let graph = if vf.is_empty() {
            format!("{src},split=2[enc][det_in];{det_branch}")
        } else {
            format!("{src},split=2[main][det_in];[main]{}[enc];{det_branch}", vf.join(","))
        };
        a.extend(["-filter_complex_threads".into(), "1".into(), "-filter_complex".into(), graph, "-map".into(), "[enc]".into()]);
        push_video_encode(&mut a, enc, fps, br);
        a.extend(["-f", "mpegts", "-mpegts_flags", "+resend_headers", "-muxdelay", "0", "-flush_packets", "1", "pipe:1"].map(String::from));
        a.extend(["-map".into(), "[det]".into(), "-an".into(), "-f".into(), "rawvideo".into(), "-pix_fmt".into(), "gray".into(), format!("tcp://{addr}")]);
    } else {
        a.extend(["-filter_threads".into(), "1".into(), "-f".into(), "lavfi".into(), "-i".into(), src]);
        if !vf.is_empty() {
            a.extend(["-vf".into(), vf.join(",")]);
        }
        push_video_encode(&mut a, enc, fps, br);
        a.extend(["-f", "mpegts", "-mpegts_flags", "+resend_headers", "-muxdelay", "0", "-flush_packets", "1", "pipe:1"].map(String::from));
    }
    a
}

fn push_video_encode(a: &mut Vec<String>, enc: &Encoder, fps: u32, br: u32) {
    a.extend(["-c:v".into(), enc.name.clone()]);
    // Débit variable plafonné : les scènes calmes coûtent moins de mémoire, l'action garde son débit.
    let rate = |a: &mut Vec<String>| a.extend(["-b:v", &format!("{br}M"), "-maxrate", &format!("{}M", br * 3 / 2), "-bufsize", &format!("{}M", br * 2)].map(String::from));
    match enc.vendor {
        Vendor::Nvidia => {
            // p4 + AQ : bien plus net que p2 à débit égal, sur la puce d'encodage seule (pas de coût en FPS).
            a.extend(["-preset", "p4", "-tune", "hq", "-rc", "vbr", "-multipass", "disabled", "-spatial-aq", "1"].map(String::from));
            rate(a);
            a.extend(["-bf", "0"].map(String::from));
        }
        Vendor::Amd => {
            a.extend(["-usage", "lowlatency", "-quality", "balanced", "-rc", "vbr_peak"].map(String::from));
            rate(a);
        }
        Vendor::Intel => {
            a.extend(["-preset", "veryfast"].map(String::from));
            rate(a);
            a.extend(["-bf", "0"].map(String::from));
        }
        Vendor::Software => {
            a.extend(["-preset", "veryfast", "-tune", "zerolatency", "-pix_fmt", "yuv420p"].map(String::from));
            rate(a);
        }
    }
    // Une image clé par seconde : un clip peut commencer à la seconde près.
    a.extend(["-g".into(), fps.to_string(), "-an".into()]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, SocketAddrV4};

    #[test]
    fn uses_gfxcapture_for_game_window_when_supported() {
        let enc = Encoder { vendor: Vendor::Nvidia, name: "hevc_nvenc".into() };
        let probe = Probe { encoders: vec![enc.clone()], scale_d3d11: true, gfxcapture: true, software_x264: true };
        let s = Settings { capture_mode: 0, fps: 60, height: 1080, ..Default::default() };
        let args = record_args(&enc, &probe, &s, &RecordTarget { hwnd: Some(12345), detect: None });
        let joined = args.join(" ");
        assert!(joined.contains("gfxcapture=hwnd=12345:max_framerate=60:capture_cursor=1,fps=60"), "{joined}");
        assert!(joined.contains("scale_d3d11=width=trunc(iw*1080/ih/2)*2:height=1080:format=bgra"));
        assert!(joined.contains("-preset p4 -tune hq -rc vbr"));
        assert!(joined.contains("-maxrate 22M"));
        assert!(joined.contains("-threads 1"));

        let cpu_only = Probe { encoders: Vec::new(), scale_d3d11: false, gfxcapture: false, software_x264: true };
        assert_eq!(pick(&cpu_only, &s).map(|e| e.vendor), Some(Vendor::Software));
        assert_eq!(pick(&cpu_only, &Settings { software_fallback: false, ..s }).map(|e| e.vendor), None);
    }

    #[test]
    fn splits_detection_branch_over_local_tcp() {
        let enc = Encoder { vendor: Vendor::Nvidia, name: "h264_nvenc".into() };
        let probe = Probe { encoders: vec![enc.clone()], scale_d3d11: true, gfxcapture: true, software_x264: true };
        let s = Settings { capture_mode: 0, fps: 60, height: 1080, ..Default::default() };
        let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 50123));
        let args = record_args(&enc, &probe, &s, &RecordTarget { hwnd: Some(42), detect: Some((addr, [0.4, 0.7, 0.2, 0.1])) });
        let joined = args.join(" ");
        assert!(joined.contains("-filter_complex"));
        assert!(joined.contains("split=2[main][det_in]"));
        assert!(joined.contains("scale_d3d11=width=960:height=trunc(ih*960/iw/2)*2:format=bgra,hwdownload"));
        assert!(joined.contains("scale=960:540:flags=fast_bilinear,format=gray[det]"));
        assert!(joined.contains("-pix_fmt gray tcp://"));
        assert!(joined.contains("tcp://127.0.0.1:50123"));
    }
}
