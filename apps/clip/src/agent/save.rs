//! Du tampon au fichier : MPEG-TS + WAV (jeu, Discord, micro) → MP4 (vidéo copiée, son en AAC), miniature et infos.

use super::capture::Snapshot;
use super::ffmpeg;
use crate::library::{self, Meta};
use crate::ring::write_wav;
use crate::settings::{self, Settings};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub struct Job {
    pub snap: Snapshot,
    pub game: String,
    pub label: String,
    pub marks: Vec<(Instant, String)>,
}

pub fn save(ff: &Path, mut job: Job, s: &Settings) -> Result<PathBuf, String> {
    let dir = s.output();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let game_name = crate::games::name(&job.game).to_string();
    let base = s.file_name(&game_name, &job.label, SystemTime::now());
    let mut out = dir.join(format!("{base}.mp4"));
    for n in 2.. {
        if !out.exists() {
            break;
        }
        out = dir.join(format!("{base} ({n}).mp4"));
    }

    let tmp = settings::dir().join("tmp").join(format!("{}", SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos())));
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let tracks = mux(ff, &mut job, s, &tmp, &out);
    let _ = std::fs::remove_dir_all(&tmp);
    let tracks = tracks?;

    let duration = job.snap.end.saturating_duration_since(job.snap.start).as_secs_f32();
    let (width, height) = thumbnail(ff, &out, duration);
    let meta = Meta {
        game: game_name,
        event: job.label,
        duration,
        width,
        height,
        created: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
        marks: job.marks.iter().map(|(t, l)| (t.saturating_duration_since(job.snap.start).as_secs_f32(), l.clone())).collect(),
        tracks,
        ..Default::default()
    };
    library::write_meta(&out, &meta)?;
    library::enforce_limit(&dir, u64::from(s.max_disk_gb) << 30);
    Ok(out)
}

fn mux(ff: &Path, job: &mut Job, s: &Settings, tmp: &Path, out: &Path) -> Result<Vec<String>, String> {
    // La vidéo passe par l'entrée de FFmpeg : pas de copie de plusieurs dizaines de Mo sur le disque.
    let video = Path::new("pipe:0");
    let ts = std::mem::take(&mut job.snap.ts);
    let mut audio_tracks: Vec<(&str, PathBuf, f32)> = Vec::new();
    let candidates = [
        ("Jeu", "jeu.wav", &job.snap.game, false, s.vol_game),
        ("Discord", "discord.wav", &job.snap.discord, true, s.vol_discord),
        ("Micro", "micro.wav", &job.snap.mic, false, s.vol_mic),
    ];
    for (title, file, pcm, skip_if_silent, vol) in candidates {
        if let Some((samples, rate, ch)) = pcm {
            if skip_if_silent && samples.iter().all(|&v| v == 0) {
                continue;
            }
            let p = tmp.join(file);
            let f = std::fs::File::create(&p).map_err(|e| e.to_string())?;
            write_wav(BufWriter::with_capacity(64 * 1024, f), samples, *rate, *ch).map_err(|e| e.to_string())?;
            audio_tracks.push((title, p, vol));
        }
    }
    let duration = job.snap.end.saturating_duration_since(job.snap.start).as_secs_f32();
    let args = mux_args(video, &audio_tracks, s.separate_tracks, duration, &job.label, out);
    let mut child = ffmpeg::command_low_prio(ff)
        .args(&args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        std::thread::spawn(move || {
            let _ = std::io::Write::write_all(&mut stdin, &ts);
        });
    }
    let o = child.wait_with_output().map_err(|e| e.to_string())?;
    if !o.status.success() {
        let _ = std::fs::remove_file(out);
        return Err(format!("assemblage du clip : {}", String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("erreur")));
    }
    let mut saved_tracks: Vec<String> = Vec::new();
    if audio_tracks.len() >= 2 {
        saved_tracks.push("Mix".into());
    }
    if audio_tracks.len() == 1 || s.separate_tracks {
        saved_tracks.extend(audio_tracks.iter().map(|(t, _, _)| (*t).to_string()));
    }
    Ok(saved_tracks)
}

/// Le son du clip : d'abord un mélange de tout (piste lue par défaut par les lecteurs et Discord),
/// puis chaque son à part si `separate_tracks`, pour le régler au montage.
pub fn mux_args(video: &Path, audio_tracks: &[(&str, PathBuf, f32)], separate_tracks: bool, duration: f32, label: &str, out: &Path) -> Vec<String> {
    let mut args = vec!["-hide_banner".into(), "-loglevel".into(), "error".into(), "-threads".into(), "1".into(), "-y".into()];
    args.extend(["-f".into(), "mpegts".into(), "-i".into(), video.display().to_string()]);
    for (_, path, _) in audio_tracks {
        args.push("-i".into());
        args.push(path.display().to_string());
    }
    args.extend(["-map".into(), "0:v".into()]);
    let n = audio_tracks.len();
    let mix = n >= 2;
    let sep = n == 1 || separate_tracks;
    if n > 0 {
        let mut chains: Vec<String> = audio_tracks
            .iter()
            .enumerate()
            .map(|(k, (_, _, v))| {
                let out = match (mix, sep) {
                    (true, true) => format!(",asplit=2[s{k}][m{k}]"),
                    (true, false) => format!("[m{k}]"),
                    _ => format!("[s{k}]"),
                };
                format!("[{}:a]volume={:.2}{out}", k + 1, v.clamp(0.0, 2.0))
            })
            .collect();
        if mix {
            let inputs: String = (0..n).map(|k| format!("[m{k}]")).collect();
            chains.push(format!("{inputs}amix=inputs={n}:normalize=0[mix]"));
        }
        args.extend(["-filter_complex".into(), chains.join(";")]);
        let mut titles: Vec<(String, &str)> = Vec::new();
        if mix {
            titles.push(("[mix]".into(), "Mix"));
        }
        if sep {
            titles.extend(audio_tracks.iter().enumerate().map(|(k, (t, _, _))| (format!("[s{k}]"), *t)));
        }
        for (k, (label, title)) in titles.iter().enumerate() {
            args.extend(["-map".into(), label.clone(), format!("-metadata:s:a:{k}"), format!("title={title}")]);
            args.extend([format!("-disposition:a:{k}"), if k == 0 { "default".into() } else { "0".into() }]);
        }
    }
    args.extend(["-c:v".into(), "copy".into()]);
    if n > 0 {
        args.extend(["-c:a".into(), "aac".into(), "-b:a".into(), "160k".into()]);
    }
    args.extend([
        "-t".into(),
        format!("{duration:.2}"),
        "-movflags".into(),
        "+faststart".into(),
        "-metadata".into(),
        format!("title={label}"),
        "-metadata".into(),
        "comment=Ethone Clip".into(),
        out.display().to_string(),
    ]);
    args
}

