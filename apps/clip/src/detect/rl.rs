//! Rocket League : Stats API officielle, un flux JSON sur 127.0.0.1:49123.
//! Elle s'active dans TAGame/Config/DefaultStatsAPI.ini (PacketSendRate supérieur à 0).

use super::{Out, hit};
use crate::clipper::Hit;
use serde_json::Value;
use std::io::Read;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const PORT: u16 = 49_123;

#[derive(Default)]
pub struct Tracker {
    /// Joueur suivi par la caméra (toi, quand tu joues), d'après UpdateState.
    target: Option<String>,
    /// Pseudo choisi dans les réglages ; prioritaire.
    pub player: String,
}

impl Tracker {
    pub fn feed(&mut self, msg: &Value) -> Option<Hit> {
        // Selon les versions, Data est un objet ou une chaîne JSON.
        let owned;
        let data = match &msg["Data"] {
            Value::String(s) => {
                owned = serde_json::from_str::<Value>(s).ok()?;
                &owned
            }
            v => v,
        };
        match msg["Event"].as_str()? {
            "UpdateState" => {
                let g = &data["Game"];
                if g["bHasTarget"].as_bool() == Some(true) {
                    self.target = g["Target"]["Name"].as_str().map(str::to_string);
                }
                None
            }
            "StatfeedEvent" => {
                let who = data["MainTarget"]["Name"].as_str()?;
                let me = if self.player.is_empty() { self.target.as_deref()? } else { self.player.as_str() };
                if !who.eq_ignore_ascii_case(me) {
                    return None;
                }
                Some(match data["EventName"].as_str()? {
                    "Goal" => hit("rocketleague", "goal", "But", 5, false),
                    "Save" | "EpicSave" => hit("rocketleague", "save", if data["EventName"] == "EpicSave" { "Arrêt de folie" } else { "Arrêt" }, 3, false),
                    "Demolish" | "Demolition" => hit("rocketleague", "demo", "Démolition", 2, false),
                    "Assist" => hit("rocketleague", "assist", "Passe décisive", 2, false),
                    _ => return None,
                })
            }
            _ => None,
        }
    }
}

pub fn spawn(out: Out, stop: Arc<AtomicBool>, player: String) {
    std::thread::Builder::new()
        .name("rl".into())
        .spawn(move || {
            let mut tracker = Tracker { player, ..Default::default() };
            while !stop.load(Ordering::Relaxed) {
                let Ok(mut conn) = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, PORT)), Duration::from_secs(1)) else {
                    std::thread::sleep(Duration::from_secs(3));
                    continue;
                };
                let _ = conn.set_read_timeout(Some(Duration::from_millis(500)));
                let mut buf = Vec::new();
                let mut chunk = [0u8; 16 * 1024];
                while !stop.load(Ordering::Relaxed) {
                    match conn.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                        Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
                        Err(_) => break,
                    }
                    // Les messages se suivent sans séparateur : on lit tous ceux qui sont complets.
                    let mut stream = serde_json::Deserializer::from_slice(&buf).into_iter::<Value>();
                    let mut used = 0;
                    while let Some(Ok(v)) = stream.next() {
                        used = stream.byte_offset();
                        if let Some(h) = tracker.feed(&v)
                            && out.send(h).is_err()
                        {
                            return;
                        }
                    }
                    buf.drain(..used);
                    if buf.len() > 1 << 20 {
                        buf.clear();
                    }
                }
            }
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn goals_of_the_local_player() {
        let mut t = Tracker::default();
        let goal = json!({"Event": "StatfeedEvent", "Data": {"EventName": "Goal", "MainTarget": {"Name": "Moi"}}});
        assert!(t.feed(&goal).is_none(), "joueur local encore inconnu");
        t.feed(&json!({"Event": "UpdateState", "Data": "{\"Game\":{\"bHasTarget\":true,\"Target\":{\"Name\":\"Moi\"}}}"}));
        assert_eq!(t.feed(&goal).unwrap().event, "goal");
        let other = json!({"Event": "StatfeedEvent", "Data": {"EventName": "Goal", "MainTarget": {"Name": "Autre"}}});
        assert!(t.feed(&other).is_none());
    }
}
