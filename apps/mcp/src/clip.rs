//! Pilote Ethone Clip : parle à son agent (127.0.0.1:47811), lit ses réglages et ses clips.

use crate::vector_model::base64;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const PORT: u16 = 47_811;

type Out = Result<Vec<Value>, String>;

fn text(s: impl Into<String>) -> Value {
    json!({ "type": "text", "text": s.into() })
}

fn send(line: &str) -> Option<Value> {
    let mut s = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, PORT)), Duration::from_millis(300)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    writeln!(s, "{line}").ok()?;
    let mut out = String::new();
    BufReader::new(s).read_line(&mut out).ok()?;
    serde_json::from_str(&out).ok()
}

/// L'exe installé par le launcher, sinon celui à côté de ce serveur (build de dev).
fn clip_exe() -> Option<PathBuf> {
    let installed = studio_core::exe_path("clip");
    if installed.is_file() {
        return Some(installed);
    }
    let beside = std::env::current_exe().ok()?.parent()?.join("clip.exe");
    beside.is_file().then_some(beside)
}

/// Envoie une commande à l'agent, en le démarrant s'il ne tourne pas.
fn agent(line: &str) -> Result<Value, String> {
    if let Some(v) = send(line) {
        return Ok(v);
    }
    let exe = clip_exe().ok_or("Clip n'est pas installé : installe-le depuis le launcher Ethone Studio.")?;
    std::process::Command::new(&exe).arg("--agent").spawn().map_err(|e| e.to_string())?;
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(300));
        if let Some(v) = send(line) {
            return Ok(v);
        }
    }
    Err("l'agent Clip ne répond pas".into())
}

fn settings_path() -> PathBuf {
    studio_core::data_dir().join("clip").join("settings.json")
}

fn read_settings() -> Value {
    std::fs::read_to_string(settings_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| json!({}))
}

fn write_settings(v: &Value) -> Result<(), String> {
    let p = settings_path();
    std::fs::create_dir_all(p.parent().unwrap_or(&p)).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(v).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
    send("RELOAD");
    Ok(())
}

fn output_dir(s: &Value) -> PathBuf {
    s["output_dir"].as_str().map(PathBuf::from).unwrap_or_else(|| {
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        home.join("Videos").join("Ethone Clip")
    })
}

fn clips(dir: &Path, depth: u8, out: &mut Vec<(SystemTime, PathBuf, u64)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(m) = e.metadata() else { continue };
        if m.is_dir() && depth > 0 {
            clips(&p, depth - 1, out);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("mp4")) && !p.to_string_lossy().ends_with(".edit.mp4") {
            out.push((m.modified().unwrap_or(SystemTime::UNIX_EPOCH), p, m.len()));
        }
    }
}

fn summary(st: &Value) -> String {
    format!(
        "état : {} · jeu : {} · tampon : {:.0} s ({:.0} Mo) · encodeur : {} · clips cette session : {}{}{}",
        st["state"].as_str().unwrap_or("?"),
        st["game"].as_str().unwrap_or("aucun"),
        st["buffered_secs"].as_f64().unwrap_or(0.0),
        st["buffer_mb"].as_f64().unwrap_or(0.0),
        st["encoder"].as_str().unwrap_or("?"),
        st["clips_session"].as_u64().unwrap_or(0),
        st["last_clip"].as_str().map(|c| format!(" · dernier clip : {c}")).unwrap_or_default(),
        st["error"].as_str().map(|e| format!(" · erreur : {e}")).unwrap_or_default(),
    )
}

fn ffmpeg() -> Option<PathBuf> {
    let dl = studio_core::data_dir().join("clip").join("ffmpeg").join("ffmpeg.exe");
    if dl.is_file() {
        return Some(dl);
    }
    std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join("ffmpeg.exe")).find(|p| p.is_file()))
}

