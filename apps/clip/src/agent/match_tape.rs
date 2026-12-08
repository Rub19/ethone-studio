//! Partie entière : la vidéo part au fil de l'eau dans un fichier, le son est vidé des tampons
//! toutes les quelques secondes. À la fin, un MP4 avec la liste des moments pour sauter de l'un à l'autre.
//! Puis le montage des meilleurs moments : les clips de la partie mis bout à bout.

use super::capture::Recorder;
use super::ffmpeg;
use super::save;
use crate::library::{self, Meta};
use crate::settings::{self, Settings};
use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct Track {
    title: &'static str,
    path: PathBuf,
    file: BufWriter<File>,
    bytes: u32,
    vol: f32,
    ring: fn(&Recorder) -> Option<&super::audio::Ring>,
}

pub struct Tape {
    dir: PathBuf,
    game: String,
    t0: Instant,
    last: Instant,
    rec_started: Instant,
    video: std::sync::Arc<std::sync::Mutex<Option<BufWriter<File>>>>,
    tracks: Vec<Track>,
    marks: Vec<(f32, String)>,
}

impl Tape {
    pub fn start(rec: &Recorder, game: &str, s: &Settings) -> Option<Self> {
        let now = Instant::now();
        let dir = settings::dir().join("tmp").join(format!("partie-{}", SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos())));
        std::fs::create_dir_all(&dir).ok()?;
        let video = BufWriter::with_capacity(1 << 20, File::create(dir.join("video.ts")).ok()?);
        *rec.tape.lock().ok()? = Some(video);
        let mut tracks = Vec::new();
        let all: [(&str, &str, f32, fn(&Recorder) -> Option<&super::audio::Ring>); 3] = [
            ("Jeu", "jeu.wav", s.vol_game, |r| r.audio.game.as_ref()),
            ("Discord", "discord.wav", s.vol_discord, |r| r.audio.discord.as_ref()),
            ("Micro", "micro.wav", s.vol_mic, |r| r.audio.mic.as_ref()),
        ];
        for (title, name, vol, ring) in all {
            let Some(r) = ring(rec) else { continue };
            let (rate, ch) = r.lock().map(|g| (g.rate, g.channels)).ok()?;
            let path = dir.join(name);
            let mut file = BufWriter::new(File::create(&path).ok()?);
            file.write_all(&wav_header(rate, ch, 0)).ok()?;
            tracks.push(Track { title, path, file, bytes: 0, vol, ring });
        }
        Some(Self { dir, game: game.to_string(), t0: now, last: now, rec_started: rec.started_at, video: rec.tape.clone(), tracks, marks: Vec::new() })
    }

    /// L'enregistreur a redémarré (changement de réglages) : la bande ne peut pas continuer.
    pub fn same_recorder(&self, rec: &Recorder) -> bool {
        rec.started_at == self.rec_started
    }

    pub fn mark(&mut self, at: Instant, label: &str) {
        self.marks.push((at.saturating_duration_since(self.t0).as_secs_f32(), label.to_string()));
    }

    /// Vide le son des tampons vers les fichiers (toutes les 5 s, bien avant que les tampons tournent).
    pub fn pump(&mut self, rec: &Recorder, force: bool) {
        let now = Instant::now();
        if !force && now.duration_since(self.last) < Duration::from_secs(5) {
            return;
        }
        for t in &mut self.tracks {
            let Some(samples) = (t.ring)(rec).and_then(|r| r.lock().ok().map(|g| g.snapshot(self.last, now))) else { continue };
            let bytes: Vec<u8> = samples.iter().flat_map(|v| v.to_le_bytes()).collect();
            if t.file.write_all(&bytes).is_ok() {
                t.bytes = t.bytes.saturating_add(bytes.len() as u32);
            }
        }
        self.last = now;
    }

    /// Arrête la bande et assemble le MP4 de la partie (dans un fil à part).
    pub fn finish(mut self, rec: Option<&Recorder>, ff: PathBuf, s: Settings) {
        if let Some(r) = rec.filter(|r| self.same_recorder(r)) {
            self.pump(r, true);
        }
        if let Some(mut v) = self.video.lock().ok().and_then(|mut t| t.take()) {
            let _ = v.flush();
        }
        let duration = self.last.saturating_duration_since(self.t0).as_secs_f32();
        std::thread::Builder::new()
            .name("partie".into())
            .spawn(move || {
                let _ = self.assemble(&ff, &s, duration);
                let _ = std::fs::remove_dir_all(&self.dir);
            })
            .ok();
    }

    fn assemble(&mut self, ff: &Path, s: &Settings, duration: f32) -> Result<PathBuf, String> {
        if duration < 20.0 {
            return Err("partie trop courte".into());
        }
        let mut audio: Vec<(&str, PathBuf, f32)> = Vec::new();
        for t in &mut self.tracks {
            t.file.flush().map_err(|e| e.to_string())?;
            let f = t.file.get_mut();
            f.seek(SeekFrom::Start(4)).map_err(|e| e.to_string())?;
            f.write_all(&(36 + t.bytes).to_le_bytes()).map_err(|e| e.to_string())?;
            f.seek(SeekFrom::Start(40)).map_err(|e| e.to_string())?;
            f.write_all(&t.bytes.to_le_bytes()).map_err(|e| e.to_string())?;
            f.flush().map_err(|e| e.to_string())?;
            if t.bytes > 0 {
                audio.push((t.title, t.path.clone(), t.vol));
            }
        }
        let name = crate::games::name(&self.game).to_string();
        let out = free_path(&s.output(), &s.file_name(&name, "Partie entière", SystemTime::now()));
        let args = save::mux_args(&self.dir.join("video.ts"), &audio, s.separate_tracks, duration, "Partie entière", &out);
        let o = ffmpeg::command_low_prio(ff).args(&args).output().map_err(|e| e.to_string())?;
        if !o.status.success() {
            let _ = std::fs::remove_file(&out);
            return Err(String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("erreur").to_string());
        }
        let (width, height) = save::thumbnail(ff, &out, duration);
        let mut tracks: Vec<String> = Vec::new();
        if audio.len() >= 2 {
            tracks.push("Mix".into());
        }
        if audio.len() == 1 || s.separate_tracks {
            tracks.extend(audio.iter().map(|(t, _, _)| (*t).to_string()));
        }
        let meta = Meta {
            game: name,
            event: "Partie entière".into(),
            duration,
            width,
            height,
            created: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
            marks: std::mem::take(&mut self.marks),
            tracks,
            ..Default::default()
        };
        library::write_meta(&out, &meta)?;
        Ok(out)
    }
}

