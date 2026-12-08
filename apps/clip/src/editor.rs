//! Éditeur de clips intégré : inspection des pistes audio, pellicule de vignettes,
//! rognage temporel, recadrage (16:9 / 9:16 / 1:1) et mixage par piste via FFmpeg.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CropMode {
    #[default]
    Original,
    Portrait9x16,
    Square1x1,
}

pub const CROP_MODES: [&str; 3] = ["Original", "Vertical 9:16", "Carré 1:1"];

#[derive(Clone, Debug, PartialEq)]
pub struct TrackMix {
    pub index: usize,
    pub name: String,
    pub volume: f32,
    pub muted: bool,
}

#[derive(Clone, Debug)]
pub struct ExportParams {
    pub input: PathBuf,
    pub output: PathBuf,
    pub start_secs: f32,
    pub end_secs: f32,
    pub crop: CropMode,
    pub tracks: Vec<TrackMix>,
    pub mix_audio: bool,
    pub title: String,
    /// Taille visée en Mo (partage Discord) : H.264 720p, audio mélangé, débit calculé.
    pub max_mb: Option<u32>,
    /// Hauteur de sortie (1920 pour TikTok/Shorts en 9:16).
    pub scale_h: Option<u32>,
}

/// Construit les arguments FFmpeg pour rogner, recadrer et remixer un clip.
pub fn build_export_args(p: &ExportParams) -> Vec<String> {
    let start = p.start_secs.max(0.0);
    let dur = (p.end_secs - start).max(0.5);
    let active: Vec<&TrackMix> = p.tracks.iter().filter(|t| !t.muted && t.volume > 0.01).collect();
    let mix = p.mix_audio || p.max_mb.is_some();
    let crop_vf = match p.crop {
        CropMode::Original => None,
        CropMode::Portrait9x16 => Some("crop=trunc(ih*9/16/2)*2:ih"),
        CropMode::Square1x1 => Some(r"crop=trunc(min(iw\,ih)/2)*2:trunc(min(iw\,ih)/2)*2"),
    };
    let reencode = crop_vf.is_some() || p.max_mb.is_some() || p.scale_h.is_some();
    let audio_unchanged = !mix
        && active.len() == p.tracks.len()
        && active.iter().all(|t| (t.volume - 1.0).abs() < 0.01);

    let mut args = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-threads".into(),
        "1".into(),
        "-y".into(),
        "-ss".into(),
        format!("{start:.2}"),
        "-i".into(),
        p.input.display().to_string(),
        "-t".into(),
        format!("{dur:.2}"),
    ];

    if !reencode && audio_unchanged {
        // Rien ne change au son : toutes les pistes repartent telles quelles, le mélange « Mix » compris.
        args.extend(["-map".into(), "0:v".into(), "-map".into(), "0:a?".into(), "-c".into(), "copy".into()]);
    } else {
        args.extend(["-map".into(), "0:v".into()]);
        if reencode {
            let scale = p.scale_h.map(|h| format!("scale=-2:{h}:flags=lanczos"));
            let vf: Vec<&str> = crop_vf.into_iter().chain(p.max_mb.map(|_| r"scale=-2:min(720\,ih)")).chain(scale.as_deref()).collect();
            args.extend(["-vf".into(), vf.join(","), "-c:v".into(), "libx264".into(), "-preset".into(), "veryfast".into()]);
            match p.max_mb {
                Some(mb) => {
                    // 8 % de marge pour le conteneur, 160 kb/s pour l'audio.
                    let kbps = ((mb as f32 * 8192.0 * 0.92 / dur) - 160.0).max(300.0) as u32;
                    args.extend(["-b:v".into(), format!("{kbps}k"), "-maxrate".into(), format!("{kbps}k"), "-bufsize".into(), format!("{}k", kbps * 2)]);
                }
                None => args.extend(["-crf".into(), "19".into()]),
            }
            args.extend(["-pix_fmt".into(), "yuv420p".into()]);
        } else {
            args.extend(["-c:v".into(), "copy".into()]);
        }

        if active.is_empty() {
            args.push("-an".into());
        } else if mix && active.len() >= 2 {
            let mut chains = Vec::with_capacity(active.len() + 1);
            let mut labels = String::new();
            for (k, t) in active.iter().enumerate() {
                chains.push(format!("[0:a:{}]volume={:.2}[a{k}]", t.index, t.volume.clamp(0.0, 2.0)));
                labels.push_str(&format!("[a{k}]"));
            }
            chains.push(format!("{labels}amix=inputs={}:normalize=0[aout]", active.len()));
            args.extend([
                "-filter_complex".into(),
                chains.join(";"),
                "-map".into(),
                "[aout]".into(),
                "-c:a".into(),
                "aac".into(),
                "-b:a".into(),
                "160k".into(),
            ]);
        } else {
            // Un mélange en tête, lu par défaut, puis chaque son à part.
            let n = active.len();
            let mut chains = Vec::with_capacity(n + 1);
            for (k, t) in active.iter().enumerate() {
                let split = if n >= 2 { format!(",asplit=2[a{k}][m{k}]") } else { format!("[a{k}]") };
                chains.push(format!("[0:a:{}]volume={:.2}{split}", t.index, t.volume.clamp(0.0, 2.0)));
            }
            let mut maps: Vec<(String, &str)> = Vec::new();
            if n >= 2 {
                let inputs: String = (0..n).map(|k| format!("[m{k}]")).collect();
                chains.push(format!("{inputs}amix=inputs={n}:normalize=0[mix]"));
                maps.push(("[mix]".into(), "Mix"));
            }
            maps.extend(active.iter().enumerate().map(|(k, t)| (format!("[a{k}]"), t.name.as_str())));
            args.extend(["-filter_complex".into(), chains.join(";")]);
            for (k, (label, title)) in maps.iter().enumerate() {
                args.extend(["-map".into(), label.clone(), format!("-metadata:s:a:{k}"), format!("title={title}")]);
                args.extend([format!("-disposition:a:{k}"), if k == 0 { "default".into() } else { "0".into() }]);
            }
            args.extend(["-c:a".into(), "aac".into(), "-b:a".into(), "160k".into()]);
        }
    }

    args.extend([
        "-movflags".into(),
        "+faststart".into(),
        "-metadata".into(),
        format!("title={}", p.title),
        p.output.display().to_string(),
    ]);
    args
}

