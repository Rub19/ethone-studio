//! Counter-Strike 2 et Dota 2 : Game State Integration de Valve.
//! Un petit fichier .cfg dans le dossier du jeu lui demande d'envoyer son état à http://127.0.0.1:47812.

use super::{Out, hit};
use crate::clipper::Hit;
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const PORT: u16 = 47_812;
const CFG_NAME: &str = "gamestate_integration_ethoneclip.cfg";

/// Mémoire du dernier état reçu, pour transformer des compteurs en événements.
#[derive(Default)]
pub struct Tracker {
    cs_round: Option<(u64, u64, u64)>, // manche, kills de la manche, headshots de la manche
    cs_last_win: Option<u64>,
    dota: Option<(u64, u64)>, // kills, morts
    dota_won: bool,
}

impl Tracker {
    pub fn feed(&mut self, v: &Value) -> Vec<Hit> {
        match v["provider"]["appid"].as_u64() {
            Some(730) => self.cs2(v),
            Some(570) => self.dota(v),
            _ => Vec::new(),
        }
    }

    fn cs2(&mut self, v: &Value) -> Vec<Hit> {
        let mut out = Vec::new();
        // Seulement quand c'est bien toi qui joues (pas en spectateur d'un coéquipier).
        let me = v["provider"]["steamid"].as_str();
        if me.is_none() || v["player"]["steamid"].as_str() != me {
            return out;
        }
        let st = &v["player"]["state"];
        let round = v["map"]["round"].as_u64().unwrap_or(0);
        let kills = st["round_kills"].as_u64().unwrap_or(0);
        let hs = st["round_killhs"].as_u64().unwrap_or(0);
        if let Some((r, k0, h0)) = self.cs_round
            && r == round
            && kills > k0
        {
            let new_hs = hs.saturating_sub(h0);
            for i in 0..(kills - k0) {
                let headshot = i < new_hs;
                out.push(if headshot { hit("cs2", "headshot", "Headshot", 2, true) } else { hit("cs2", "kill", "Kill", 1, true) });
            }
            if kills >= 5 {
                out.push(hit("cs2", "ace", "Ace", 9, false));
            } else if kills >= 2 {
                out.push(hit("cs2", "multikill", crate::games::streak_label(kills as usize, "cs2"), kills as u8 + 1, false));
            }
        }
        self.cs_round = Some((round, kills, hs));
        // Manche gagnée par ton équipe.
        let team = v["player"]["team"].as_str();
        if v["round"]["phase"].as_str() == Some("over") && team.is_some() && v["round"]["win_team"].as_str() == team && self.cs_last_win != Some(round) {
            self.cs_last_win = Some(round);
            out.push(hit("cs2", "round", "Round gagné", 1, false));
        }
        out
    }

    fn dota(&mut self, v: &Value) -> Vec<Hit> {
        let mut out = Vec::new();
        let p = &v["player"];
        let (Some(k), Some(d)) = (p["kills"].as_u64(), p["deaths"].as_u64()) else { return out };
        if let Some((k0, d0)) = self.dota {
            for _ in k0..k.max(k0) {
                out.push(hit("dota2", "kill", "Kill", 1, true));
            }
            if d > d0 {
                out.push(hit("dota2", "death", "Mort", 0, false));
            }
        }
        self.dota = Some((k, d));
        let won = v["map"]["win_team"].as_str().is_some_and(|w| Some(w) == p["team_name"].as_str());
        if won && !self.dota_won {
            out.push(hit("dota2", "win", "Victoire", 8, false));
        }
        self.dota_won = won;
        out
    }
}

/// Écoute les envois des jeux Valve.
pub fn spawn(out: Out, stop: Arc<AtomicBool>) -> std::io::Result<()> {
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, PORT)))?;
    listener.set_nonblocking(true)?;
    std::thread::Builder::new().name("gsi".into()).spawn(move || {
        let mut tracker = Tracker::default();
        while !stop.load(Ordering::Relaxed) {
            let Ok((conn, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            };
            let _ = conn.set_nonblocking(false);
            let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
            let Some(body) = read_request(&conn) else { continue };
            let mut w = &conn;
            let _ = w.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            if let Ok(v) = serde_json::from_slice::<Value>(&body) {
                for h in tracker.feed(&v) {
                    if out.send(h).is_err() {
                        return;
                    }
                }
            }
        }
    })?;
    Ok(())
}

fn read_request(conn: &std::net::TcpStream) -> Option<Vec<u8>> {
    let mut r = BufReader::new(conn);
    let mut len = 0usize;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            len = v.trim().parse().ok()?;
        }
    }
    if len > 4 << 20 {
        return None;
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).ok()?;
    Some(body)
}

