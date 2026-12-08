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

/// Un moment repéré au texte affiché à l'écran (lecture OCR de Windows, en local).
pub struct Words {
    pub event: &'static str,
    pub label: &'static str,
    /// Expressions cherchées, en majuscules sans accents, en français et en anglais.
    pub words: &'static [&'static str],
    /// Zone lue : x, y, largeur, hauteur en fractions de l'écran.
    pub roi: [f32; 4],
    pub weight: u8,
}

const fn words(event: &'static str, label: &'static str, words: &'static [&'static str], roi: [f32; 4], weight: u8) -> Words {
    Words { event, label, words, roi, weight }
}

const WIN: &[&str] = &["VICTOIRE", "VICTORY"];
const CENTER: [f32; 4] = [0.20, 0.12, 0.60, 0.40];
const EXTRACT: &[&str] = &["EXTRACTION REUSSIE", "EXTRACTED", "SURVIVED", "SURVECU", "SURVECUE"];
const MISSION: &[&str] = &["MISSION ACCOMPLIE", "MISSION REUSSIE", "MISSION COMPLETE", "MISSION ACCOMPLISHED"];
const KO: &[&str] = &["K O", "KO", "PERFECT", "PARFAIT"];
const SHOOTER: &[Event] = &[ev("kill", "Éliminations", true), ev("multikill", "Éliminations en chaîne", true), ev("win", "Victoire", true)];
const EXTRACTION: &[Event] = &[ev("kill", "Éliminations", true), ev("multikill", "Éliminations en chaîne", true), ev("extract", "Extraction réussie", true)];
const FIGHTING: &[Event] = &[ev("ko", "K.-O. et Perfect", true), ev("win", "Victoire", true)];
const WIN_ONLY: &[Words] = &[words("win", "Victoire", WIN, CENTER, 6)];

/// Jeu lu à l'écran, zone de kills générique (à calibrer dans Jeux).
const fn screen(id: &'static str, name: &'static str, exes: &'static [&'static str], events: &'static [Event], words: &'static [Words], color: [u8; 3], steam_appid: Option<u32>) -> Game {
    Game { id, name, exes, source: Source::Screen, events, words, roi: GENERIC_ROI, color, steam_appid }
}

pub struct Game {
    pub id: &'static str,
    pub name: &'static str,
    pub exes: &'static [&'static str],
    pub source: Source,
    pub events: &'static [Event],
    /// Moments lus à l'écran.
    pub words: &'static [Words],
    /// Zone de départ pour la détection à l'écran (x, y, l, h en fractions), à calibrer.
    pub roi: [f32; 4],
    /// Couleur d'accent dans l'interface.
    pub color: [u8; 3],
    /// ID Steam éventuel pour récupérer l'icône/vignette si le jeu n'est pas trouvé localement.
    pub steam_appid: Option<u32>,
}

