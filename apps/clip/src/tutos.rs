use studio_ui::help::Tuto;

const fn t(title: &'static str, key: &'static str, summary: &'static str, steps: &'static [&'static str]) -> Tuto {
    Tuto { title, key, summary, steps }
}

pub const CLIP: &[Tuto] = &[
    t("Clipper d'un raccourci", "Alt+F10", "Garde les dernières secondes de ta partie.", &["Pendant une partie, appuie sur Alt+F10 : les 30 dernières secondes deviennent un clip.", "Alt+F11 garde 2 minutes. Les durées et les touches se changent dans Raccourcis.", "Un bip confirme quand le clip est enregistré."]),
    t("Auto-clip", "", "Les kills, aces et victoires enregistrés tout seuls.", &["Dans Jeux, coche les moments à garder pour chaque jeu.", "Les actions proches sont regroupées : trois kills en dix secondes donnent un seul clip « Triple kill ».", "Dans Capture, règle combien de secondes garder avant et après."]),
    t("Calibrer Valorant, Fortnite, Apex", "Ctrl+Alt+F9", "Apprend à Clip à reconnaître ta bannière de kill.", &["Joue en mode plein écran fenêtré.", "Juste après un kill, pendant que la bannière est affichée, appuie sur Ctrl+Alt+F9. Un bip confirme.", "Si Clip rate des kills, baisse l'exigence de la détection ; s'il en invente, monte-la ou déplace la zone surveillée."]),
    t("Performances", "", "Pourquoi tes FPS ne bougent pas.", &["L'image est capturée et encodée par la carte graphique (NVENC, AMF ou Quick Sync), sans passer par le processeur.", "Le tampon reste en mémoire : rien n'est écrit sur le disque avant un clip.", "Hors partie, l'agent ne capture rien."]),
    t("Partager", "", "Un lien court pour Discord.", &["Sur clip.ethone.dev/app, connecte-toi et crée une clé, puis « Ouvrir dans Clip ».", "Les clips partent après la partie. Rends-les publics pour partager leur lien.", "Dans Clips, l'icône lien copie l'adresse d'un clip déjà envoyé."]),
    t("Monter un clip", "", "Ouvre un clip dans Cut.", &["Dans Clips, l'icône ciseaux envoie le clip dans Cut, le monteur de la suite Ethone."]),
];
