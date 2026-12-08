//! Détection automatique des jeux installés sur le PC (Steam, Epic Games, Riot Games, PC)
//! à partir des manifestes locaux, sans balayer tout le disque.

use crate::games::GAMES;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledGame {
    pub key: String,
    pub known_id: Option<&'static str>,
    pub name: String,
    pub exe_name: String,
    pub exe_path: Option<PathBuf>,
    pub launcher: &'static str,
    pub steam_appid: Option<u32>,
    /// Logo du paquet (jeux Xbox), meilleur que l'icône du `.exe`.
    pub logo: Option<PathBuf>,
}

#[derive(Clone, Debug, Default)]
pub struct ScanResult {
    pub known: HashMap<&'static str, InstalledGame>,
    pub extras: Vec<InstalledGame>,
}

/// Extrait `(appid, name, installdir)` d'un fichier `appmanifest_*.acf` de Steam.
pub fn parse_steam_acf(text: &str) -> Option<(u32, String, String)> {
    let mut appid: Option<u32> = None;
    let mut name: Option<String> = None;
    let mut installdir: Option<String> = None;
    for line in text.lines() {
        let mut parts = line.split('"').filter(|s| !s.trim().is_empty());
        let Some(k) = parts.next() else { continue };
        let Some(v) = parts.next() else { continue };
        match k {
            "appid" => appid = v.parse().ok(),
            "name" => name = Some(v.to_string()),
            "installdir" => installdir = Some(v.to_string()),
            _ => {}
        }
    }
    Some((appid?, name?, installdir?))
}

/// Extrait `(display_name, exe_path)` d'un manifeste `.item` d'Epic Games.
pub fn parse_epic_manifest(text: &str) -> Option<(String, PathBuf)> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let name = v["DisplayName"].as_str()?.trim().to_string();
    let loc = v["InstallLocation"].as_str()?;
    let exe = v["LaunchExecutable"].as_str()?;
    if name.is_empty() || loc.is_empty() || exe.is_empty() {
        return None;
    }
    Some((name, PathBuf::from(loc).join(exe)))
}

/// Extrait `(nom, exe, logo)` d'un `MicrosoftGame.Config` (jeux Xbox sur PC).
pub fn parse_xbox_config(text: &str) -> Option<(String, String, Option<String>)> {
    let attr = |key: &str| {
        let i = text.find(&format!("{key}=\""))? + key.len() + 2;
        let v = &text[i..i + text[i..].find('"')?];
        (!v.is_empty()).then(|| v.to_string())
    };
    let exe = attr("<Executable Name")?;
    let name = attr("DefaultDisplayName")?;
    let logo = attr("Square480x480Logo").or_else(|| attr("Square150x150Logo")).or_else(|| attr("StoreLogo"));
    Some((name, exe, logo))
}

/// Les lecteurs présents (`C:\`, `D:\`…).
fn drives() -> Vec<PathBuf> {
    (b'C'..=b'Z').map(|c| PathBuf::from(format!("{}:\\", c as char))).filter(|p| p.is_dir()).collect()
}

/// La plus grande variante d'un logo (`Logo.scale-400.png` plutôt que `Logo.png`).
fn best_logo(dir: &Path, file: &str) -> Option<PathBuf> {
    let base = dir.join(file);
    let stem = Path::new(file).file_stem()?.to_string_lossy().into_owned();
    ["scale-400", "scale-200", "targetsize-256"]
        .iter()
        .map(|v| dir.join(format!("{stem}.{v}.png")))
        .chain(Some(base))
        .find(|p| p.is_file())
}

fn is_ignored_title(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    [
        "steamworks common",
        "proton ",
        "steam linux runtime",
        "dedicated server",
        "redistributable",
        "directx",
        "soundtrack",
        "benchmark",
        "wallpaper engine",
        "launcher",
        "social club",
        "riot client",
        "ea app",
        "ubisoft connect",
    ]
    .iter()
    .any(|p| low.contains(p))
}

fn is_helper_exe(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    [
        "unins",
        "crash",
        "redist",
        "dxsetup",
        "vcredist",
        "prereq",
        "easyanticheat",
        "battleye",
        "eac_",
        "be_",
        "launcher",
        "bootstrapper",
        "updater",
        "helper",
        "webview",
        "cef",
    ]
    .iter()
    .any(|p| low.contains(p))
}

fn find_exes_shallow(dir: &Path, max_depth: usize, out: &mut Vec<(PathBuf, u64)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if max_depth > 0 {
                find_exes_shallow(&p, max_depth - 1, out);
            }
        } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
            let size = entry.metadata().map_or(0, |m| m.len());
            out.push((p, size));
        }
    }
}