pub const GAMES: &[Game] = &[
    Game {
        id: "valorant",
        name: "Valorant",
        exes: &["VALORANT-Win64-Shipping.exe"],
        source: Source::Screen,
        events: &[ev("kill", "Kills", true), ev("multikill", "Multikills (2 et plus)", true), ev("ace", "Ace", true), ev("clutch", "Clutch", true), ev("win", "Victoire du match", true)],
        words: &[
            words("ace", "Ace", &["ACE"], [0.30, 0.06, 0.40, 0.32], 9),
            words("clutch", "Clutch", &["CLUTCH"], [0.30, 0.06, 0.40, 0.32], 8),
            words("win", "Victoire", WIN, CENTER, 6),
        ],
        roi: [0.43, 0.70, 0.14, 0.12],
        color: [255, 70, 85],
        steam_appid: None,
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
        words: &[],
        roi: [0.0, 0.0, 0.0, 0.0],
        color: [200, 170, 110],
        steam_appid: None,
    },
    Game {
        id: "fortnite",
        name: "Fortnite",
        exes: &["FortniteClient-Win64-Shipping.exe"],
        source: Source::Screen,
        events: &[ev("kill", "Éliminations", true), ev("multikill", "Éliminations en chaîne", true), ev("win", "Victoire Royale", true)],
        words: &[words("win", "Victoire Royale", &["VICTOIRE ROYALE", "VICTORY ROYALE"], [0.15, 0.04, 0.70, 0.42], 10)],
        roi: [0.36, 0.58, 0.28, 0.08],
        color: [160, 110, 255],
        steam_appid: None,
    },
    Game {
        id: "cs2",
        name: "Counter-Strike 2",
        exes: &["cs2.exe"],
        source: Source::Gsi,
        events: &[ev("kill", "Kills", true), ev("headshot", "Headshots", true), ev("multikill", "Multikills", true), ev("ace", "Ace", true), ev("round", "Round gagné", false)],
        words: &[],
        roi: [0.0, 0.0, 0.0, 0.0],
        color: [255, 160, 40],
        steam_appid: Some(730),
    },
    Game {
        id: "dota2",
        name: "Dota 2",
        exes: &["dota2.exe"],
        source: Source::Gsi,
        events: &[ev("kill", "Kills", true), ev("multikill", "Multikills", true), ev("death", "Morts", false), ev("win", "Victoire", true)],
        words: &[],
        roi: [0.0, 0.0, 0.0, 0.0],
        color: [230, 60, 40],
        steam_appid: Some(570),
    },
    Game {
        id: "rocketleague",
        name: "Rocket League",
        exes: &["RocketLeague.exe"],
        source: Source::StatsApi,
        events: &[ev("goal", "Buts", true), ev("save", "Arrêts", true), ev("demo", "Démolitions", true), ev("assist", "Passes décisives", false)],
        words: &[],
        roi: [0.0, 0.0, 0.0, 0.0],
        color: [40, 150, 255],
        steam_appid: Some(252950),
    },
    Game {
        id: "apex",
        name: "Apex Legends",
        exes: &["r5apex.exe", "r5apex_dx12.exe"],
        source: Source::Screen,
        events: &[ev("kill", "Éliminations", true), ev("multikill", "Éliminations en chaîne", true), ev("win", "Champions de l'Apex", true)],
        words: &[words("win", "Champions de l'Apex", &["CHAMPION"], CENTER, 10)],
        roi: [0.40, 0.16, 0.20, 0.08],
        color: [220, 50, 50],
        steam_appid: Some(1172470),
    },
    Game {
        id: "overwatch",
        name: "Overwatch 2",
        exes: &["Overwatch.exe"],
        source: Source::Screen,
        events: &[ev("kill", "Éliminations", true), ev("multikill", "Éliminations en chaîne", true), ev("potg", "Action de la partie", true), ev("win", "Victoire", true)],
        words: &[
            words("potg", "Action de la partie", &["ACTION DE LA PARTIE", "PLAY OF THE GAME"], [0.0, 0.0, 0.5, 0.3], 9),
            words("win", "Victoire", WIN, CENTER, 6),
        ],
        roi: [0.42, 0.62, 0.16, 0.08],
        color: [250, 156, 30],
        steam_appid: Some(2357570),
    },
    Game {
        id: "r6",
        name: "Rainbow Six Siege",
        exes: &["RainbowSix.exe", "RainbowSix_Vulkan.exe", "RainbowSix_DX11.exe"],
        source: Source::Screen,
        events: &[ev("kill", "Kills", true), ev("multikill", "Multikills", true), ev("win", "Victoire", true)],
        words: &[words("win", "Victoire", WIN, CENTER, 6)],
        roi: [0.42, 0.72, 0.16, 0.10],
        color: [75, 165, 255],
        steam_appid: Some(359550),
    },
    Game {
        id: "marvelrivals",
        name: "Marvel Rivals",
        exes: &["Marvel-Win64-Shipping.exe"],
        source: Source::Screen,
        events: &[ev("kill", "Éliminations", true), ev("multikill", "Éliminations en chaîne", true), ev("win", "Victoire", true)],
        words: &[words("win", "Victoire", WIN, CENTER, 6)],
        roi: [0.40, 0.66, 0.20, 0.10],
        color: [255, 200, 50],
        steam_appid: Some(2767030),
    },
    Game {
        id: "cod",
        name: "Call of Duty",
        exes: &["cod.exe", "ModernWarfare.exe", "BlackOpsColdWar.exe"],
        source: Source::Screen,
        events: &[ev("kill", "Éliminations", true), ev("multikill", "Éliminations en chaîne", true), ev("win", "Victoire", true)],
        words: &[words("win", "Victoire", WIN, CENTER, 6)],
        roi: [0.40, 0.68, 0.20, 0.10],
        color: [120, 210, 90],
        steam_appid: Some(1938090),
    },
    Game {
        id: "pubg",
        name: "PUBG",
        exes: &["TslGame.exe"],
        source: Source::Screen,
        events: &[ev("kill", "Éliminations", true), ev("multikill", "Éliminations en chaîne", true), ev("win", "Top 1 (Winner winner)", true)],
        words: &[words("win", "Top 1", &["WINNER WINNER", "CHICKEN DINNER", "GAGNANT GAGNANT"], CENTER, 10)],
        roi: [0.40, 0.68, 0.20, 0.10],
        color: [235, 175, 45],
        steam_appid: Some(578080),
    },
    Game {
        id: "minecraft",
        name: "Minecraft",
        exes: &["javaw.exe", "Minecraft.Windows.exe"],
        source: Source::Screen,
        events: &[ev("kill", "Actions", false), ev("advancement", "Progrès et défis", true), ev("death", "Morts", false)],
        words: &[
            words("advancement", "Progrès", &["PROGRES REALISE", "ADVANCEMENT MADE", "DEFI RELEVE", "CHALLENGE COMPLETE", "OBJECTIF ATTEINT", "GOAL REACHED"], [0.55, 0.0, 0.45, 0.22], 5),
            words("death", "Mort", &["VOUS ETES MORT", "YOU DIED"], CENTER, 2),
        ],
        roi: [0.35, 0.72, 0.30, 0.10],
        color: [98, 178, 72],
        steam_appid: None,
    },
    Game {
        id: "gtav",
        name: "GTA V / FiveM",
        exes: &["GTA5.exe", "FiveM_GTAProcess.exe", "FiveM_b2802_GTAProcess.exe", "FiveM_b3095_GTAProcess.exe"],
        source: Source::Screen,
        events: &[ev("kill", "Actions", false), ev("mission", "Missions réussies", true)],
        words: &[words("mission", "Mission réussie", &["MISSION ACCOMPLIE", "MISSION REUSSIE", "MISSION PASSED"], [0.10, 0.20, 0.80, 0.40], 6)],
        roi: [0.38, 0.72, 0.24, 0.10],
        color: [70, 185, 115],
        steam_appid: Some(271590),
    },
    // Hors API : lus à l'écran (bandeaux en OCR local, kills appris), du plus joué au moins joué.
    screen("deadlock", "Deadlock", &["project8.exe"], SHOOTER, WIN_ONLY, [200, 170, 120], Some(1422450)),
    screen("thefinals", "The Finals", &["Discovery.exe"], SHOOTER, WIN_ONLY, [230, 40, 60], Some(2073850)),
    screen("battlefield", "Battlefield 6 / 2042", &["bf6.exe", "bf6event.exe", "BF2042.exe"], SHOOTER, WIN_ONLY, [255, 120, 30], Some(2807960)),
    screen(
        "eafc",
        "EA Sports FC",
        &["FC24.exe", "FC25.exe", "FC26.exe", "FC27.exe"],
        &[ev("goal", "Buts", true), ev("win", "Victoire", true)],
        &[words("goal", "But", &["BUT", "GOAL", "GOOOAL"], [0.20, 0.20, 0.60, 0.35], 8), words("win", "Victoire", &["VICTOIRE", "VICTORY", "GAGNE"], CENTER, 5)],
        [30, 220, 130],
        None,
    ),
    screen(
        "eldenring",
        "Elden Ring / Nightreign",
        &["eldenring.exe", "nightreign.exe"],
        &[ev("boss", "Boss vaincus", true), ev("death", "Morts", false)],
        &[
            words("boss", "Boss vaincu", &["ABATTU", "ABATTUE", "FELLED", "VICTOIRE", "VICTORY"], [0.10, 0.35, 0.80, 0.30], 9),
            words("death", "Mort", &["VOUS ETES MORT", "VOUS AVEZ PERI", "YOU DIED"], [0.10, 0.35, 0.80, 0.30], 2),
        ],
        [215, 185, 110],
        Some(1245620),
    ),
    screen("sf6", "Street Fighter 6", &["StreetFighter6.exe"], FIGHTING, &[words("ko", "K.-O.", KO, CENTER, 7), words("win", "Victoire", &["YOU WIN", "VICTOIRE", "WINNER"], CENTER, 6)], [250, 170, 40], Some(1364780)),
    screen("tekken8", "Tekken 8", &["Polaris-Win64-Shipping.exe"], FIGHTING, &[words("ko", "K.-O.", KO, CENTER, 7), words("win", "Victoire", &["YOU WIN", "VICTOIRE", "WINNER"], CENTER, 6)], [230, 60, 50], Some(1778820)),
    screen(
        "mk1",
        "Mortal Kombat 1",
        &["MK12.exe"],
        &[ev("ko", "Fatality et Flawless", true), ev("win", "Victoire", true)],
        &[words("ko", "Fatality", &["FATALITY", "BRUTALITY", "FLAWLESS VICTORY", "ANIMALITY"], CENTER, 9), words("win", "Victoire", &["WINS", "GAGNE"], CENTER, 5)],
        [235, 170, 40],
        Some(1971870),
    ),
    screen(
        "fallguys",
        "Fall Guys",
        &["FallGuys_client_game.exe"],
        &[ev("qualify", "Qualifié", false), ev("win", "Couronne", true)],
        &[words("qualify", "Qualifié", &["QUALIFIE", "QUALIFIEE", "QUALIFIED"], CENTER, 3), words("win", "Couronne", &["VAINQUEUR", "WINNER", "VICTOIRE"], CENTER, 9)],
        [255, 110, 200],
        Some(1097150),
    ),
    screen("halo", "Halo Infinite", &["HaloInfinite.exe"], SHOOTER, WIN_ONLY, [120, 200, 90], Some(1240440)),
    screen("destiny2", "Destiny 2", &["destiny2.exe"], SHOOTER, WIN_ONLY, [210, 210, 220], Some(1085660)),
    screen("tarkov", "Escape from Tarkov", &["EscapeFromTarkov.exe"], EXTRACTION, &[words("extract", "Extraction", EXTRACT, CENTER, 7)], [160, 150, 110], None),
    screen("arcraiders", "ARC Raiders", &["PioneerGame.exe"], EXTRACTION, &[words("extract", "Extraction", EXTRACT, CENTER, 7)], [240, 90, 40], Some(1808500)),
    screen("deltaforce", "Delta Force", &["DeltaForceClient-Win64-Shipping.exe"], EXTRACTION, &[words("extract", "Extraction", EXTRACT, CENTER, 7)], [90, 190, 120], Some(2507950)),
    screen("hunt", "Hunt: Showdown 1896", &["HuntGame.exe"], EXTRACTION, &[words("extract", "Extraction", EXTRACT, CENTER, 7)], [190, 50, 40], Some(594650)),
    screen("rust", "Rust", &["RustClient.exe"], &[ev("kill", "Éliminations", true), ev("multikill", "Éliminations en chaîne", true)], &[], [205, 65, 45], Some(252490)),
    screen("helldivers2", "Helldivers 2", &["helldivers2.exe"], &[ev("kill", "Éliminations", false), ev("mission", "Missions réussies", true)], &[words("mission", "Mission réussie", MISSION, CENTER, 7)], [255, 220, 40], Some(553850)),
    screen(
        "dbd",
        "Dead by Daylight",
        &["DeadByDaylight-Win64-Shipping.exe"],
        &[ev("escape", "Évasion", true), ev("win", "Victoire du tueur", true)],
        &[words("escape", "Évasion", &["S EST ECHAPPE", "ESCAPED", "ECHAPPE"], CENTER, 6), words("win", "Victoire", &["MASSACRE", "MERCILESS KILLER", "TUEUR IMPITOYABLE"], CENTER, 8)],
        [200, 30, 30],
        Some(381210),
    ),
    screen("tf2", "Team Fortress 2", &["tf_win64.exe", "tf.exe"], SHOOTER, WIN_ONLY, [190, 80, 50], Some(440)),
    screen("amongus", "Among Us", &["Among Us.exe"], &[ev("win", "Victoire", true)], WIN_ONLY, [200, 40, 40], Some(945360)),
    screen("hearthstone", "Hearthstone", &["Hearthstone.exe"], &[ev("win", "Victoire", true)], WIN_ONLY, [240, 180, 60], None),
    screen("warframe", "Warframe", &["Warframe.x64.exe"], &[ev("kill", "Éliminations", false), ev("mission", "Missions réussies", true)], &[words("mission", "Mission réussie", MISSION, CENTER, 6)], [180, 200, 220], Some(230410)),
    screen("brawlhalla", "Brawlhalla", &["Brawlhalla.exe"], &[ev("kill", "K.-O.", true), ev("win", "Victoire", true)], WIN_ONLY, [70, 160, 255], Some(291550)),
    screen("paladins", "Paladins", &["Paladins.exe"], SHOOTER, WIN_ONLY, [240, 190, 70], Some(444090)),
    screen("naraka", "Naraka: Bladepoint", &["NarakaBladepoint.exe"], SHOOTER, &[words("win", "Champion", &["CHAMPION", "VICTOIRE", "VICTORY"], CENTER, 10)], [220, 60, 60], Some(1203220)),
    screen("dayz", "DayZ", &["DayZ_x64.exe"], &[ev("kill", "Éliminations", true)], &[], [150, 160, 120], Some(221100)),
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

/// Un jeu hors liste n'a qu'un événement, repéré à l'écran : il est actif par défaut.
pub fn default_on(game: &str, event: &str) -> bool {
    match by_id(game) {
        Some(g) => g.events.iter().find(|e| e.id == event).is_some_and(|e| e.on),
        None => event == "kill",
    }
}

/// Identifiant des réglages d'un jeu hors liste : son exécutable sans `.exe`, en minuscules.
pub fn extra_id(exe: &str) -> String {
    let low = exe.to_ascii_lowercase();
    low.strip_suffix(".exe").unwrap_or(&low).to_string()
}

/// Zone surveillée pour un jeu hors liste : la bande centrale basse, où la plupart des jeux
/// affichent kills, médailles et confirmations.
// ponytail: une zone fixe pour tous ; le réglage par jeu (`GameSettings::roi`) corrige les exceptions.
pub const GENERIC_ROI: [f32; 4] = [0.30, 0.55, 0.40, 0.30];

/// Texte lu à l'écran → majuscules sans accents, mots séparés par une espace.
pub fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_uppercase) {
        let c = match c {
            'À' | 'Â' | 'Ä' => 'A',
            'É' | 'È' | 'Ê' | 'Ë' => 'E',
            'Î' | 'Ï' => 'I',
            'Ô' | 'Ö' => 'O',
            'Ù' | 'Û' | 'Ü' => 'U',
            'Ç' => 'C',
            c if c.is_ascii_alphanumeric() => c,
            _ => ' ',
        };
        if c != ' ' || !out.ends_with(' ') {
            out.push(c);
        }
    }
    format!(" {} ", out.trim())
}

