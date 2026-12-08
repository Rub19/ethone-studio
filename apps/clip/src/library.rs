//! Les clips sur le disque : `Nom.mp4`, sa miniature `Nom.jpg` et ses infos `Nom.json`.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub title: Option<String>,
    pub game: String,
    pub event: String,
    pub duration: f32,
    pub width: u32,
    pub height: u32,
    /// Secondes depuis 1970.
    pub created: u64,
    /// Instants des événements, en secondes depuis le début du clip.
    pub marks: Vec<(f32, String)>,
    pub favorite: bool,
    /// Pistes audio présentes dans le fichier (« Jeu », « Discord », « Micro »).
    pub tracks: Vec<String>,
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
        if let Some(t) = &self.meta.title
            && !t.trim().is_empty()
        {
            return t.trim().to_string();
        }
        self.video.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum DateRange {
    #[default]
    All,
    Today,
    Week,
    Month,
}

pub const DATE_RANGES: [&str; 4] = ["Toutes dates", "Aujourd'hui", "7 jours", "30 jours"];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SortBy {
    #[default]
    Recent,
    Oldest,
    Longest,
    Largest,
}

pub const SORT_MODES: [&str; 4] = ["Plus récents", "Plus anciens", "Plus longs", "Plus lourds"];

#[derive(Clone, Debug, Default)]
pub struct Query {
    pub search: String,
    pub game: Option<String>,
    pub date: DateRange,
    pub favorites_only: bool,
    pub sort: SortBy,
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

/// Supprime les clips non favoris les plus anciens tant que le dossier dépasse `max_bytes`.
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
        if item.meta.favorite {
            continue;
        }
        if delete(item).is_ok() {
            total -= item.size;
            removed += 1;
        }
    }
    removed
}

pub fn filter_and_sort<'a>(items: &'a [Item], q: &Query, now_secs: u64) -> Vec<&'a Item> {
    let needle = q.search.trim().to_ascii_lowercase();
    let min_created = match q.date {
        DateRange::All => 0,
        DateRange::Today => now_secs.saturating_sub(86_400),
        DateRange::Week => now_secs.saturating_sub(7 * 86_400),
        DateRange::Month => now_secs.saturating_sub(30 * 86_400),
    };
    let mut out: Vec<&Item> = items
        .iter()
        .filter(|i| {
            if q.favorites_only && !i.meta.favorite {
                return false;
            }
            if let Some(g) = &q.game
                && &i.meta.game != g
            {
                return false;
            }
            if i.meta.created < min_created {
                return false;
            }
            if !needle.is_empty() {
                let hay = format!(
                    "{} {} {} {}",
                    i.title().to_ascii_lowercase(),
                    i.meta.game.to_ascii_lowercase(),
                    i.meta.event.to_ascii_lowercase(),
                    i.meta.marks.iter().map(|(_, l)| l.to_ascii_lowercase()).collect::<Vec<_>>().join(" ")
                );
                if !hay.contains(&needle) {
                    return false;
                }
            }
            true
        })
        .collect();

    match q.sort {
        SortBy::Recent => out.sort_by(|a, b| b.meta.created.cmp(&a.meta.created)),
        SortBy::Oldest => out.sort_by(|a, b| a.meta.created.cmp(&b.meta.created)),
        SortBy::Longest => out.sort_by(|a, b| b.meta.duration.total_cmp(&a.meta.duration)),
        SortBy::Largest => out.sort_by(|a, b| b.size.cmp(&a.size)),
    }
    out
}

pub fn date_bucket(created: u64, now_secs: u64) -> &'static str {
    let age = now_secs.saturating_sub(created);
    if age < 86_400 {
        "Aujourd'hui"
    } else if age < 2 * 86_400 {
        "Hier"
    } else if age < 7 * 86_400 {
        "Cette semaine"
    } else {
        "Plus anciens"
    }
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_sort_and_limit_protects_favorites() {
        let dir = std::env::temp_dir().join(format!("clip-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (i, (name, fav)) in [("a", true), ("b", false), ("c", false)].iter().enumerate() {
            let v = dir.join(format!("{name}.mp4"));
            std::fs::write(&v, vec![0u8; 1000]).unwrap();
            write_meta(&v, &Meta { game: "cs2".into(), created: 100 + i as u64, favorite: *fav, ..Default::default() }).unwrap();
        }
        let items = scan(&dir);
        assert_eq!(items.iter().map(|i| i.title()).collect::<Vec<_>>(), ["c", "b", "a"]);
        assert_eq!(enforce_limit(&dir, 2000), 1);
        let left = scan(&dir);
        assert_eq!(left.len(), 2);
        // Le favori « a » est préservé : c'est « b » qui a été supprimé.
        assert!(dir.join("a.mp4").exists());
        assert!(!dir.join("b.mp4").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn filters_search_favorites_and_sorts() {
        let items = vec![
            Item {
                video: PathBuf::from("ace.mp4"),
                size: 500,
                meta: Meta { title: Some("Mon Ace".into()), game: "Valorant".into(), event: "Ace".into(), duration: 25.0, created: 1_000_000, favorite: true, ..Default::default() },
            },
            Item {
                video: PathBuf::from("goal.mp4"),
                size: 1500,
                meta: Meta { game: "Rocket League".into(), event: "But".into(), duration: 40.0, created: 900_000, favorite: false, ..Default::default() },
            },
        ];
        let q = Query { search: "ace".into(), favorites_only: true, ..Default::default() };
        let res = filter_and_sort(&items, &q, 1_000_100);
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].title(), "Mon Ace");

        let long_q = Query { sort: SortBy::Longest, ..Default::default() };
        let res2 = filter_and_sort(&items, &long_q, 1_000_100);
        assert_eq!(res2[0].meta.game, "Rocket League");
        assert_eq!(date_bucket(1_000_000, 1_000_100), "Aujourd'hui");
    }
}