fn pick_best_exe(install_dir: &Path, known_exes: Option<&[&str]>) -> Option<PathBuf> {
    let mut found = Vec::new();
    find_exes_shallow(install_dir, 3, &mut found);
    if let Some(targets) = known_exes
        && let Some((p, _)) = found.iter().find(|(p, _)| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| targets.iter().any(|t| t.eq_ignore_ascii_case(n)))
        })
    {
        return Some(p.clone());
    }
    found
        .into_iter()
        .filter(|(p, _)| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| !is_helper_exe(n))
        })
        .max_by_key(|(_, sz)| *sz)
        .map(|(p, _)| p)
}

#[cfg(windows)]
pub fn scan() -> ScanResult {
    let mut res = ScanResult::default();
    let mut seen_exes: HashSet<String> = HashSet::new();

    let mut register_candidate = |name: String, exe_path: Option<PathBuf>, launcher: &'static str, appid: Option<u32>, logo: Option<PathBuf>| {
        let exe_name = exe_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if exe_name.is_empty() {
            return;
        }
        let known = appid
            .and_then(|id| GAMES.iter().find(|g| g.steam_appid == Some(id)))
            .or_else(|| GAMES.iter().find(|g| g.exes.iter().any(|x| x.eq_ignore_ascii_case(&exe_name))))
            .or_else(|| GAMES.iter().find(|g| g.name.eq_ignore_ascii_case(&name)));

        if let Some(g) = known {
            let entry = res.known.entry(g.id).or_insert_with(|| InstalledGame {
                key: g.id.to_string(),
                known_id: Some(g.id),
                name: g.name.to_string(),
                exe_name: exe_name.clone(),
                exe_path: exe_path.clone(),
                launcher,
                steam_appid: g.steam_appid.or(appid),
                logo: None,
            });
            if entry.exe_path.is_none() && exe_path.is_some() {
                entry.exe_path = exe_path;
            }
            if entry.logo.is_none() {
                entry.logo = logo;
            }
            return;
        }

        let key = exe_name.to_ascii_lowercase();
        if seen_exes.insert(key.clone()) {
            res.extras.push(InstalledGame {
                key,
                known_id: None,
                name,
                exe_name,
                exe_path,
                launcher,
                steam_appid: appid,
                logo,
            });
        }
    };

    // 1. Steam
    if let Some(steam) = crate::agent::win::steam_path() {
        for lib in crate::detect::gsi::steam_libraries(&steam) {
            let apps_dir = lib.join("steamapps");
            let Ok(rd) = std::fs::read_dir(&apps_dir) else { continue };
            for entry in rd.flatten() {
                let p = entry.path();
                let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !fname.starts_with("appmanifest_") || !fname.ends_with(".acf") {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&p) else { continue };
                let Some((appid, name, installdir)) = parse_steam_acf(&text) else { continue };
                if is_ignored_title(&name) {
                    continue;
                }
                let full_dir = apps_dir.join("common").join(installdir);
                if !full_dir.is_dir() {
                    continue;
                }
                let known_exes = GAMES.iter().find(|g| g.steam_appid == Some(appid)).map(|g| g.exes);
                let exe = pick_best_exe(&full_dir, known_exes);
                register_candidate(name, exe, "Steam", Some(appid), None);
            }
        }
    }

    // 2. Epic Games
    let epic_manifests = Path::new(r"C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests");
    if let Ok(rd) = std::fs::read_dir(epic_manifests) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension().is_none_or(|e| !e.eq_ignore_ascii_case("item")) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&p) else { continue };
            let Some((name, exe)) = parse_epic_manifest(&text) else { continue };
            if is_ignored_title(&name) || !exe.is_file() {
                continue;
            }
            register_candidate(name, Some(exe), "Epic", None, None);
        }
    }

    // 3. Riot Games & emplacements courants PC
    // 3. Xbox (Game Pass, Microsoft Store) : MicrosoftGame.Config de chaque jeu.
    let drives = drives();
    for d in &drives {
        let Ok(rd) = std::fs::read_dir(d.join("XboxGames")) else { continue };
        for entry in rd.flatten() {
            let content = entry.path().join("Content");
            let Ok(text) = std::fs::read_to_string(content.join("MicrosoftGame.Config")) else { continue };
            let Some((name, exe, logo)) = parse_xbox_config(&text) else { continue };
            let logo = logo.and_then(|l| best_logo(&content, &l));
            // Le lanceur Minecraft ouvre l'édition Java : on le range sous Minecraft, avec son logo.
            let name = if name.to_ascii_lowercase().starts_with("minecraft") { "Minecraft".to_string() } else { name };
            if is_ignored_title(&name) {
                continue;
            }
            register_candidate(name, Some(content.join(exe)), "Xbox", None, logo);
        }
    }

    // 4. Dossiers des autres boutiques (GOG, Ubisoft, EA, Rockstar) et dossiers « Games ».
    for d in &drives {
        for (rel, launcher) in [
            (r"Program Files (x86)\GOG Galaxy\Games", "GOG"),
            ("GOG Games", "GOG"),
            (r"Program Files (x86)\Ubisoft\Ubisoft Game Launcher\games", "Ubisoft"),
            (r"Program Files\EA Games", "EA"),
            (r"Program Files\Electronic Arts", "EA"),
            (r"Program Files\Rockstar Games", "Rockstar"),
            ("Games", "PC"),
        ] {
            let Ok(rd) = std::fs::read_dir(d.join(rel)) else { continue };
            for entry in rd.flatten() {
                let dir = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if !dir.is_dir() || is_ignored_title(&name) {
                    continue;
                }
                if let Some(exe) = pick_best_exe(&dir, None) {
                    register_candidate(name, Some(exe), launcher, None, None);
                }
            }
        }
    }

    // 5. Riot Games & emplacements courants PC
    let direct_candidates: [(&str, &str, &str); 5] = [
        ("Valorant", "Riot", r"C:\Riot Games\VALORANT\live\ShooterGame\Binaries\Win64\VALORANT-Win64-Shipping.exe"),
        ("League of Legends", "Riot", r"C:\Riot Games\League of Legends\Game\League of Legends.exe"),
        ("Overwatch 2", "Battle.net", r"C:\Program Files (x86)\Overwatch\_retail_\Overwatch.exe"),
        ("Overwatch 2", "Battle.net", r"C:\Program Files\Overwatch\_retail_\Overwatch.exe"),
        ("Minecraft", "PC", r"C:\Program Files (x86)\Minecraft Launcher\MinecraftLauncher.exe"),
    ];
    for (name, launcher, path) in direct_candidates {
        let p = PathBuf::from(path);
        if p.is_file() {
            register_candidate(name.into(), Some(p), launcher, None, None);
        }
    }

    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        for fivem in [local.join("FiveM").join("FiveM.exe"), local.join("Programs").join("Minecraft Launcher").join("MinecraftLauncher.exe")] {
            if fivem.is_file() {
                let name = if fivem.to_string_lossy().contains("FiveM") { "GTA V / FiveM" } else { "Minecraft" };
                register_candidate(name.into(), Some(fivem), "PC", None, None);
            }
        }
    }

    // Aussi détecter les autres emplacements Riot depuis ProgramData\Riot Games\Metadata
    let riot_meta = Path::new(r"C:\ProgramData\Riot Games\Metadata");
    for (sub, name, rel_exe) in [
        ("valorant.live", "Valorant", r"ShooterGame\Binaries\Win64\VALORANT-Win64-Shipping.exe"),
        ("league_of_legends.live", "League of Legends", r"Game\League of Legends.exe"),
    ] {
        let yaml = riot_meta.join(sub).join(format!("{sub}.product_settings.yaml"));
        if let Ok(text) = std::fs::read_to_string(&yaml)
            && let Some(root) = parse_riot_install_path(&text)
        {
            let exe = PathBuf::from(root).join(rel_exe);
            if exe.is_file() {
                register_candidate(name.into(), Some(exe), "Riot", None, None);
            }
        }
    }

    res.extras.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
    res
}