/// Extrait les noms de pistes audio affichés par `ffmpeg -i`.
pub fn parse_audio_tracks(stderr: &str) -> Vec<String> {
    let mut tracks = Vec::new();
    let mut in_audio = false;
    let mut current_title: Option<String> = None;

    let flush = |tracks: &mut Vec<String>, in_audio: &mut bool, title: &mut Option<String>| {
        if *in_audio {
            let n = tracks.len() + 1;
            tracks.push(title.take().unwrap_or_else(|| format!("Piste {n}")));
            *in_audio = false;
        }
    };

    for line in stderr.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("Stream #") {
            flush(&mut tracks, &mut in_audio, &mut current_title);
            in_audio = trimmed.contains(": Audio:");
        } else if in_audio && let Some((k, v)) = trimmed.split_once(':') && matches!(k.trim().to_ascii_lowercase().as_str(), "title" | "name") {
            let t = v.trim();
            if !t.is_empty() {
                current_title = Some(t.to_string());
            }
        }
    }
    flush(&mut tracks, &mut in_audio, &mut current_title);
    tracks
}

#[cfg(windows)]
pub fn probe_tracks(ff: &Path, video: &Path) -> Vec<String> {
    let Ok(out) = crate::agent::ffmpeg::command_low_prio(ff).args(["-hide_banner", "-i"]).arg(video).output() else {
        return Vec::new();
    };
    parse_audio_tracks(&String::from_utf8_lossy(&out.stderr))
}

#[cfg(windows)]
pub fn cache_dir_for(video: &Path) -> PathBuf {
    let hash = studio_core::hex(video.to_string_lossy().as_bytes());
    let short = &hash[..hash.len().min(16)];
    crate::settings::dir().join("cache").join(short)
}

