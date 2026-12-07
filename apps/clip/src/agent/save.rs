//! Du tampon au fichier : MPEG-TS + WAV → MP4 (vidéo copiée, son en AAC), miniature et infos.

use super::capture::Snapshot;
use super::ffmpeg;
use crate::library::{self, Meta};
use crate::ring::wav;
use crate::settings::{self, Settings};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub struct Job {
    pub snap: Snapshot,
    pub game: String,
    pub label: String,
    pub marks: Vec<(Instant, String)>,
}

pub fn save(ff: &Path, job: Job, s: &Settings) -> Result<PathBuf, String> {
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
    let result = mux(ff, &job, s, &tmp, &out);
    let _ = std::fs::remove_dir_all(&tmp);
    result?;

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
        ..Default::default()
    };
    library::write_meta(&out, &meta)?;
    library::enforce_limit(&dir, u64::from(s.max_disk_gb) << 30);
    Ok(out)
}

fn mux(ff: &Path, job: &Job, s: &Settings, tmp: &Path, out: &Path) -> Result<(), String> {
    let video = tmp.join("video.ts");
    std::fs::write(&video, &job.snap.ts).map_err(|e| e.to_string())?;
    let mut inputs = vec![video];
    for (name, pcm) in [("jeu.wav", &job.snap.game), ("micro.wav", &job.snap.mic)] {
        if let Some((samples, rate, ch)) = pcm {
            let p = tmp.join(name);
            std::fs::write(&p, wav(samples, *rate, *ch)).map_err(|e| e.to_string())?;
            inputs.push(p);
        }
    }
    let duration = job.snap.end.saturating_duration_since(job.snap.start).as_secs_f32();
    let mut cmd = ffmpeg::command(ff);
    cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);
    for i in &inputs {
        cmd.arg("-i").arg(i);
    }
    cmd.args(["-map", "0:v"]);
    let tracks = inputs.len() - 1;
    if tracks == 2 && !s.separate_tracks {
        cmd.args(["-filter_complex", "[1:a][2:a]amix=inputs=2:normalize=0[a]", "-map", "[a]"]);
    } else {
        for k in 1..=tracks {
            cmd.args(["-map", &format!("{k}:a")]);
        }
        let names: Vec<&str> = [job.snap.game.as_ref().map(|_| "Jeu"), job.snap.mic.as_ref().map(|_| "Micro")].into_iter().flatten().collect();
        for (k, n) in names.iter().enumerate() {
            cmd.args([format!("-metadata:s:a:{k}"), format!("title={n}")]);
        }
    }
    cmd.args(["-c:v", "copy", "-c:a", "aac", "-b:a", "160k", "-t", &format!("{duration:.2}"), "-movflags", "+faststart"]);
    cmd.args(["-metadata", &format!("title={}", job.label), "-metadata", "comment=Ethone Clip"]);
    cmd.arg(out);
    let o = cmd.output().map_err(|e| e.to_string())?;
    if !o.status.success() {
        let _ = std::fs::remove_file(out);
        return Err(format!("assemblage du clip : {}", String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("erreur")));
    }
    Ok(())
}

/// Miniature au milieu du clip ; renvoie au passage la taille de la vidéo.
fn thumbnail(ff: &Path, video: &Path, duration: f32) -> (u32, u32) {
    let o = ffmpeg::command(ff)
        .args(["-hide_banner", "-y", "-ss", &format!("{:.2}", duration / 2.0), "-i"])
        .arg(video)
        .args(["-frames:v", "1", "-vf", "scale=640:-2", "-q:v", "4"])
        .arg(video.with_extension("jpg"))
        .output();
    let text = o.map(|o| String::from_utf8_lossy(&o.stderr).into_owned()).unwrap_or_default();
    size_from_log(&text).unwrap_or((0, 0))
}

/// Cherche « 1920x1080 » dans la description du flux vidéo affichée par FFmpeg.
pub fn size_from_log(log: &str) -> Option<(u32, u32)> {
    let line = log.lines().find(|l| l.contains("Video:"))?;
    line.split([' ', ',']).find_map(|tok| {
        let (w, h) = tok.split_once('x')?;
        Some((w.parse().ok()?, h.parse().ok()?))
    })
}