/// L'expression est-elle dans le texte, en mots entiers ?
pub fn says(normalized: &str, phrase: &str) -> bool {
    normalized.contains(&format!(" {phrase} "))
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
        assert_eq!(by_exe("FC26.exe").map(|g| g.id), Some("eafc"));
        let mut ids: Vec<_> = GAMES.iter().map(|g| g.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), GAMES.len(), "id en double");
        let mut exes: Vec<_> = GAMES.iter().flat_map(|g| g.exes.iter().map(|e| e.to_ascii_lowercase())).collect();
        exes.sort_unstable();
        exes.dedup();
        assert_eq!(exes.len(), GAMES.iter().map(|g| g.exes.len()).sum::<usize>(), "exe en double");
    }

    #[test]
    fn reads_banners_by_whole_words() {
        let t = normalize("#1 Victoire  Royale !");
        assert!(says(&t, "VICTOIRE ROYALE"));
        assert!(says(&normalize("ACE"), "ACE") && !says(&normalize("PLACE"), "ACE"));
        assert!(says(&normalize("Progrès réalisé !"), "PROGRES REALISE"));
        assert!(says(&normalize("K.O."), "K O"));
        for g in GAMES {
            for w in g.words {
                assert!(g.events.iter().any(|e| e.id == w.event), "{} : {} sans interrupteur", g.id, w.event);
            }
        }
    }
}