fn edit_apps(exe: &str, add: bool) -> Out {
    let exe = exe.trim();
    if !exe.to_ascii_lowercase().ends_with(".exe") || exe.contains(['\\', '/']) {
        return Err("donne le nom de l'exécutable, par exemple Claude.exe".into());
    }
    let mut s = read_settings();
    let mut list: Vec<String> = s["extra_games"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
    let had = list.iter().any(|x| x.eq_ignore_ascii_case(exe));
    if add && !had {
        list.push(exe.to_string());
    } else if !add {
        list.retain(|x| !x.eq_ignore_ascii_case(exe));
    }
    s["extra_games"] = json!(list);
    write_settings(&s)?;
    Ok(vec![text(format!("{exe} {} · apps suivies : {}", if add { "ajouté" } else { "retiré" }, list.join(", ")))])
}

pub fn call(a: &Value) -> Out {
    match a["action"].as_str().unwrap_or("status") {
        "status" => {
            let st = agent("STATUS")?;
            Ok(vec![text(summary(&st)), text(st.to_string())])
        }
        "save" => {
            let secs = a["seconds"].as_u64().unwrap_or(30).clamp(5, 600);
            let before = agent("STATUS")?;
            if before["state"].as_str() != Some("enregistre") {
                return Err(format!("Clip n'enregistre pas ({}). Lance le jeu ou l'app suivie, ou mets « Toujours » dans Capture.", summary(&before)));
            }
            let last = before["last_clip"].clone();
            agent(&format!("CLIP {secs}"))?;
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(60) {
                std::thread::sleep(Duration::from_millis(500));
                let st = agent("STATUS")?;
                if st["last_clip"] != last && st["last_clip"].is_string() {
                    return Ok(vec![text(format!("clip de {secs} s enregistré : {}", st["last_clip"].as_str().unwrap_or_default()))]);
                }
            }
            Err("le clip n'est pas arrivé en 60 s".into())
        }
        "mark" => {
            agent("MARK")?;
            Ok(vec![text("moment marqué")])
        }
        "list" => {
            let s = read_settings();
            let dir = output_dir(&s);
            let mut v = Vec::new();
            clips(&dir, 2, &mut v);
            v.sort_by(|a, b| b.0.cmp(&a.0));
            let n = a["limit"].as_u64().unwrap_or(10) as usize;
            let lines: Vec<String> = v.iter().take(n).map(|(_, p, len)| format!("{} ({:.1} Mo)", p.display(), *len as f64 / 1_048_576.0)).collect();
            Ok(vec![text(if lines.is_empty() { format!("aucun clip dans {}", dir.display()) } else { lines.join("\n") })])
        }
        "frame" => {
            let path = a["path"].as_str().filter(|p| !p.is_empty()).ok_or("paramètre « path » manquant")?;
            let at = a["at"].as_f64().unwrap_or(1.0).max(0.0);
            let ff = ffmpeg().ok_or("FFmpeg introuvable : lance Clip une fois pour qu'il le télécharge")?;
            let o = std::process::Command::new(ff)
                .args(["-hide_banner", "-loglevel", "error", "-ss", &format!("{at:.2}"), "-i", path, "-frames:v", "1", "-vf", "scale=640:-2", "-f", "image2pipe", "-vcodec", "png", "-"])
                .output()
                .map_err(|e| e.to_string())?;
            if o.stdout.is_empty() {
                return Err(format!("image impossible : {}", String::from_utf8_lossy(&o.stderr).trim()));
            }
            Ok(vec![text(format!("{path} à {at:.1} s")), json!({ "type": "image", "data": base64(&o.stdout), "mimeType": "image/png" })])
        }
        "add_app" => edit_apps(a["exe"].as_str().unwrap_or_default(), true),
        "remove_app" => edit_apps(a["exe"].as_str().unwrap_or_default(), false),
        other => Err(format!("action inconnue : {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_bad_input_without_touching_settings() {
        assert!(edit_apps("C:\\x\\Claude.exe", true).is_err());
        assert!(edit_apps("Claude", true).is_err());
        assert!(call(&json!({ "action": "nope" })).is_err());
        assert!(call(&json!({ "action": "frame" })).is_err());
        assert!(summary(&json!({ "state": "veille" })).starts_with("état : veille"));
    }
}
