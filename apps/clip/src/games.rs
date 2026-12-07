//! Les jeux reconnus, d'où viennent leurs événements et ce qu'on peut clipper.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// API officielle Live Client Data de Riot (League of Legends), 127.0.0.1:2999.
    LiveClient,
    /// Game State Integration de Valve (CS2, Dota 2) : le jeu envoie son état à Clip.
    Gsi,
    /// Stats API de Rocket League, 127.0.0.1:49123.
    StatsApi,
    /// Analyse locale d'une petite zone de l'écran.
    Screen,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::LiveClient | Source::Gsi | Source::StatsApi => "API officielle",
            Source::Screen => "Écran",
        }
    }
}

pub struct Event {
    pub id: &'static str,
    pub label: &'static str,
    pub on: bool,
}

const fn ev(id: &'static str, label: &'static str, on: bool) -> Event {
    Event { id, label, on }
}

pub struct Game {
    pub id: &'static str,
    pub name: &'static str,
    pub exes: &'static [&'static str],
    pub source: Source,
    pub events: &'static [Event],
    /// Zone de départ pour la détection à l'écran (x, y, l, h en fractions), à calibrer.
    pub roi: [f32; 4],
    /// Couleur d'accent dans l'interface.
    pub color: [u8; 3],
}

pub const GAMES: &[Game] = &[
    Game {
        id: "valorant",
        name: "Valorant",
        exes: &["VALORANT-Win64-Shipping.exe"],
        source: Source::Screen,
        events: &[ev("kill", "Kills", true), ev("multikill", "Multikills (2 et plus)", true), ev("ace", "Ace (5 kills)", true)],
        roi: [0.43, 0.70, 0.14, 0.12],
        color: [255, 70, 85],
    },
    Game {
        id: "lol",
        name: "League of Legends",
        exes: &["League of Legends.exe"],
        source: Source::LiveClient,
        events: &[
            ev("kill", "Kills", true),
            ev("multikill", "Multikills", true),
            ev("ace", "Ace", true),
            ev("objective", "Dragon, baron, héraut", true),
            ev("turret", "Tourelles", false),
            ev("death", "Morts", false),
            ev("win", "Victoire", true),
        ],
        roi: [0.0, 0.0, 0.0, 0.0],
        color: [200, 170, 110],
    },
    Game {
        id: "fortnite",
        name: "Fortnite",
        exes: &["FortniteClient-Win64-Shipping.exe"],
        source: Source::Screen,
        events: &[ev("kill", "Éliminations", true), ev("multikill", "Éliminations en chaîne", true)],
        roi: [0.36, 0.58, 0.28, 0.08],
        color: [160, 110, 255],
    },
    Game {
        id: "cs2",
        name: "Counter-Strike 2",
        exes: &["cs2.exe"],
        source: Source::Gsi,
        events: &[ev("kill", "Kills", true), ev("headshot", "Headshots", true), ev("multikill", "Multikills", true), ev("ace", "Ace", true), ev("round", "Round gagné", false)],
        roi: [0.0, 0.0, 0.0, 0.0],
        color: [255, 160, 40],
    },
    Game {
        id: "dota2",
        name: "Dota 2",
        exes: &["dota2.exe"],
        source: Source::Gsi,
        events: &[ev("kill", "Kills", true), ev("multikill", "Multikills", true), ev("death", "Morts", false), ev("win", "Victoire", true)],
        roi: [0.0, 0.0, 0.0, 0.0],
        color: [230, 60, 40],
    },
    Game {
        id: "rocketleague",
        name: "Rocket League",
        exes: &["RocketLeague.exe"],
        source: Source::StatsApi,
        events: &[ev("goal", "Buts", true), ev("save", "Arrêts", true), ev("demo", "Démolitions", true), ev("assist", "Passes décisives", false)],
        roi: [0.0, 0.0, 0.0, 0.0],
        color: [40, 150, 255],
    },
    Game {
        id: "apex",
        name: "Apex Legends",
        exes: &["r5apex.exe", "r5apex_dx12.exe"],
        source: Source::Screen,
        events: &[ev("kill", "Éliminations", true), ev("multikill", "Éliminations en chaîne", true)],
        roi: [0.40, 0.16, 0.20, 0.08],
        color: [220, 50, 50],
    },
    Game {
        id: "overwatch",
        name: "Overwatch 2",
        exes: &["Overwatch.exe"],
        source: Source::Screen,
        events: &[ev("kill", "Éliminations", true), ev("multikill", "Éliminations en chaîne", true)],
        roi: [0.42, 0.62, 0.16, 0.08],
        color: [250, 156, 30],
    },
];

pub fn by_id(id: &str) -> Option<&'static Game> {
    GAMES.iter().find(|g| g.id == id)
}

#[cfg(test)]
pub fn by_exe(exe: &str) -> Option<&'static Game> {
    GAMES.iter().find(|g| g.exes.iter().any(|e| e.eq_ignore_ascii_case(exe)))
}

pub fn name(id: &str) -> &str {
    by_id(id).map_or(id, |g| g.name)
}

pub fn default_on(game: &str, event: &str) -> bool {
    by_id(game).and_then(|g| g.events.iter().find(|e| e.id == event)).is_some_and(|e| e.on)
}

/// Nom d'une série de kills rapprochés.
pub fn streak_label(n: usize, game: &str) -> &'static str {
    let battle_royale = matches!(game, "fortnite" | "apex");
    match (n, battle_royale) {
        (0 | 1, true) => "Élimination",
        (0 | 1, false) => "Kill",
        (2, _) => "Double kill",
        (3, _) => "Triple kill",
        (4, _) => "Quadra kill",
        (5, false) if game == "lol" => "Pentakill",
        (5, false) => "Ace",
        _ => "Massacre",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup() {
        assert_eq!(by_exe("cs2.EXE").map(|g| g.id), Some("cs2"));
        assert!(default_on("lol", "kill"));
        assert!(!default_on("lol", "death"));
        assert_eq!(streak_label(5, "lol"), "Pentakill");
        assert_eq!(streak_label(1, "fortnite"), "Élimination");
    }
}