#[cfg(windows)]
pub fn extract_filmstrip(ff: &Path, video: &Path, duration: f32, count: usize) -> Vec<PathBuf> {
    let dir = cache_dir_for(video);
    let _ = std::fs::create_dir_all(&dir);
    let count = count.clamp(4, 24);
    let existing: Vec<PathBuf> = (1..=count).map(|i| dir.join(format!("strip_{i:02}.jpg"))).collect();
    if existing.iter().all(|p| p.is_file()) {
        return existing;
    }
    let fps = (count as f32 / duration.max(1.0)).clamp(0.05, 4.0);
    let pat = dir.join("strip_%02d.jpg");
    let _ = crate::agent::ffmpeg::command_low_prio(ff)
        .args(["-hide_banner", "-loglevel", "error", "-threads", "1", "-y", "-i"])
        .arg(video)
        .args(["-vf", &format!("fps={fps:.4},scale=160:-2"), "-frames:v", &count.to_string(), "-q:v", "6"])
        .arg(&pat)
        .output();
    existing.into_iter().filter(|p| p.is_file()).collect()
}

#[cfg(windows)]
pub fn extract_frame(ff: &Path, video: &Path, at_secs: f32) -> Option<PathBuf> {
    let dir = cache_dir_for(video);
    let _ = std::fs::create_dir_all(&dir);
    let out = dir.join("preview.jpg");
    let st = crate::agent::ffmpeg::command_low_prio(ff)
        .args(["-hide_banner", "-loglevel", "error", "-threads", "1", "-y", "-ss", &format!("{:.2}", at_secs.max(0.0)), "-i"])
        .arg(video)
        .args(["-frames:v", "1", "-vf", "scale=960:-2", "-q:v", "4"])
        .arg(&out)
        .status()
        .ok()?;
    st.success().then_some(out).filter(|p| p.is_file())
}

