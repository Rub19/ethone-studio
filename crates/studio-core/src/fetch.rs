//! Large downloads (several GB): resumed after an interruption, checked against their SHA-256,
//! cancellable. A file is only usable once its `.ok` mark exists next to it.

use crate::hex;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

fn mark(dest: &Path) -> PathBuf {
    let mut p = dest.as_os_str().to_owned();
    p.push(".ok");
    PathBuf::from(p)
}

fn part(dest: &Path) -> PathBuf {
    let mut p = dest.as_os_str().to_owned();
    p.push(".part");
    PathBuf::from(p)
}

/// The file was downloaded completely and its checksum matched.
pub fn fetched(dest: &Path) -> bool {
    dest.exists() && mark(dest).exists()
}

/// Bytes already on disk for `dest` (complete or partial).
pub fn have(dest: &Path) -> u64 {
    if fetched(dest) {
        return fs::metadata(dest).map_or(0, |m| m.len());
    }
    fs::metadata(part(dest)).map_or(0, |m| m.len())
}

/// Deletes `dest`, its mark and any partial download. Missing files are fine.
pub fn forget(dest: &Path) -> std::io::Result<()> {
    for p in [mark(dest), part(dest), dest.to_path_buf()] {
        match fs::remove_file(&p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

/// Downloads `url` to `dest`, resuming a previous partial download, and checks `sha256`.
/// `progress(bytes on disk, total)` is called as data arrives; setting `cancel` stops cleanly
/// and keeps what was received for next time.
pub fn fetch(url: &str, dest: &Path, sha256: &str, size: u64, cancel: &AtomicBool, progress: impl Fn(u64, u64)) -> Result<(), String> {
    if fetched(dest) {
        progress(size, size);
        return Ok(());
    }
    if let Some(d) = dest.parent() {
        fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = part(dest);
    let mut start = fs::metadata(&tmp).map_or(0, |m| m.len());
    if start > size {
        let _ = fs::remove_file(&tmp);
        start = 0;
    }
    let mut hasher = Sha256::new();
    if start > 0 {
        let mut f = fs::File::open(&tmp).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = f.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
    }
    if start < size {
        let req = ureq::get(url);
        let req = if start > 0 { req.header("Range", &format!("bytes={start}-")) } else { req };
        let mut res = req.call().map_err(|e| e.to_string())?;
        if start > 0 && res.status() != 206 {
            // the server ignored the range: start over
            start = 0;
            hasher = Sha256::new();
        }
        let mut file = fs::OpenOptions::new().create(true).write(true).append(start > 0).truncate(start == 0).open(&tmp).map_err(|e| e.to_string())?;
        let mut reader = res.body_mut().with_config().limit(u64::MAX).reader();
        let mut buf = vec![0u8; 1 << 20];
        let mut done = start;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err("Téléchargement interrompu".into());
            }
            let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            done += n as u64;
            progress(done, size);
        }
    }
    if !hex(&hasher.finalize()).eq_ignore_ascii_case(sha256) {
        let _ = fs::remove_file(&tmp);
        return Err("Fichier corrompu (SHA-256 différent), il sera retéléchargé".into());
    }
    let _ = fs::remove_file(dest);
    fs::rename(&tmp, dest).map_err(|e| e.to_string())?;
    fs::write(mark(dest), sha256).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_and_parts_sit_next_to_the_file() {
        let d = std::env::temp_dir().join("ethone-fetch-test").join("model.gguf");
        assert!(mark(&d).ends_with("model.gguf.ok"));
        assert!(part(&d).ends_with("model.gguf.part"));
        assert!(!fetched(&d));
        assert_eq!(have(&d), 0);
    }
}
