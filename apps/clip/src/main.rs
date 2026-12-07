#![cfg_attr(windows, windows_subsystem = "windows")]
//! Ethone Clip : replay et auto-clip pour les jeux.
//! Un seul exécutable : `clip.exe` ouvre l'interface, `clip.exe --agent` tourne en fond sans fenêtre.

mod clipper;
mod detect;
mod games;
mod ipc;
mod library;
mod ring;
mod settings;

#[cfg(windows)]
mod agent;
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
    let mut page = ui::Page::Home;
    if let Some(i) = args.iter().position(|a| a == "--link")
        && let Some(url) = args.get(i + 1)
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