#[cfg(windows)]
pub fn export_clip(ff: &Path, params: &ExportParams, source_meta: &crate::library::Meta, replace: bool) -> Result<PathBuf, String> {
    let tmp_out = if replace {
        params.output.with_extension("edit.mp4")
    } else {
        params.output.clone()
    };
    let args = build_export_args(&ExportParams { output: tmp_out.clone(), ..params.clone() });
    let o = crate::agent::ffmpeg::command_low_prio(ff).args(&args).output().map_err(|e| e.to_string())?;
    if !o.status.success() {
        let _ = std::fs::remove_file(&tmp_out);
        return Err(format!("export : {}", String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("erreur")));
    }

    let final_out = if replace {
        std::fs::rename(&tmp_out, &params.output).map_err(|e| e.to_string())?;
        params.output.clone()
    } else {
        tmp_out
    };

    let dur = (params.end_secs - params.start_secs).max(0.5);
    let thumb_out = crate::agent::ffmpeg::command_low_prio(ff)
        .args(["-hide_banner", "-y", "-ss", &format!("{:.2}", dur / 2.0), "-i"])
        .arg(&final_out)
        .args(["-frames:v", "1", "-vf", "scale=640:-2", "-q:v", "4"])
        .arg(final_out.with_extension("jpg"))
        .output();
    let (w, h) = thumb_out
        .ok()
        .and_then(|o| crate::agent::save::size_from_log(&String::from_utf8_lossy(&o.stderr)))
        .unwrap_or((source_meta.width, source_meta.height));

    let active_names: Vec<String> = params.tracks.iter().filter(|t| !t.muted && t.volume > 0.01).map(|t| t.name.clone()).collect();
    let tracks = if params.mix_audio && active_names.len() >= 2 {
        vec!["Mix".to_string()]
    } else {
        active_names
    };
    let marks = source_meta
        .marks
        .iter()
        .filter(|(t, _)| *t >= params.start_secs && *t <= params.end_secs)
        .map(|(t, l)| (*t - params.start_secs, l.clone()))
        .collect();
    let new_meta = crate::library::Meta {
        title: if params.title.trim().is_empty() { None } else { Some(params.title.trim().to_string()) },
        game: source_meta.game.clone(),
        event: source_meta.event.clone(),
        duration: dur,
        width: w,
        height: h,
        created: crate::library::now_unix_secs(),
        marks,
        favorite: source_meta.favorite,
        tracks,
        ..Default::default()
    };
    crate::library::write_meta(&final_out, &new_meta)?;
    let _ = std::fs::remove_dir_all(cache_dir_for(&final_out));
    Ok(final_out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ffmpeg_audio_track_titles() {
        let log = "\
Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'clip.mp4':
  Stream #0:0[0x1](und): Video: hevc (Main), yuv420p, 1920x1080
  Stream #0:1[0x2](und): Audio: aac (LC), 48000 Hz, stereo
    Metadata:
      title           : Jeu
  Stream #0:2[0x3](und): Audio: aac (LC), 48000 Hz, stereo
    Metadata:
      title           : Discord
  Stream #0:3[0x4](und): Audio: aac (LC), 48000 Hz, mono
";
        assert_eq!(parse_audio_tracks(log), vec!["Jeu", "Discord", "Piste 3"]);
        assert_eq!(parse_audio_tracks("  Stream #0:1: Audio: aac
    Metadata:
      name            : Mix
"), vec!["Mix"]);
    }

    #[test]
    fn export_args_uses_stream_copy_when_unchanged_and_filters_when_edited() {
        let tracks = vec![
            TrackMix { index: 0, name: "Jeu".into(), volume: 1.0, muted: false },
            TrackMix { index: 1, name: "Discord".into(), volume: 1.0, muted: false },
        ];
        let copy = build_export_args(&ExportParams {
            input: PathBuf::from("in.mp4"),
            output: PathBuf::from("out.mp4"),
            start_secs: 2.0,
            end_secs: 12.0,
            crop: CropMode::Original,
            tracks: tracks.clone(),
            mix_audio: false,
            title: "Ace".into(),
            max_mb: None,
            scale_h: None,
        })
        .join(" ");
        assert!(copy.contains("-c copy"), "{copy}");

        let edited = build_export_args(&ExportParams {
            input: PathBuf::from("in.mp4"),
            output: PathBuf::from("out.mp4"),
            start_secs: 2.0,
            end_secs: 12.0,
            crop: CropMode::Portrait9x16,
            tracks: vec![
                TrackMix { index: 0, name: "Jeu".into(), volume: 1.2, muted: false },
                TrackMix { index: 1, name: "Discord".into(), volume: 1.0, muted: true },
            ],
            mix_audio: false,
            title: "Ace vertical".into(),
            max_mb: None,
            scale_h: None,
        })
        .join(" ");
        assert!(edited.contains("crop=trunc(ih*9/16/2)*2:ih"), "{edited}");
        assert!(edited.contains("[0:a:0]volume=1.20[a0]"), "{edited}");
        assert!(!edited.contains("0:a:1"), "{edited}");

        let discord = build_export_args(&ExportParams {
            input: PathBuf::from("in.mp4"),
            output: PathBuf::from("out.mp4"),
            start_secs: 0.0,
            end_secs: 30.0,
            crop: CropMode::Original,
            tracks: vec![
                TrackMix { index: 0, name: "Jeu".into(), volume: 1.0, muted: false },
                TrackMix { index: 1, name: "Discord".into(), volume: 1.0, muted: false },
            ],
            mix_audio: false,
            title: "Partage".into(),
            max_mb: Some(10),
            scale_h: None,
        })
        .join(" ");
        assert!(discord.contains(r"-vf scale=-2:min(720\,ih) -c:v libx264"), "{discord}");
        assert!(discord.contains("-b:v 2352k"), "{discord}");
        assert!(discord.contains("amix=inputs=2"), "{discord}");

        let tiktok = build_export_args(&ExportParams { crop: CropMode::Portrait9x16, max_mb: None, scale_h: Some(1920), mix_audio: true, ..ExportParams {
            input: PathBuf::from("in.mp4"), output: PathBuf::from("out.mp4"), start_secs: 0.0, end_secs: 20.0, crop: CropMode::Original,
            tracks: vec![TrackMix { index: 0, name: "Jeu".into(), volume: 1.0, muted: false }], mix_audio: false, title: "T".into(), max_mb: None, scale_h: None,
        } })
        .join(" ");
        assert!(tiktok.contains("crop=trunc(ih*9/16/2)*2:ih,scale=-2:1920:flags=lanczos"), "{tiktok}");
        assert!(!tiktok.contains("watermark") && !tiktok.contains("drawtext"), "{tiktok}");
    }
}