/// Miniature au milieu du clip ; renvoie au passage la taille de la vidéo.
pub fn thumbnail(ff: &Path, video: &Path, duration: f32) -> (u32, u32) {
    let o = ffmpeg::command_low_prio(ff)
        .args(["-hide_banner", "-threads", "1", "-y", "-ss", &format!("{:.2}", duration / 2.0), "-i"])
        .arg(video)
        .args(["-frames:v", "1", "-vf", "scale=640:-2", "-q:v", "4"])
        .arg(video.with_extension("jpg"))
        .output();
    let text = o.map(|o| String::from_utf8_lossy(&o.stderr).into_owned()).unwrap_or_default();
    size_from_log(&text).unwrap_or((0, 0))
}

/// Capture d'écran en PNG dans « Captures » : dernière image du tampon `ts` si l'enregistreur tourne,
/// sinon l'écran capturé directement (marche en fenêtré et en plein écran fenêtré).
pub fn screenshot(ff: Option<&Path>, ts: Option<(Vec<u8>, f32)>, game: &str, s: &Settings) -> Result<PathBuf, String> {
    let dir = s.output().join("Captures");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let base = s.file_name(game, "Capture", SystemTime::now());
    let mut out = dir.join(format!("{base}.png"));
    for n in 2.. {
        if !out.exists() {
            break;
        }
        out = dir.join(format!("{base} ({n}).png"));
    }
    if let (Some(ff), Some((ts, secs))) = (ff, ts) {
        let tmp = settings::dir().join("tmp").join("capture.ts");
        let _ = std::fs::create_dir_all(tmp.parent().unwrap_or(Path::new(".")));
        std::fs::write(&tmp, ts).map_err(|e| e.to_string())?;
        let ok = ffmpeg::command_low_prio(ff)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(&tmp)
            .args(["-ss", &format!("{:.2}", (secs - 0.25).max(0.0)), "-frames:v", "1", "-update", "1"])
            .arg(&out)
            .status()
            .is_ok_and(|st| st.success());
        let _ = std::fs::remove_file(&tmp);
        if ok && out.is_file() {
            return Ok(out);
        }
    }
    let (px, w, h) = super::screencap::grab(s.monitor as usize, [0.0, 0.0, 1.0, 1.0], 0, 0).ok_or("capture de l'écran impossible")?;
    let rgba: Vec<u8> = px.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], 255]).collect();
    image::RgbaImage::from_raw(w as u32, h as u32, rgba).ok_or("image vide")?.save(&out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Cherche « 1920x1080 » dans la description du flux vidéo affichée par FFmpeg.
pub fn size_from_log(log: &str) -> Option<(u32, u32)> {
    let line = log.lines().find(|l| l.contains("Video:"))?;
    line.split([' ', ',']).find_map(|tok| {
        let (w, h) = tok.split_once('x')?;
        Some((w.parse().ok()?, h.parse().ok()?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mux_args_builds_separate_and_mixed_three_track_commands() {
        let v = PathBuf::from("video.ts");
        let tracks = vec![("Jeu", PathBuf::from("jeu.wav"), 1.0), ("Discord", PathBuf::from("discord.wav"), 0.5), ("Micro", PathBuf::from("micro.wav"), 1.2)];
        let out = PathBuf::from("out.mp4");

        let sep = mux_args(&v, &tracks, true, 12.5, "Kill", &out).join(" ");
        assert!(sep.contains("[2:a]volume=0.50,asplit=2[s1][m1]"), "{sep}");
        assert!(sep.contains("-map [mix] -metadata:s:a:0 title=Mix -disposition:a:0 default"), "{sep}");
        assert!(sep.contains("-map [s0] -metadata:s:a:1 title=Jeu -disposition:a:1 0"), "{sep}");
        assert!(sep.contains("-map [s2] -metadata:s:a:3 title=Micro"), "{sep}");

        let mixed = mux_args(&v, &tracks, false, 12.5, "Kill", &out).join(" ");
        assert!(mixed.contains("[m0][m1][m2]amix=inputs=3:normalize=0[mix]"), "{mixed}");
        assert!(!mixed.contains("[s0]"), "{mixed}");

        let single = mux_args(&v, &tracks[..1], false, 12.5, "Kill", &out).join(" ");
        assert!(single.contains("[1:a]volume=1.00[s0]") && single.contains("title=Jeu"), "{single}");
    }
}
