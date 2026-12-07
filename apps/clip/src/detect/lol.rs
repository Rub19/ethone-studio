//! League of Legends : API Live Client Data, servie par le jeu sur https://127.0.0.1:2999
//! (certificat Riot auto-signé, uniquement en local).

use super::{Out, hit};
use crate::clipper::Hit;
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const BASE: &str = "https://127.0.0.1:2999/liveclientdata";

fn agent() -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder().disable_verification(true).build();
    ureq::Agent::config_builder().tls_config(tls).timeout_global(Some(Duration::from_secs(2))).http_status_as_error(false).build().into()
}

fn get(agent: &ureq::Agent, path: &str) -> Option<Value> {
    let mut res = agent.get(&format!("{BASE}/{path}")).call().ok()?;
    if res.status() != 200 {
        return None;
    }
    serde_json::from_str(&res.body_mut().read_to_string().ok()?).ok()
}

pub fn spawn(out: Out, stop: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("lol".into())
        .spawn(move || {
            let agent = agent();
            let mut me: Option<String> = None;
            let mut next_id = 0u64;
            let mut fresh = true;
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(700));
                if me.is_none() {
                    me = get(&agent, "activeplayername").and_then(|v| v.as_str().map(str::to_string));
                    continue;
                }
                let Some(data) = get(&agent, "eventdata") else {
                    // Partie terminée ou chargement : on repart de zéro à la suivante.
                    me = None;
                    next_id = 0;
                    fresh = true;
                    continue;
                };
                let events = data["Events"].as_array().cloned().unwrap_or_default();
                for e in &events {
                    let id = e["EventID"].as_u64().unwrap_or(0);
                    if id < next_id {
                        continue;
                    }
                    next_id = id + 1;
                    // Au premier passage (Clip lancé en cours de partie), on ne rejoue pas l'historique.
                    if fresh {
                        continue;
                    }
                    if let Some(h) = interpret(e, me.as_deref().unwrap_or_default())
                        && out.send(h).is_err() {
                            return;
                        }
                }
                fresh = false;
            }
        })
        .ok();
}

/// Le joueur local, qu'il soit écrit « Nom#TAG » ou « Nom ».
fn is_me(name: &str, me: &str) -> bool {
    !name.is_empty() && (name == me || me.split('#').next() == Some(name) || name.split('#').next() == me.split('#').next())
}

pub fn interpret(e: &Value, me: &str) -> Option<Hit> {
    let s = |k: &str| e[k].as_str().unwrap_or_default();
    let mine = is_me(s("KillerName"), me);
    Some(match s("EventName") {
        "ChampionKill" if mine => hit("lol", "kill", "Kill", 1, true),
        "ChampionKill" if is_me(s("VictimName"), me) => hit("lol", "death", "Mort", 0, false),
        "Multikill" if mine => {
            let n = e["KillStreak"].as_u64().unwrap_or(2) as usize;
            hit("lol", "multikill", crate::games::streak_label(n, "lol"), n as u8 + 1, false)
        }
        "Ace" if is_me(s("Acer"), me) => hit("lol", "ace", "Ace", 7, false),
        "DragonKill" if mine => hit("lol", "objective", if s("Stolen") == "True" { "Dragon volé" } else { "Dragon" }, 3, false),
        "BaronKill" if mine => hit("lol", "objective", "Baron", 4, false),
        "HeraldKill" if mine => hit("lol", "objective", "Héraut", 3, false),
        "TurretKilled" if mine => hit("lol", "turret", "Tourelle", 1, false),
        "GameEnd" if s("Result") == "Win" => hit("lol", "win", "Victoire", 8, false),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn events() {
        let me = "Faker#KR1";
        let k = interpret(&json!({"EventName": "ChampionKill", "KillerName": "Faker", "VictimName": "X"}), me).unwrap();
        assert!(k.kill && k.event == "kill");
        assert!(interpret(&json!({"EventName": "ChampionKill", "KillerName": "Other", "VictimName": "Y"}), me).is_none());
        assert_eq!(interpret(&json!({"EventName": "Multikill", "KillerName": "Faker#KR1", "KillStreak": 5}), me).unwrap().label, "Pentakill");
        assert_eq!(interpret(&json!({"EventName": "DragonKill", "KillerName": "Faker", "Stolen": "True"}), me).unwrap().label, "Dragon volé");
        assert_eq!(interpret(&json!({"EventName": "GameEnd", "Result": "Win"}), me).unwrap().event, "win");
        assert_eq!(interpret(&json!({"EventName": "ChampionKill", "KillerName": "Y", "VictimName": "Faker"}), me).unwrap().event, "death");
    }
}
