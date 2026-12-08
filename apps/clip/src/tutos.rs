use studio_ui::help::Tuto;

const fn t(title: &'static str, key: &'static str, summary: &'static str, steps: &'static [&'static str]) -> Tuto {
    Tuto { title, key, summary, steps }
}

pub const CLIP: &[Tuto] = &[
    t("Clipper d'un raccourci", "Alt+F10", "Garde les dernières secondes de ta partie.", &["Pendant une partie, appuie sur Alt+F10 : les 30 dernières secondes deviennent un clip.", "Alt+F11 garde 2 minutes. Les durées et les touches se changent dans Raccourcis.", "Un bip confirme quand le clip est enregistré."]),
    t("Auto-clip", "", "Les kills, aces et victoires enregistrés tout seuls.", &["Dans Jeux, coche les moments à garder pour chaque jeu.", "Les actions proches sont regroupées : trois kills en dix secondes donnent un seul clip « Triple kill ».", "Dans Capture, règle combien de secondes garder avant et après."]),
    t("Calibrer Valorant, Fortnite, Apex", "Ctrl+Alt+F9", "Apprend à Clip à reconnaître ta bannière de kill.", &["Pendant l'enregistrement, Clip analyse directement l'image capturée par FFmpeg.", "Juste après un kill, pendant que la bannière est affichée, appuie sur Ctrl+Alt+F9. Un bip confirme.", "Si Clip rate des kills, baisse l'exigence de la détection ; s'il en invente, monte-la ou ajuste la zone surveillée."]),
    t("Performances et audio", "", "Pourquoi tes FPS ne bougent pas.", &["L'image de la fenêtre du jeu est capturée et encodée par la carte graphique (gfxcapture + NVENC/AMF/QSV), sans passer par le processeur.", "Jeu, Discord et micro (nettoyé par RNNoise) sont enregistrés sur des pistes séparées.", "Le tampon reste en mémoire : rien n'est écrit sur le disque avant un clip."]),
    t("Partager", "", "Un lien court pour Discord.", &["Sur clip.ethone.dev/app, connecte-toi et crée une clé, puis « Ouvrir dans Clip ».", "Les clips partent après la partie. Rends-les publics pour partager leur lien.", "Dans Clips, l'icône lien copie l'adresse d'un clip déjà envoyé."]),
    t("Monter un clip", "", "Ouvre un clip dans Cut.", &["Dans Clips, l'icône ciseaux envoie le clip dans Cut, le monteur de la suite Ethone."]),
];
