//! L'interface parle à l'agent par une ligne de texte sur 127.0.0.1 (une requête, une réponse JSON).
//! Pas de dépendance : `std::net` suffit, et rien n'écoute en dehors de la machine.

use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

pub const PORT: u16 = 47_811;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    /// "veille", "prepare", "enregistre", "erreur"
    pub state: String,
    pub game: Option<String>,
    /// Jeu reconnu automatiquement (hors de la liste).
    pub auto_game: bool,
    pub buffered_secs: f32,
    pub buffer_mb: f32,
    pub encoder: String,
    pub error: Option<String>,
    /// Préparation de l'enregistreur (téléchargement de FFmpeg) : octets reçus, total.
    pub preparing: Option<(u64, u64)>,
    pub last_clip: Option<String>,
    pub clips_session: u32,
    pub uploads_pending: u32,
    pub mic_level: f32,
    pub game_level: f32,
    pub discord_level: f32,
    pub active_tracks: Vec<String>,
    pub version: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Status,
    Reload,
    RetryPrep,
    /// Garder les N dernières secondes.
    Clip(u32),
    Mark,
    Upload(String),
    Quit,
}

impl Command {
    pub fn parse(line: &str) -> Option<Self> {
        let (head, rest) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
        Some(match head {
            "STATUS" => Command::Status,
            "RELOAD" => Command::Reload,
            "RETRY_PREP" => Command::RetryPrep,
            "CLIP" => Command::Clip(rest.trim().parse().ok().filter(|s| (5..=600).contains(s))?),
            "MARK" => Command::Mark,
            "UPLOAD" if !rest.is_empty() => Command::Upload(rest.to_string()),
            "QUIT" => Command::Quit,
            _ => return None,
        })
    }

    fn line(&self) -> String {
        match self {
            Command::Status => "STATUS".into(),
            Command::Reload => "RELOAD".into(),
            Command::RetryPrep => "RETRY_PREP".into(),
            Command::Clip(s) => format!("CLIP {s}"),
            Command::Mark => "MARK".into(),
            Command::Upload(p) => format!("UPLOAD {p}"),
            Command::Quit => "QUIT".into(),
        }
    }
}

fn addr() -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, PORT))
}

/// Envoie une commande à l'agent. `None` s'il ne tourne pas.
pub fn send(cmd: &Command) -> Option<Status> {
    let mut s = TcpStream::connect_timeout(&addr(), Duration::from_millis(250)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    writeln!(s, "{}", cmd.line()).ok()?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).ok()?;
    serde_json::from_str(&line).ok()
}

/// Écoute les commandes ; `handle` répond avec l'état courant.
pub fn serve(handle: impl Fn(Command) -> Status + Send + 'static) -> std::io::Result<()> {
    let listener = TcpListener::bind(addr())?;
    std::thread::Builder::new().name("ipc".into()).spawn(move || {
        for conn in listener.incoming().flatten() {
            let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
            let mut reader = BufReader::new(&conn);
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let Some(cmd) = Command::parse(&line) else { continue };
            let status = handle(cmd);
            let mut out = &conn;
            let _ = writeln!(out, "{}", serde_json::to_string(&status).unwrap_or_default());
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_commands() {
        assert_eq!(Command::parse("CLIP 30\n"), Some(Command::Clip(30)));
        assert_eq!(Command::parse("CLIP 2"), None);
        assert_eq!(Command::parse("UPLOAD C:\\a b.mp4"), Some(Command::Upload("C:\\a b.mp4".into())));
        assert_eq!(Command::parse("NOPE"), None);
        for c in [Command::Status, Command::Reload, Command::RetryPrep, Command::Clip(45), Command::Mark, Command::Quit] {
            assert_eq!(Command::parse(&c.line()), Some(c));
        }
    }
}