fn cfg(name: &str, data: &[&str]) -> String {
    let data: String = data.iter().map(|d| format!("        \"{d}\" \"1\"\n")).collect();
    format!(
        "\"{name}\"\n{{\n    \"uri\" \"http://127.0.0.1:{PORT}/\"\n    \"timeout\" \"1.0\"\n    \"buffer\" \"0.0\"\n    \"throttle\" \"0.1\"\n    \"heartbeat\" \"30.0\"\n    \"data\"\n    {{\n{data}    }}\n}}\n"
    )
}

/// Dossiers des bibliothèques Steam, lus dans `libraryfolders.vdf`.
pub fn steam_libraries(steam: &Path) -> Vec<PathBuf> {
    let mut libs = vec![steam.to_path_buf()];
    if let Ok(vdf) = std::fs::read_to_string(steam.join("steamapps").join("libraryfolders.vdf")) {
        for line in vdf.lines() {
            let parts: Vec<&str> = line.split('"').collect();
            if parts.len() >= 4 && parts[1] == "path" {
                let p = PathBuf::from(parts[3].replace("\\\\", "\\"));
                if !libs.contains(&p) {
                    libs.push(p);
                }
            }
        }
    }
    libs
}

/// Écrit le fichier d'intégration de CS2 et de Dota 2 là où ils sont installés.
/// Renvoie les jeux préparés ; le jeu le lit à son prochain lancement.
pub fn install(steam: &Path) -> Vec<&'static str> {
    let mut done = Vec::new();
    for lib in steam_libraries(steam) {
        let common = lib.join("steamapps").join("common");
        let cs = common.join("Counter-Strike Global Offensive").join("game").join("csgo").join("cfg");
        if cs.is_dir() && write_if_changed(&cs.join(CFG_NAME), &cfg("Ethone Clip", &["provider", "map", "round", "player_id", "player_state", "player_match_stats"])) {
            done.push("cs2");
        }
        let dota = common.join("dota 2 beta").join("game").join("dota").join("cfg");
        if dota.is_dir() {
            let dir = dota.join("gamestate_integration");
            let _ = std::fs::create_dir_all(&dir);
            if write_if_changed(&dir.join(CFG_NAME), &cfg("Ethone Clip", &["provider", "map", "player", "hero"])) {
                done.push("dota2");
            }
        }
    }
    done
}

fn write_if_changed(path: &Path, text: &str) -> bool {
    if std::fs::read_to_string(path).is_ok_and(|t| t == text) {
        return true;
    }
    std::fs::write(path, text).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cs(round: u64, kills: u64, hs: u64) -> Value {
        json!({"provider": {"appid": 730, "steamid": "1"}, "map": {"round": round}, "player": {"steamid": "1", "team": "CT", "state": {"round_kills": kills, "round_killhs": hs}}, "round": {"phase": "live"}})
    }

    #[test]
    fn cs2_kills_from_counters() {
        let mut t = Tracker::default();
        assert!(t.feed(&cs(3, 0, 0)).is_empty());
        let h = t.feed(&cs(3, 1, 1));
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].event, "headshot");
        let h = t.feed(&cs(3, 3, 1));
        assert_eq!(h.iter().filter(|h| h.kill).count(), 2);
        assert_eq!(h.last().unwrap().label, "Triple kill");
        let h = t.feed(&cs(3, 5, 1));
        assert_eq!(h.last().unwrap().event, "ace");
        // nouvelle manche : rien de nouveau
        assert!(t.feed(&cs(4, 0, 0)).is_empty());
        // en spectateur : ignoré
        let mut spec = cs(4, 2, 0);
        spec["player"]["steamid"] = json!("2");
        assert!(t.feed(&spec).is_empty());
    }

    #[test]
    fn dota_kills_and_win() {
        let mut t = Tracker::default();
        let d = |k: u64, dd: u64, win: &str| json!({"provider": {"appid": 570}, "player": {"kills": k, "deaths": dd, "team_name": "radiant"}, "map": {"win_team": win}});
        assert!(t.feed(&d(0, 0, "none")).is_empty());
        assert_eq!(t.feed(&d(2, 0, "none")).len(), 2);
        assert_eq!(t.feed(&d(2, 1, "none"))[0].event, "death");
        assert_eq!(t.feed(&d(2, 1, "radiant"))[0].event, "win");
        assert!(t.feed(&d(2, 1, "radiant")).is_empty());
    }

    #[test]
    fn cfg_and_libraries() {
        let c = cfg("Ethone Clip", &["provider"]);
        assert!(c.contains("http://127.0.0.1:47812/") && c.contains("\"provider\" \"1\""));
        let dir = std::env::temp_dir().join(format!("clip-steam-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("steamapps")).unwrap();
        std::fs::write(dir.join("steamapps/libraryfolders.vdf"), "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\SteamLibrary\"\n\t}\n}\n").unwrap();
        let libs = steam_libraries(&dir);
        assert_eq!(libs.len(), 2);
        assert_eq!(libs[1], PathBuf::from("D:\\SteamLibrary"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