pub fn parse_riot_install_path(yaml: &str) -> Option<String> {
    for line in yaml.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("product_install_full_path:") {
            let p = rest.trim().trim_matches('"').trim_matches('\'');
            if !p.is_empty() {
                return Some(p.replace('/', "\\"));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_steam_acf_and_epic_item() {
        let acf = r#"
"AppState"
{
	"appid"		"730"
	"name"		"Counter-Strike 2"
	"installdir"		"Counter-Strike Global Offensive"
}
"#;
        assert_eq!(parse_steam_acf(acf), Some((730, "Counter-Strike 2".into(), "Counter-Strike Global Offensive".into())));

        let epic = r#"{"DisplayName":"Fortnite","InstallLocation":"C:\\Games\\Fortnite","LaunchExecutable":"FortniteGame\\Binaries\\Win64\\FortniteClient-Win64-Shipping.exe"}"#;
        let (name, exe) = parse_epic_manifest(epic).unwrap();
        assert_eq!(name, "Fortnite");
        assert!(exe.to_string_lossy().ends_with("FortniteClient-Win64-Shipping.exe"));
    }

    #[test]
    fn parses_xbox_config() {
        let cfg = r#"<Game><ExecutableList><Executable Name="Minecraft.Windows.exe" TargetDeviceFamily="PC"/></ExecutableList>
<ShellVisuals DefaultDisplayName="Minecraft for Windows" StoreLogo="StoreLogo.png" Square150x150Logo="Logo.png" Square480x480Logo="LargeLogo.png"/></Game>"#;
        assert_eq!(parse_xbox_config(cfg), Some(("Minecraft for Windows".into(), "Minecraft.Windows.exe".into(), Some("LargeLogo.png".into()))));
        assert_eq!(parse_xbox_config("<Game/>"), None);
    }

    #[test]
    fn parses_riot_yaml() {
        let yaml = "product_install_full_path: \"D:/Riot Games/VALORANT/live\"\n";
        assert_eq!(parse_riot_install_path(yaml), Some(r"D:\Riot Games\VALORANT\live".into()));
    }
}
