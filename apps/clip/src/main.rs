#![cfg_attr(windows, windows_subsystem = "windows")]
//! Ethone Clip : replay et auto-clip pour les jeux.
//! Un seul exécutable : `clip.exe` ouvre l'interface, `clip.exe --agent` tourne en fond sans fenêtre.

mod clipper;
mod detect;
mod editor;
mod games;
mod installed_games;
mod ipc;
mod library;
mod mic_dsp;
mod ring;
mod settings;

#[cfg(windows)]
mod agent;
#[cfg(windows)]
mod icons;
#[cfg(windows)]
mod kit;
#[cfg(windows)]
mod player;
#[cfg(windows)]
mod tutos;
#[cfg(windows)]
mod ui;

#[cfg(windows)]
fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--agent") {
        agent::run();
        return Ok(());
    }
    agent::win::register_protocol();
    let link = args.iter().position(|a| a == "--link").and_then(|i| args.get(i + 1));
    // Une seule interface : un lien ou le tray ramènent celle déjà ouverte, qui relit ses réglages.
    if agent::win::focus_existing_ui() {
        if let Some(url) = link {
            ui::apply_link(url);
        }
        return Ok(());
    }
    let mut page = args.iter().position(|a| a == "--page").and_then(|i| args.get(i + 1)).and_then(|p| ui::Page::from_name(p)).unwrap_or(ui::Page::Home);
    if let Some(url) = link
        && ui::apply_link(url)
    {
        page = ui::Page::Cloud;
    }
    ui::start_agent();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_decorations(false)
            .with_title("Clip")
            .with_icon(std::sync::Arc::new(studio_ui::app_window_icon("clip")))
            .with_inner_size([1240.0, 820.0])
            .with_min_inner_size([980.0, 620.0]),
        ..Default::default()
    };
    eframe::run_native("Clip", options, Box::new(move |cc| Ok(Box::new(ui::App::new(cc, page)))))
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Ethone Clip fonctionne sous Windows 10 et 11.");
}