fn free_path(dir: &Path, base: &str) -> PathBuf {
    let _ = std::fs::create_dir_all(dir);
    let mut out = dir.join(format!("{base}.mp4"));
    for n in 2.. {
        if !out.exists() {
            break;
        }
        out = dir.join(format!("{base} ({n}).mp4"));
    }
    out
}

fn wav_header(rate: u32, ch: u16, data: u32) -> [u8; 44] {
    let mut h = [0u8; 44];
    let block = ch * 2;
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(36 + data).to_le_bytes());
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes());
    h[22..24].copy_from_slice(&ch.to_le_bytes());
    h[24..28].copy_from_slice(&rate.to_le_bytes());
    h[28..32].copy_from_slice(&(rate * u32::from(block)).to_le_bytes());
    h[32..34].copy_from_slice(&block.to_le_bytes());
    h[34..36].copy_from_slice(&16u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&data.to_le_bytes());
    h
}

/// Les clips de la partie mis bout à bout, vidéo copiée sans réencodage, son « Mix ».
pub fn montage(ff: &Path, clips: &[PathBuf], game: &str, s: &Settings) -> Result<PathBuf, String> {
    let clips: Vec<&PathBuf> = clips.iter().filter(|p| p.is_file()).collect();
    if clips.len() < 2 {
        return Err("pas assez de clips".into());
    }
    let tmp = settings::dir().join("tmp");
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let list = tmp.join(format!("montage-{}.txt", SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos())));
    let text: String = clips.iter().map(|p| format!("file '{}'\n", p.display().to_string().replace('\'', "'\\''"))).collect();
    std::fs::write(&list, text).map_err(|e| e.to_string())?;
    let name = crate::games::name(game).to_string();
    let out = free_path(&s.output(), &s.file_name(&name, "Meilleurs moments", SystemTime::now()));
    let o = ffmpeg::command_low_prio(ff)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "concat", "-safe", "0", "-i"])
        .arg(&list)
        .args(["-map", "0:v:0", "-map", "0:a:0?", "-c", "copy", "-movflags", "+faststart", "-metadata", "title=Meilleurs moments", "-metadata", "comment=Ethone Clip"])
        .arg(&out)
        .output()
        .map_err(|e| e.to_string());
    let _ = std::fs::remove_file(&list);
    let o = o?;
    if !o.status.success() {
        let _ = std::fs::remove_file(&out);
        return Err(String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("erreur").to_string());
    }
    let mut marks = Vec::new();
    let mut at = 0.0;
    for c in &clips {
        let m = library::read_meta(c);
        marks.push((at, m.title.clone().unwrap_or(m.event.clone())));
        at += m.duration;
    }
    let (width, height) = save::thumbnail(ff, &out, at);
    let meta = Meta {
        game: name,
        event: "Meilleurs moments".into(),
        duration: at,
        width,
        height,
        created: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
        marks,
        tracks: vec!["Mix".into()],
        ..Default::default()
    };
    library::write_meta(&out, &meta)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn wav_header_sizes() {
        let h = super::wav_header(48_000, 2, 400);
        assert_eq!(&h[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(h[4..8].try_into().unwrap()), 436);
        assert_eq!(u32::from_le_bytes(h[28..32].try_into().unwrap()), 192_000);
        assert_eq!(u32::from_le_bytes(h[40..44].try_into().unwrap()), 400);
    }
}
