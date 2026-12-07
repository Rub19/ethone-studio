//! Les clips sur le disque : `Nom.mp4`, sa miniature `Nom.jpg` et ses infos `Nom.json`.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub game: String,
    pub event: String,
    pub duration: f32,
    pub width: u32,
    pub height: u32,
    /// Secondes depuis 1970.
    pub created: u64,
    /// Instants des événements, en secondes depuis le début du clip.
    pub marks: Vec<(f32, String)>,
    pub cloud_id: Option<String>,
    pub share_url: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub video: PathBuf,
    pub meta: Meta,
    pub size: u64,
}

impl Item {
    pub fn thumb(&self) -> PathBuf {
        self.video.with_extension("jpg")
    }

    pub fn title(&self) -> String {
        self.video.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

pub fn meta_path(video: &Path) -> PathBuf {
    video.with_extension("json")
}

pub fn read_meta(video: &Path) -> Meta {
    std::fs::read_to_string(meta_path(video)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn write_meta(video: &Path, meta: &Meta) -> Result<(), String> {
    std::fs::write(meta_path(video), serde_json::to_vec_pretty(meta).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// Tous les clips du dossier, les plus récents d'abord.
pub fn scan(dir: &Path) -> Vec<Item> {
    let mut items: Vec<Item> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")))
        .map(|video| {
            let md = std::fs::metadata(&video).ok();
            let mut meta = read_meta(&video);
            if meta.created == 0 {
                meta.created = md.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
            }
            Item { size: md.map_or(0, |m| m.len()), video, meta }
        })
        .collect();
    items.sort_by(|a, b| b.meta.created.cmp(&a.meta.created));
    items
}

pub fn delete(item: &Item) -> Result<(), String> {
    std::fs::remove_file(&item.video).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(item.thumb());
    let _ = std::fs::remove_file(meta_path(&item.video));
    Ok(())
}

/// Supprime les clips les plus anciens tant que le dossier dépasse `max_bytes`.
pub fn enforce_limit(dir: &Path, max_bytes: u64) -> usize {
    if max_bytes == 0 {
        return 0;
    }
    let items = scan(dir);
    let mut total: u64 = items.iter().map(|i| i.size).sum();
    let mut removed = 0;
    for item in items.iter().rev() {
        if total <= max_bytes {
            break;
        }
        if delete(item).is_ok() {
            total -= item.size;
            removed += 1;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_sort_and_limit() {
        let dir = std::env::temp_dir().join(format!("clip-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (i, name) in ["a", "b", "c"].iter().enumerate() {
            let v = dir.join(format!("{name}.mp4"));
            std::fs::write(&v, vec![0u8; 1000]).unwrap();
            write_meta(&v, &Meta { game: "cs2".into(), created: 100 + i as u64, ..Default::default() }).unwrap();
        }
        let items = scan(&dir);
        assert_eq!(items.iter().map(|i| i.title()).collect::<Vec<_>>(), ["c", "b", "a"]);
        assert_eq!(enforce_limit(&dir, 2000), 1);
        assert_eq!(scan(&dir).len(), 2);
        assert!(!dir.join("a.json").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
