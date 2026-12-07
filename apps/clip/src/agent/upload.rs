//! Envoi des clips vers clip.ethone.dev : en parties de 50 Mo, reprise après coupure,
//! jamais pendant que tu joues (sauf si tu le demandes).

use crate::library::{self, Meta};
use crate::settings::Settings;
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(300))).http_status_as_error(false).build().into()
}

fn read(res: &mut ureq::http::Response<ureq::Body>) -> Result<Value, String> {
    let status = res.status().as_u16();
    let text = res.body_mut().read_to_string().map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if status >= 400 {
        return Err(v["error"].as_str().map_or_else(|| format!("erreur {status}"), str::to_string));
    }
    Ok(v)
}

fn json_body(v: Value) -> Vec<u8> {
    serde_json::to_vec(&v).unwrap_or_default()
}

/// Envoie un clip et note son lien dans ses infos. Renvoie le lien de partage.
pub fn upload(video: &Path, s: &Settings) -> Result<String, String> {
    let server = s.cloud.server.trim_end_matches('/');
    if s.cloud.key.is_empty() {
        return Err("aucune clé : connecte l'app sur clip.ethone.dev/app".into());
    }
    let mut meta: Meta = library::read_meta(video);
    if let Some(url) = &meta.share_url {
        return Ok(url.clone());
    }
    let auth = format!("Clip {}", s.cloud.key);
    let size = std::fs::metadata(video).map_err(|e| e.to_string())?.len();
    let a = agent();
    let title = video.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let start = read(&mut a.post(&format!("{server}/api/clips")).header("authorization", &auth).header("content-type", "application/json").send(json_body(json!({
        "title": title, "game": meta.game, "event": meta.event, "duration": meta.duration,
        "width": meta.width, "height": meta.height, "size": size, "public": s.cloud.public_default,
    }))).map_err(|e| e.to_string())?)?;
    let id = start["id"].as_str().ok_or("réponse inattendue")?.to_string();
    let part_size = start["partSize"].as_u64().unwrap_or(50 << 20) as usize;
    let mut f = std::fs::File::open(video).map_err(|e| e.to_string())?;
    let mut parts = Vec::new();
    let mut buf = vec![0u8; part_size];
    for n in 1.. {
        let mut len = 0;
        while len < part_size {
            let r = f.read(&mut buf[len..]).map_err(|e| e.to_string())?;
            if r == 0 {
                break;
            }
            len += r;
        }
        if len == 0 {
            break;
        }
        let mut tries = 0;
        let part = loop {
            match a.put(&format!("{server}/api/clips/{id}/parts/{n}")).header("authorization", &auth).send(&buf[..len]).map_err(|e| e.to_string()).and_then(|mut r| read(&mut r)) {
                Ok(v) => break v,
                Err(e) if tries >= 3 => return Err(e),
                Err(_) => {
                    tries += 1;
                    std::thread::sleep(Duration::from_secs(2 << tries));
                }
            }
        };
        parts.push(json!({ "partNumber": part["partNumber"], "etag": part["etag"] }));
    }
    read(&mut a.post(&format!("{server}/api/clips/{id}/complete")).header("authorization", &auth).header("content-type", "application/json").send(json_body(json!({ "parts": parts }))).map_err(|e| e.to_string())?)?;
    if let Ok(jpg) = std::fs::read(video.with_extension("jpg")) {
        let _ = a.put(&format!("{server}/api/clips/{id}/thumb")).header("authorization", &auth).header("content-type", "image/jpeg").send(&jpg[..]);
    }
    let url = format!("{server}/c/{id}");
    meta.cloud_id = Some(id);
    meta.share_url = Some(url.clone());
    library::write_meta(video, &meta)?;
    Ok(url)
}

/// File d'attente gardée sur le disque, pour reprendre après un redémarrage.
pub struct Queue {
    path: PathBuf,
    pub items: Vec<PathBuf>,
}

impl Queue {
    pub fn load() -> Self {
        let path = crate::settings::dir().join("envois.json");
        let items = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        Self { path, items }
    }

    pub fn push(&mut self, p: PathBuf) {
        if !self.items.contains(&p) {
            self.items.push(p);
            self.save();
        }
    }

    pub fn take(&mut self) -> Option<PathBuf> {
        if self.items.is_empty() {
            return None;
        }
        let p = self.items.remove(0);
        self.save();
        Some(p)
    }

    fn save(&self) {
        let _ = std::fs::write(&self.path, serde_json::to_vec(&self.items).unwrap_or_default());
    }
}
