//! Réglages de Clip, partagés entre l'interface et l'agent (un fichier JSON).
//! L'interface écrit, puis demande à l'agent de relire (`RELOAD`).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const RESOLUTIONS: [(&str, u32); 5] = [("Native", 0), ("720p", 720), ("1080p", 1080), ("1440p", 1440), ("2160p", 2160)];
pub const FPS: [u32; 4] = [30, 60, 120, 144];
pub const CODECS: [&str; 4] = ["Automatique", "H.264", "HEVC", "AV1"];
pub const ENCODERS: [&str; 4] = ["Automatique", "NVIDIA NVENC", "AMD AMF", "Intel Quick Sync"];
pub const RECORD_MODES: [&str; 2] = ["Seulement en jeu", "Toujours"];
pub const UPLOAD_MODES: [&str; 3] = ["Après la partie", "À la main", "Jamais"];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Hotkeys {
    pub short: String,
    pub short_secs: u32,
    pub long: String,
    pub long_secs: u32,
    pub marker: String,
    pub calibrate: String,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self { short: "Alt+F10".into(), short_secs: 30, long: "Alt+F11".into(), long_secs: 120, marker: "Alt+F9".into(), calibrate: "Ctrl+Alt+F9".into() }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GameSettings {
    pub enabled: bool,
    /// Événements à clipper, par identifiant (voir `games::GAMES`). Absent = valeur par défaut du jeu.
    pub events: BTreeMap<String, bool>,
    /// Zone surveillée pour la détection à l'écran : x, y, largeur, hauteur en fractions de l'écran.
    pub roi: Option<[f32; 4]>,
    /// 0,5 (tolérant) à 0,95 (strict).
    pub sensitivity: f32,
    /// Pseudo en jeu, pour les API qui listent tous les joueurs (Rocket League).
    pub player: String,
}

impl Default for GameSettings {
    fn default() -> Self {
        Self { enabled: true, events: BTreeMap::new(), roi: None, sensitivity: 0.82, player: String::new() }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Cloud {
    pub enabled: bool,
    pub server: String,
    pub key: String,
    /// Index dans `UPLOAD_MODES`.
    pub upload: u8,
    pub public_default: bool,
}

impl Default for Cloud {
    fn default() -> Self {
        Self { enabled: false, server: "https://clip.ethone.dev".into(), key: String::new(), upload: 0, public_default: false }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Index dans `RECORD_MODES`.
    pub record_mode: u8,
    /// Durée gardée en mémoire.
    pub buffer_secs: u32,
    /// Auto-clip : secondes gardées avant le premier événement et après le dernier.
    pub before_secs: u32,
    pub after_secs: u32,
    /// Des événements plus proches que ça finissent dans le même clip.
    pub merge_secs: u32,
    pub fps: u32,
    /// Hauteur de sortie, 0 = taille de l'écran.
    pub height: u32,
    pub codec: u8,
    pub encoder: u8,
    pub bitrate_mbps: u32,
    /// Écran capturé (0 = principal).
    pub monitor: u32,
    pub audio_game: bool,
    pub audio_mic: bool,
    /// Jeu et micro sur deux pistes au lieu d'un mélange.
    pub separate_tracks: bool,
    pub hotkeys: Hotkeys,
    pub games: BTreeMap<String, GameSettings>,
    /// Exécutables supplémentaires à traiter comme des jeux (raccourcis seulement).
    pub extra_games: Vec<String>,
    pub output_dir: Option<PathBuf>,
    /// {jeu} {date} {heure} {evenement}
    pub name_pattern: String,
    /// Les clips les plus anciens partent au-delà (0 = sans limite).
    pub max_disk_gb: u32,
    pub sound: bool,
    pub autostart: bool,
    pub cloud: Cloud,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            record_mode: 0,
            buffer_secs: 120,
            before_secs: 20,
            after_secs: 6,
            merge_secs: 10,
            fps: 60,
            height: 1080,
            codec: 0,
            encoder: 0,
            bitrate_mbps: 15,
            monitor: 0,
            audio_game: true,
            audio_mic: false,
            separate_tracks: true,
            hotkeys: Hotkeys::default(),
            games: BTreeMap::new(),
            extra_games: Vec::new(),
            output_dir: None,
            name_pattern: "{jeu} {date} {heure} {evenement}".into(),
            max_disk_gb: 50,
            sound: true,
            autostart: true,
            cloud: Cloud::default(),
        }
    }
}

pub fn dir() -> PathBuf {
    studio_core::data_dir().join("clip")
}

fn path() -> PathBuf {
    dir().join("settings.json")
}

impl Settings {
    pub fn load() -> Self {
        std::fs::read_to_string(path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
        let tmp = path().with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path()).map_err(|e| e.to_string())
    }

    pub fn output(&self) -> PathBuf {
        self.output_dir.clone().unwrap_or_else(default_output)
    }

    pub fn game(&self, id: &str) -> GameSettings {
        self.games.get(id).cloned().unwrap_or_default()
    }

    /// Un événement est-il à clipper pour ce jeu ?
    pub fn wants(&self, game: &str, event: &str) -> bool {
        let g = self.game(game);
        g.enabled && g.events.get(event).copied().unwrap_or_else(|| crate::games::default_on(game, event))
    }

    /// Mémoire prise par le tampon vidéo, en Mo.
    pub fn buffer_mb(&self) -> u32 {
        let audio = if self.audio_game { 192 } else { 0 } + if self.audio_mic { 96 } else { 0 }; // ko/s en PCM 16 bits
        (self.bitrate_mbps * 1000 / 8 + audio) * self.buffer_secs / 1000
    }

    /// Nom de fichier (sans extension) d'un clip.
    pub fn file_name(&self, game: &str, event: &str, now: std::time::SystemTime) -> String {
        let (date, heure) = local_stamp(now);
        let name = self.name_pattern.replace("{jeu}", game).replace("{date}", &date).replace("{heure}", &heure).replace("{evenement}", event);
        let clean: String = name.chars().filter(|c| !"\\/:*?\"<>|".contains(*c)).collect();
        let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
        if clean.is_empty() { format!("Clip {date} {heure}") } else { clean }
    }
}

fn default_output() -> PathBuf {
    let base = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("Videos").join("Ethone Clip")
}

/// Date et heure locales « 2026-12-07 » « 21h04m09 », sans dépendance de fuseau : l'heure locale vient de Windows.
pub fn local_stamp(t: std::time::SystemTime) -> (String, String) {
    let secs = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) + local_offset_secs();
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil(days);
    (format!("{y:04}-{m:02}-{d:02}"), format!("{:02}h{:02}m{:02}", rem / 3600, rem % 3600 / 60, rem % 60))
}

/// Jours depuis 1970 → (année, mois, jour). Algorithme de Howard Hinnant.
fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

#[cfg(windows)]
fn local_offset_secs() -> i64 {
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let mut tz = TIME_ZONE_INFORMATION::default();
    let r = unsafe { GetTimeZoneInformation(&mut tz) };
    let bias = tz.Bias + if r == 2 { tz.DaylightBias } else { tz.StandardBias };
    -(bias as i64) * 60
}

#[cfg(not(windows))]
fn local_offset_secs() -> i64 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_429), (2025, 12, 7));
        assert_eq!(civil(11_016), (2000, 2, 29));
    }

    #[test]
    fn names_are_clean() {
        let s = Settings { name_pattern: "{jeu}/{evenement}: {date}".into(), ..Default::default() };
        let n = s.file_name("Valorant", "Ace", std::time::UNIX_EPOCH);
        assert!(!n.contains('/') && !n.contains(':'));
        assert!(n.starts_with("ValorantAce"));
    }

    #[test]
    fn buffer_estimate() {
        let s = Settings { bitrate_mbps: 16, buffer_secs: 100, audio_game: false, audio_mic: false, ..Default::default() };
        assert_eq!(s.buffer_mb(), 200);
    }
}
