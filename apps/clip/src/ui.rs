//! L'interface de Clip : état de l'enregistreur, bibliothèque, jeux et réglages.
//! Elle ne capture rien elle-même : fermer la fenêtre libère toute sa mémoire, l'agent continue.

use crate::agent::{ffmpeg, win};
use crate::editor::{self, CropMode, ExportParams, TrackMix};
use crate::games::{GAMES, Source};
use crate::icons;
use crate::installed_games::{self, ScanResult};
use crate::ipc::{self, Command, Status};
use crate::library::{self, DateRange, Item, Query, SortBy};
use crate::settings::{self, Settings};
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, Frame, Key, Layout, Margin, Rect, RichText, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2, ViewportCommand, pos2, vec2};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use crate::kit::{self, FAINT, MUTED};
use studio_ui::pro::{self, semibold};

#[allow(non_snake_case)]
mod colors {
    use super::{Color32, kit};
    pub fn ACCENT() -> Color32 { kit::AMBER() }
    pub fn REC() -> Color32 { kit::TALLY() }
    pub fn SHELL_BG() -> Color32 { kit::BG() }
    pub fn HEADER_BG() -> Color32 { kit::CONSOLE() }
    pub fn CARD_BG() -> Color32 { kit::PANEL() }
    pub fn CARD_BORDER() -> Color32 { kit::LINE() }
    pub fn INK() -> Color32 { kit::SOFT() }
    pub fn INK_STRONG() -> Color32 { kit::TEXT() }
    pub fn FIELD() -> Color32 { kit::RAISED() }
    pub fn WELL() -> Color32 { kit::CONSOLE() }
}
use colors::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    Library,
    Editor,
    Games,
    Capture,
    Sound,
    Hotkeys,
    Cloud,
    General,
}

const PAGES: [(Page, &str, &str); 8] = [
    (Page::Home, "Accueil", "house"),
    (Page::Library, "Clips", "film"),
    (Page::Games, "Jeux", "gamepad-2"),
    (Page::Capture, "Capture", "monitor"),
    (Page::Sound, "Son", "audio-lines"),
    (Page::Hotkeys, "Raccourcis", "keyboard"),
    (Page::Cloud, "Cloud", "cloud"),
    (Page::General, "Général", "settings"),
];

impl Page {
    /// Page ouverte au lancement (`clip.exe --page jeux`).
    pub fn from_name(n: &str) -> Option<Self> {
        Some(match n {
            "accueil" => Page::Home,
            "clips" => Page::Library,
            "jeux" => Page::Games,
            "capture" => Page::Capture,
            "son" => Page::Sound,
            "raccourcis" => Page::Hotkeys,
            "cloud" => Page::Cloud,
            "general" => Page::General,
            _ => return None,
        })
    }
}

enum EditorMsg {
    Tracks(PathBuf, Vec<String>),
    Strip(PathBuf, Vec<PathBuf>),
    Preview(PathBuf, f32, PathBuf),
    Exported(Result<PathBuf, String>, bool),
    Shared(Result<PathBuf, String>, ShareTarget),
}

#[derive(Clone, Copy, PartialEq)]
enum ShareTarget {
    Discord,
    TikTok,
    YouTube,
}

struct EditorState {
    item: Item,
    title: String,
    start_secs: f32,
    end_secs: f32,
    playhead: f32,
    playing: bool,
    last_tick: Instant,
    crop: CropMode,
    tracks: Vec<TrackMix>,
    mix_audio: bool,
    strip: Vec<TextureHandle>,
    preview_tex: Option<TextureHandle>,
    preview_at: f32,
    last_scrub_req: Option<(f32, Instant)>,
    busy_export: bool,
    /// Ce que la souris tient sur la pellicule : 0 = début, 1 = fin, 2 = tête de lecture.
    drag: Option<u8>,
    player: Option<crate::player::Player>,
    video_tex: Option<TextureHandle>,
    played_tracks: Vec<TrackMix>,
    tx: Sender<EditorMsg>,
    rx: Receiver<EditorMsg>,
}

/// Les sons réglables d'un clip : la piste « Mix » est cachée quand chaque son existe à part.
fn source_tracks(names: Vec<String>, prev: &[TrackMix]) -> Vec<TrackMix> {
    let has_sources = names.len() > 1;
    names
        .into_iter()
        .enumerate()
        .filter(|(_, n)| !(has_sources && n == "Mix"))
        .map(|(index, name)| {
            let old = prev.iter().find(|t| t.index == index);
            TrackMix { index, name, volume: old.map_or(1.0, |t| t.volume), muted: old.is_some_and(|t| t.muted) }
        })
        .collect()
}

impl EditorState {
    fn open(item: Item, ctx: &egui::Context) -> Self {
        let dur = item.meta.duration.max(1.0);
        let initial_tracks = source_tracks(item.meta.tracks.clone(), &[]);
        let (tx, rx) = mpsc::channel();
        let video = item.video.clone();
        let title = item.title();

        if let Some(ff) = ffmpeg::locate() {
            let (tx1, v1, c1) = (tx.clone(), video.clone(), ctx.clone());
            std::thread::spawn(move || {
                let tracks = editor::probe_tracks(&ff, &v1);
                let _ = tx1.send(EditorMsg::Tracks(v1.clone(), tracks));
                let strip = editor::extract_filmstrip(&ff, &v1, dur, 20);
                let _ = tx1.send(EditorMsg::Strip(v1.clone(), strip));
                if let Some(p) = editor::extract_frame(&ff, &v1, 0.0) {
                    let _ = tx1.send(EditorMsg::Preview(v1, 0.0, p));
                }
                c1.request_repaint();
            });
        }

        Self {
            item,
            title,
            start_secs: 0.0,
            end_secs: dur,
            playhead: 0.0,
            playing: false,
            last_tick: Instant::now(),
            crop: CropMode::Original,
            tracks: initial_tracks,
            mix_audio: false,
            strip: Vec::new(),
            preview_tex: None,
            preview_at: -1.0,
            last_scrub_req: None,
            busy_export: false,
            drag: None,
            player: None,
            video_tex: None,
            played_tracks: Vec::new(),
            tx,
            rx,
        }
    }
}

enum GameMsg {
    Scanned(ScanResult),
    Icon(String, PathBuf),
}

pub struct App {
    s: Settings,
    saved: Settings,
    page: Page,
    status: Arc<Mutex<Option<Status>>>,
    items: Vec<Item>,
    scanned: Option<Instant>,
    last_clips_session: u32,
    thumbs: HashMap<PathBuf, Option<TextureHandle>>,
    installed: ScanResult,
    game_icons: HashMap<String, TextureHandle>,
    game_rx: Receiver<GameMsg>,
    game_filter: usize,
    expanded_game: Option<String>,
    query: Query,
    game_search: String,
    editor: Option<EditorState>,
    binding: Option<usize>,
    new_game: String,
    new_chat_app: String,
    /// Micros branchés (identifiant, nom), relus à l'ouverture de la page Son.
    mics: Vec<(String, String)>,
    cloud_probe: Arc<Mutex<(bool, Option<(bool, String)>)>>,
    toast: Option<(String, Instant)>,
    dwm_styled: bool,
    icon: TextureHandle,
    palette: studio_ui::palette::Palette,
    help: studio_ui::help::Help,
    settings_seen: Option<std::time::SystemTime>,
}

fn spawn_game_scan(ctx: egui::Context) -> Receiver<GameMsg> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let scan = installed_games::scan();
        let _ = tx.send(GameMsg::Scanned(scan.clone()));
        ctx.request_repaint();

        // Logo du paquet, sinon icône du .exe, sinon vignette Steam.
        let icon_for = |key: &str, inst: Option<&installed_games::InstalledGame>, appid: Option<u32>| {
            inst.and_then(|i| i.logo.as_deref()).and_then(|l| icons::copy_logo(l, key))
                .or_else(|| inst.and_then(|i| i.exe_path.as_deref()).and_then(|e| icons::extract_exe_icon(e, key)))
                .or_else(|| appid.and_then(icons::fetch_steam_banner))
        };
        let send = |key: String, png: PathBuf| {
            let _ = tx.send(GameMsg::Icon(key, png));
            ctx.request_repaint();
        };
        for g in GAMES {
            let inst = scan.known.get(g.id);
            if let Some(png) = icon_for(g.id, inst, g.steam_appid.or(inst.and_then(|i| i.steam_appid))) {
                send(g.id.to_string(), png);
            }
        }
        for ex in &scan.extras {
            if let Some(png) = icon_for(&ex.key, Some(ex), ex.steam_appid) {
                send(ex.key.clone(), png);
            }
        }
    });
    rx
}

impl App {
    pub fn new(cc: &eframe::CreationContext, page: Page) -> Self {
        pro::apply(&cc.egui_ctx);
        kit::set_theme(Settings::load().theme);
        kit::apply(&cc.egui_ctx);
        let status = Arc::new(Mutex::new(None));
        // L'état de l'agent est relevé en fond, deux fois par seconde.
        let st = status.clone();
        let ctx = cc.egui_ctx.clone();
        std::thread::spawn(move || {
            loop {
                let s = ipc::send(&Command::Status);
                if let Ok(mut g) = st.lock() {
                    *g = s;
                }
                ctx.request_repaint();
                std::thread::sleep(Duration::from_millis(500));
            }
        });
        let s = Settings::load();
        let game_rx = spawn_game_scan(cc.egui_ctx.clone());
        Self {
            saved: s.clone(),
            s,
            page,
            status,
            items: Vec::new(),
            scanned: None,
            last_clips_session: 0,
            thumbs: HashMap::new(),
            installed: ScanResult::default(),
            game_icons: HashMap::new(),
            game_rx,
            game_filter: 1,
            expanded_game: None,
            query: Query::default(),
            game_search: String::new(),
            editor: None,
            binding: None,
            new_game: String::new(),
            new_chat_app: String::new(),
            mics: crate::agent::audio::list_mics(),
            cloud_probe: Arc::new(Mutex::new((false, None))),
            toast: None,
            dwm_styled: false,
            icon: studio_ui::icon_texture(&cc.egui_ctx, "clip"),
            palette: studio_ui::palette::Palette::new(&cc.egui_ctx),
            help: studio_ui::help::Help::new("Clip", crate::tutos::CLIP),
            settings_seen: settings::modified(),
        }
    }

    fn status(&self) -> Option<Status> {
        self.status.lock().ok().and_then(|s| s.clone())
    }

    fn notify(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
    }

    /// Enregistre les réglages modifiés et prévient l'agent.
    fn persist(&mut self) {
        let m = settings::modified();
        if m != self.settings_seen {
            self.settings_seen = m;
            // Changé ailleurs (lien ethone-clip:// ouvert depuis le site) et rien en cours ici : on relit.
            if self.s == self.saved {
                let fresh = Settings::load();
                if fresh != self.s {
                    let linked = self.s.cloud.key.is_empty() && !fresh.cloud.key.is_empty();
                    self.saved = fresh.clone();
                    self.s = fresh;
                    if linked {
                        self.page = Page::Cloud;
                        self.notify("PC relié à ton compte : tes clips partiront sur le cloud");
                    }
                }
                return;
            }
        }
        if self.s == self.saved {
            return;
        }
        match self.s.save() {
            Ok(()) => {
                self.saved = self.s.clone();
                self.settings_seen = settings::modified();
                ipc::send(&Command::Reload);
            }
            Err(e) => self.notify(format!("Réglages non enregistrés : {e}")),
        }
    }

    fn rescan(&mut self) {
        self.items = library::scan(&self.s.output());
        self.scanned = Some(Instant::now());
    }

    fn commands(&self) -> Vec<studio_ui::palette::Cmd> {
        use studio_ui::palette::Cmd;
        let mut v = vec![
            Cmd::new("Clipper les 30 dernières secondes", "Agent", "clip30"),
            Cmd::new("Clipper les 2 dernières minutes", "Agent", "clip120"),
            Cmd::new("Ouvrir le dossier des clips", "Clips", "folder"),
            Cmd::new("Ouvrir Mes clips sur le web", "Cloud", "web"),
            Cmd::new("Redémarrer l'agent", "Agent", "restart"),
        ];
        for (p, label, _) in PAGES {
            v.push(Cmd::new(format!("Aller à : {label}"), "Navigation", format!("page:{}", PAGES.iter().position(|x| x.0 == p).unwrap_or(0))));
        }
        v
    }

    fn run(&mut self, id: &str) {
        match id {
            "clip30" => self.clip(30),
            "clip120" => self.clip(120),
            "folder" => open_path(&self.s.output()),
            "web" => open_url(&format!("{}/app", self.s.cloud.server.trim_end_matches('/'))),
            "restart" => {
                ipc::send(&Command::Quit);
                std::thread::sleep(Duration::from_millis(300));
                start_agent();
            }
            _ => {
                if let Some(k) = id.strip_prefix("page:").and_then(|k| k.parse::<usize>().ok()) {
                    self.page = PAGES[k.min(PAGES.len() - 1)].0;
                }
            }
        }
    }

    fn clip(&mut self, secs: u32) {
        match ipc::send(&Command::Clip(secs)) {
            Some(s) if s.state == "enregistre" => self.notify(format!("Clip des {secs} dernières secondes demandé")),
            Some(_) => self.notify("Rien à clipper : l'enregistreur ne tourne pas"),
            None => self.notify("L'agent ne répond pas"),
        }
    }

    fn open_editor(&mut self, ctx: &egui::Context, item: Item) {
        self.editor = Some(EditorState::open(item, ctx));
        self.page = Page::Editor;
    }

    fn toggle_favorite(&mut self, item: &Item) {
        let mut meta = item.meta.clone();
        meta.favorite = !meta.favorite;
        if library::write_meta(&item.video, &meta).is_ok() {
            if let Some(ed) = &mut self.editor
                && ed.item.video == item.video
            {
                ed.item.meta.favorite = meta.favorite;
            }
            self.rescan();
            self.notify(if meta.favorite { "Ajouté aux favoris (protégé contre le nettoyage)" } else { "Retiré des favoris" });
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        if !self.dwm_styled {
            self.dwm_styled = true;
            icons::style_window("Clip");
        }
        while let Ok(msg) = self.game_rx.try_recv() {
            match msg {
                GameMsg::Scanned(res) => {
                    if res.known.is_empty() && res.extras.is_empty() {
                        self.game_filter = 0;
                    }
                    self.installed = res;
                }
                GameMsg::Icon(key, path) => {
                    if let Ok(img) = image::open(&path) {
                        let rgba = img.to_rgba8();
                        let sz = [rgba.width() as usize, rgba.height() as usize];
                        let tex = ctx.load_texture(format!("gicon-{key}"), egui::ColorImage::from_rgba_unmultiplied(sz, rgba.as_raw()), egui::TextureOptions::LINEAR);
                        self.game_icons.insert(key, tex);
                    }
                }
            }
        }
        // La palette commune réapplique l'accent de la suite : Clip garde le sien.
        kit::set_theme(self.s.theme);
        if ctx.global_style().visuals.selection.bg_fill != kit::AMBER() {
            kit::apply(ctx);
        }
        studio_ui::chrome::resize(ctx);
        self.palette.keys(ctx);
        if self.palette.open {
            let cmds = self.commands();
            if let Some(id) = self.palette.show(ctx, &mut self.help, cmds) {
                self.run(&id);
            }
        }
        let session_clips = self.status().map_or(0, |s| s.clips_session);
        if session_clips != self.last_clips_session {
            self.last_clips_session = session_clips;
            self.scanned = None;
        }
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let on_clip_page = matches!(self.page, Page::Home | Page::Library);
        if self.scanned.is_none() || (!minimized && on_clip_page && self.scanned.is_some_and(|t| t.elapsed() > Duration::from_secs(60))) {
            self.rescan();
        }
        self.top_bar(root);
        egui::CentralPanel::default().frame(Frame::new().fill(SHELL_BG()).inner_margin(Margin::symmetric(32, 24))).show(root, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let max_w = ui.available_width().min(1220.0);
                ui.set_max_width(max_w);
                match self.page {
                    Page::Home => self.home(ui),
                    Page::Library => self.library(ui),
                    Page::Editor => self.editor_view(ui),
                    Page::Games => self.games(ui),
                    Page::Capture => self.capture(ui),
                    Page::Sound => self.sound(ui),
                    Page::Hotkeys => self.hotkeys(ui),
                    Page::Cloud => self.cloud(ui),
                    Page::General => self.general(ui),
                }
            });
        });
        self.persist();
        if let Some((t, at)) = &self.toast {
            if at.elapsed() > Duration::from_secs(3) {
                self.toast = None;
            } else {
                toast(ctx, t);
            }
        }
        self.help.show(ctx);
        let fast = self.page == Page::Editor && self.editor.as_ref().is_some_and(|e| e.playing || e.busy_export);
        ctx.request_repaint_after(if minimized {
            Duration::from_secs(2)
        } else if fast {
            Duration::from_millis(15)
        } else {
            Duration::from_millis(500)
        });
    }
}

/* ---------- Cadre ---------- */

impl App {
    fn top_bar(&mut self, root: &mut Ui) {
        let status = self.status();
        let installed_count = self.installed.known.len() + self.installed.extras.len();
        let ctx = root.ctx().clone();
        let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));

        egui::Panel::left("console").exact_size(228.0).resizable(false).show_separator_line(false).frame(Frame::new().fill(HEADER_BG()).inner_margin(Margin::symmetric(14, 16))).show(root, |ui| {
            let drag = ui.interact(Rect::from_min_size(ui.max_rect().min - vec2(14.0, 16.0), vec2(228.0, 56.0)), egui::Id::NULL.with("clip-side-drag"), Sense::click_and_drag());
            if drag.drag_started_by(egui::PointerButton::Primary) {
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }
            ui.horizontal(|ui| {
                ui.add(egui::Image::new((self.icon.id(), Vec2::splat(28.0))));
                ui.add_space(4.0);
                ui.label(RichText::new("Clip").font(semibold(18.0)).color(INK_STRONG()));
            });
            ui.add_space(18.0);
            tally(ui, status.as_ref(), self.s.buffer_secs);
            ui.add_space(18.0);

            for (p, label, icon) in PAGES {
                let on = self.page == p || (p == Page::Library && self.page == Page::Editor);
                let badge = match p {
                    Page::Library if !self.items.is_empty() => Some(self.items.len()),
                    Page::Games if installed_count > 0 => Some(installed_count),
                    _ => None,
                };
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
                let fill = if on {
                    FIELD()
                } else if resp.hovered() {
                    INK_STRONG().gamma_multiply(0.05)
                } else {
                    Color32::TRANSPARENT
                };
                ui.painter().rect_filled(r, CornerRadius::same(9), fill);
                if on {
                    ui.painter().rect_filled(Rect::from_min_size(pos2(r.left(), r.top() + 10.0), vec2(3.0, 18.0)), CornerRadius::same(2), ACCENT());
                }
                let ink = if on { INK_STRONG() } else if resp.hovered() { INK() } else { MUTED() };
                pro::lucide(ui.painter(), Rect::from_center_size(pos2(r.left() + 22.0, r.center().y), Vec2::splat(17.0)), icon, if on { ACCENT() } else { ink });
                ui.painter().text(pos2(r.left() + 42.0, r.center().y), Align2::LEFT_CENTER, label, if on { semibold(13.5) } else { egui::FontId::proportional(13.5) }, ink);
                if let Some(n) = badge {
                    ui.painter().text(pos2(r.right() - 12.0, r.center().y), Align2::RIGHT_CENTER, n.to_string(), egui::FontId::proportional(12.0), FAINT());
                }
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    self.page = p;
                }
                ui.add_space(2.0);
            }

            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                let rec = status.as_ref().is_some_and(|s| s.state == "enregistre");
                ui.horizontal(|ui| {
                    kit::kbd(ui, &self.s.hotkeys.short);
                    ui.label(RichText::new("en jeu").size(12.0).color(FAINT()));
                });
                ui.add_space(8.0);
                let w = ui.available_width();
                let lbl = format!("Clipper {} s", self.s.hotkeys.short_secs);
                let resp = kit::big(ui, &lbl, w, |p, r, c| pro::lucide(p, r, "scissors", c), rec);
                if rec && resp.clicked() {
                    self.clip(self.s.hotkeys.short_secs);
                }
            });
        });

        egui::Panel::top("barre").exact_size(40.0).show_separator_line(false).frame(Frame::new().fill(SHELL_BG()).inner_margin(Margin::symmetric(10, 0))).show(root, |ui| {
            let drag = ui.interact(ui.max_rect(), egui::Id::NULL.with("clip-header-drag"), Sense::click_and_drag());
            if drag.double_clicked() {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(!max));
            } else if drag.drag_started_by(egui::PointerButton::Primary) {
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for (k, icon) in [(2usize, "x"), (1, if max { "copy" } else { "square" }), (0, "minus")] {
                    let (br, bresp) = ui.allocate_exact_size(vec2(34.0, 28.0), Sense::click());
                    if bresp.hovered() {
                        let hfill = if k == 2 { Color32::from_rgb(196, 43, 28) } else { INK_STRONG().gamma_multiply(0.08) };
                        ui.painter().rect_filled(br, CornerRadius::same(7), hfill);
                    }
                    pro::lucide(ui.painter(), Rect::from_center_size(br.center(), Vec2::splat(13.0)), icon, if bresp.hovered() && k == 2 { Color32::WHITE } else { MUTED() });
                    if bresp.clicked() {
                        ctx.send_viewport_cmd(match k {
                            0 => ViewportCommand::Minimized(true),
                            1 => ViewportCommand::Maximized(!max),
                            _ => ViewportCommand::Close,
                        });
                    }
                }
                ui.add_space(8.0);
                if kit::icon_button(ui, 28.0, false, "Rechercher une commande (Ctrl+K)", |p, r, c| pro::lucide(p, r, "search", c)).clicked() {
                    self.palette.open = true;
                }
            });
        });
    }

    fn game_icon_tex(&self, id_or_name: &str) -> Option<&TextureHandle> {
        if let Some(t) = self.game_icons.get(id_or_name) {
            return Some(t);
        }
        let low = id_or_name.to_ascii_lowercase();
        if let Some(t) = self.game_icons.get(&low) {
            return Some(t);
        }
        if let Some(g) = GAMES.iter().find(|g| g.name.eq_ignore_ascii_case(id_or_name) || g.id.eq_ignore_ascii_case(id_or_name)) {
            if let Some(t) = self.game_icons.get(g.id) {
                return Some(t);
            }
        }
        if let Some(ex) = self.installed.extras.iter().find(|e| e.key.eq_ignore_ascii_case(id_or_name) || e.name.eq_ignore_ascii_case(id_or_name) || e.exe_name.eq_ignore_ascii_case(id_or_name)) {
            return self.game_icons.get(&ex.key);
        }
        None
    }

    /// Une tuile de jeu de taille fixe : icône, nom sur une ligne, détail en dessous.
    fn game_tile(&self, ui: &mut Ui, w: f32, key: &str, name: &str, color: [u8; 3], sub: &str) -> egui::Response {
        let (r, resp) = ui.allocate_exact_size(vec2(w, 58.0), Sense::click());
        let fill = if resp.hovered() { kit::RAISED() } else { CARD_BG() };
        ui.painter().rect_filled(r, CornerRadius::same(12), fill);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(vec2(12.0, 0.0))).layout(Layout::left_to_right(Align::Center)));
        self.draw_game_icon(&mut child, key, name, color, 36.0, 8);
        child.add_space(10.0);
        child.vertical(|ui| {
            ui.add_space(2.0);
            ui.add(egui::Label::new(RichText::new(name).font(semibold(13.0)).color(INK_STRONG())).truncate().selectable(false));
            ui.add(egui::Label::new(RichText::new(sub).size(11.0).color(MUTED())).truncate().selectable(false));
        });
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    }

    fn mode_label(&self, id: &str) -> &'static str {
        let gs = self.s.game(id);
        if !gs.enabled {
            "Ignoré"
        } else if gs.auto_clip {
            "Auto-clip"
        } else {
            "Manuel"
        }
    }

    fn draw_game_icon(&self, ui: &mut Ui, id_or_key: &str, name: &str, fallback_color: [u8; 3], size: f32, rounding: u8) {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
        if let Some(tex) = self.game_icon_tex(id_or_key).or_else(|| self.game_icon_tex(name)) {
            let t_sz = tex.size_vec2();
            // Si la texture vient d'une bannière Steam rectangulaire (460x215), on recadre au centre en carré.
            let uv = if t_sz.x > t_sz.y * 1.25 {
                let half_u = (t_sz.y / t_sz.x) * 0.5;
                Rect::from_min_max(pos2(0.5 - half_u, 0.0), pos2(0.5 + half_u, 1.0))
            } else {
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))
            };
            ui.painter().add(egui::epaint::RectShape::filled(r, CornerRadius::same(rounding), Color32::WHITE).with_texture(tex.id(), uv));
            ui.painter().rect_stroke(r, CornerRadius::same(rounding), Stroke::new(1.0, Color32::from_white_alpha(24)), StrokeKind::Inside);
        } else {
            let [cr, cg, cb] = fallback_color;
            let fill = Color32::from_rgb(cr, cg, cb).gamma_multiply(0.22);
            let ink = Color32::from_rgb(cr, cg, cb);
            ui.painter().rect_filled(r, CornerRadius::same(rounding), fill);
            ui.painter().rect_stroke(r, CornerRadius::same(rounding), Stroke::new(1.0, ink.gamma_multiply(0.55)), StrokeKind::Inside);
            let _ = name;
            pro::lucide(ui.painter(), Rect::from_center_size(r.center(), Vec2::splat(size * 0.5)), "gamepad-2", ink);
        }
    }
}

/// Le voyant de la régie : rouge quand on enregistre, avec ce qui est gardé en mémoire.
fn tally(ui: &mut Ui, s: Option<&Status>, buffer_secs: u32) {
    let (head, sub, col) = match s.map(|s| s.state.as_str()) {
        None => ("Enregistreur arrêté".to_string(), "Rien n'est gardé".to_string(), FAINT()),
        Some("enregistre") => (
            s.and_then(|s| s.game.clone()).unwrap_or_else(|| "Écran".into()),
            format!("{:.0} s sur {buffer_secs} en mémoire", s.map_or(0.0, |s| s.buffered_secs)),
            REC(),
        ),
        Some("prepare") => ("Préparation".into(), "Premier lancement".into(), ACCENT()),
        Some("pause") => ("En pause".into(), "Reprends depuis l'icône".into(), MUTED()),
        Some("erreur") => ("À vérifier".into(), "Voir l'accueil".into(), REC()),
        _ => ("Prêt".into(), "En attente d'un jeu".into(), kit::READY()),
    };
    Frame::new().fill(SHELL_BG()).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(12.0, 30.0), Sense::hover());
            let live = col == REC() && s.is_some_and(|s| s.state == "enregistre");
            let pulse = if live { 0.55 + 0.45 * ((ui.input(|i| i.time) * 2.5).sin() as f32).abs() } else { 1.0 };
            ui.painter().circle_filled(r.center(), 5.0, col.gamma_multiply(pulse));
            ui.vertical(|ui| {
                ui.label(RichText::new(head).font(semibold(13.0)).color(INK_STRONG()));
                ui.label(RichText::new(sub).size(11.5).color(MUTED()));
            });
        });
    });
}

fn sanitize_file_name(title: &str) -> String {
    let clean: String = title.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { '_' } else { c }).collect();
    let clean = clean.trim().trim_end_matches('.').to_string();
    if clean.is_empty() { "Clip".into() } else { clean }
}

/// Met le fichier dans le presse-papiers comme un fichier copié dans l'Explorateur.
fn copy_file_to_clipboard(path: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let ok = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", "Set-Clipboard -LiteralPath $env:CLIP_FILE"])
        .env("CLIP_FILE", path)
        .creation_flags(0x0800_0000)
        .status()
        .map_err(|e| e.to_string())?
        .success();
    if ok { Ok(()) } else { Err("Copie dans le presse-papiers impossible".into()) }
}

fn toast(ctx: &egui::Context, text: &str) {
    egui::Area::new(egui::Id::NULL.with("toast")).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -28.0)).order(egui::Order::Foreground).show(ctx, |ui| {
        Frame::new().fill(HEADER_BG()).stroke(Stroke::new(1.0, CARD_BORDER())).corner_radius(CornerRadius::same(12)).inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| {
            ui.label(RichText::new(text).color(INK_STRONG()));
        });
    });
}

fn title(ui: &mut Ui, _eyebrow: &str, text: &str, sub: &str) {
    ui.label(RichText::new(text).font(semibold(26.0)).color(INK_STRONG()));
    if !sub.is_empty() {
        ui.add_space(4.0);
        ui.label(RichText::new(sub).size(13.5).color(MUTED()));
    }
    ui.add_space(20.0);
}

fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Frame::new().fill(CARD_BG()).corner_radius(CornerRadius::same(12)).inner_margin(Margin::same(20)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
    ui.add_space(12.0);
}

fn section(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(semibold(16.0)).color(INK_STRONG()));
    ui.add_space(12.0);
}

fn row(ui: &mut Ui, label: &str, hint: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width(ui.available_width() * 0.5);
            ui.label(RichText::new(label).color(INK()));
            if !hint.is_empty() {
                ui.label(RichText::new(hint).size(11.5).color(FAINT()));
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), add);
    });
    ui.add_space(12.0);
}

/// Auto-clip, manuel (raccourcis seulement) ou ignoré.
fn mode_picker(ui: &mut Ui, gs: &mut settings::GameSettings) {
    let mut v = match (gs.enabled, gs.auto_clip) {
        (false, _) => 2,
        (true, true) => 0,
        (true, false) => 1,
    };
    kit::segmented(ui, &mut v, &["Auto-clip", "Manuel", "Ignoré"]);
    gs.enabled = v != 2;
    if v != 2 {
        gs.auto_clip = v == 0;
    }
}

fn toggle(ui: &mut Ui, on: &mut bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(38.0, 22.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
    }
    let t = ui.ctx().animate_bool(resp.id, *on);
    ui.painter().rect_filled(r, CornerRadius::same(11), Color32::from(egui::lerp(egui::Rgba::from(FIELD())..=egui::Rgba::from(ACCENT()), t)));
    ui.painter().circle_filled(pos2(egui::lerp(r.left() + 11.0..=r.right() - 11.0, t), r.center().y), 8.0, if *on { kit::ON_AMBER() } else { INK_STRONG() });
    resp.clicked()
}

fn choice(ui: &mut Ui, id: &str, value: &mut usize, items: &[&str]) {
    egui::ComboBox::from_id_salt(id).selected_text(items.get(*value).copied().unwrap_or("")).width(200.0).show_ui(ui, |ui| {
        for (k, it) in items.iter().enumerate() {
            ui.selectable_value(value, k, *it);
        }
    });
}

/* ---------- Pages ---------- */

impl App {
    fn home(&mut self, ui: &mut Ui) {
        let status = self.status();
        let is_rec = status.as_ref().is_some_and(|s| s.state == "enregistre");

        Frame::new().fill(CARD_BG()).corner_radius(CornerRadius::same(16)).inner_margin(Margin::same(24)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let Some(s) = &status else {
                ui.label(RichText::new("L'enregistreur est arrêté").font(semibold(24.0)).color(INK_STRONG()));
                ui.add_space(4.0);
                ui.label(RichText::new("Il tourne en fond et se met à garder les dernières minutes dès qu'un jeu s'ouvre.").size(13.5).color(MUTED()));
                ui.add_space(16.0);
                if kit::primary(ui, "Démarrer l'enregistreur").clicked() {
                    start_agent();
                }
                return;
            };
            let game_name = s.game.clone().unwrap_or_else(|| "Aucun jeu".into());
            let game_color = s.game.as_deref().and_then(|n| GAMES.iter().find(|g| g.name.eq_ignore_ascii_case(n))).map_or([255, 178, 63], |g| g.color);
            let (head, sub) = match s.state.as_str() {
                "enregistre" => (
                    format!("{} est en mémoire", s.game.as_deref().unwrap_or("Ton écran")),
                    format!("Les {:.0} dernières secondes sont prêtes à être clippées, encodées en {} ({:.0} Mo).", s.buffered_secs, s.encoder, s.buffer_mb),
                ),
                "prepare" => (
                    "Préparation de l'enregistreur".into(),
                    s.preparing.map_or("Test de la carte graphique…".into(), |(a, b)| format!("Téléchargement de FFmpeg : {} sur {} Mo.", a >> 20, b >> 20)),
                ),
                "pause" => ("Enregistrement en pause".into(), "Reprends-le depuis l'icône Clip près de l'horloge.".into()),
                "erreur" => ("L'enregistrement ne démarre pas".into(), s.error.clone().unwrap_or_default()),
                _ if self.s.auto_detect => ("Prêt, en attente d'un jeu".into(), "Lance n'importe quel jeu : Clip le reconnaît tout seul et garde les dernières minutes.".into()),
                _ => ("Prêt, en attente d'un jeu".into(), "Lance un jeu de ta liste : Clip garde les dernières minutes.".into()),
            };
            ui.horizontal(|ui| {
                self.draw_game_icon(ui, &game_name, &game_name, game_color, 56.0, 14);
                ui.add_space(14.0);
                ui.vertical(|ui| {
                    ui.set_max_width(ui.available_width() - 260.0);
                    ui.label(RichText::new(head).font(semibold(24.0)).color(INK_STRONG()));
                    ui.add_space(2.0);
                    ui.label(RichText::new(sub).size(13.0).color(MUTED()));
                    if s.auto_game {
                        ui.add_space(4.0);
                        ui.label(RichText::new("Reconnu automatiquement").size(12.0).color(ACCENT()));
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if is_rec {
                        if kit::primary_icon(ui, &format!("Clipper {} s", self.s.hotkeys.short_secs), |p, r, c| pro::lucide(p, r, "scissors", c)).clicked() {
                            self.clip(self.s.hotkeys.short_secs);
                        }
                        ui.add_space(4.0);
                        if kit::secondary(ui, "Marquer").clicked() {
                            ipc::send(&Command::Mark);
                            self.notify("Marqueur posé");
                        }
                    } else if s.state == "erreur" {
                        if kit::primary(ui, "Réessayer").clicked() {
                            ipc::send(&Command::RetryPrep);
                            self.notify("Nouvelle vérification lancée");
                        }
                    } else if kit::secondary(ui, "Ouvrir le dossier").clicked() {
                        open_path(&self.s.output());
                    }
                });
            });
            ui.add_space(20.0);
            let total = self.s.buffer_secs.max(10) as f32;
            let filled = if is_rec {
                s.buffered_secs / total
            } else {
                s.preparing.map_or(0.0, |(a, b)| a as f32 / b.max(1) as f32)
            };
            kit::tape(ui, ui.available_width(), total, filled, is_rec);
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                kit::kbd(ui, &self.s.hotkeys.short);
                ui.label(RichText::new(format!("garde {} s", self.s.hotkeys.short_secs)).size(12.0).color(MUTED()));
                ui.add_space(12.0);
                kit::kbd(ui, &self.s.hotkeys.long);
                ui.label(RichText::new(format!("garde {} s", self.s.hotkeys.long_secs)).size(12.0).color(MUTED()));
                ui.add_space(12.0);
                kit::kbd(ui, &self.s.hotkeys.marker);
                ui.label(RichText::new("pose un marqueur").size(12.0).color(MUTED()));
                if is_rec && !s.active_tracks.is_empty() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        for tr in s.active_tracks.iter().rev() {
                            kit::chip(ui, tr);
                        }
                    });
                }
            });
            if let Some(e) = &s.error
                && s.state != "erreur"
            {
                ui.add_space(8.0);
                ui.label(RichText::new(e).size(12.0).color(REC()));
            }
        });
        ui.add_space(12.0);

        let detected_count = self.installed.known.len() + self.installed.extras.len();
        let st = status.unwrap_or_default();
        ui.horizontal_wrapped(|ui| {
            kit::chip(ui, &format!("{} clips cette session", st.clips_session));
            kit::chip(ui, &format!("{} clips sur ton PC", self.items.len()));
            kit::chip(ui, &format!("{detected_count} jeux installés reconnus"));
            kit::chip(ui, &format!("{} Mo de mémoire pendant une partie", self.s.buffer_mb()));
        });
        ui.add_space(26.0);

        // Vitrine des jeux installés détectés avec leurs vraies icônes
        let ready_known: Vec<_> = GAMES.iter().filter(|g| self.installed.known.contains_key(g.id)).collect();
        if !ready_known.is_empty() || !self.installed.extras.is_empty() {
            ui.horizontal(|ui| {
                section(ui, "Jeux prêts sur ton PC");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if kit::ghost(ui, "Tout gérer").clicked() {
                        self.page = Page::Games;
                    }
                });
            });
            let mut jump_game: Option<String> = None;
            let mut tiles: Vec<(String, String, [u8; 3], String, bool)> = ready_known
                .iter()
                .map(|g| (g.id.to_string(), g.name.to_string(), g.color, format!("{} · {}", self.installed.known[g.id].launcher, self.mode_label(g.id)), true))
                .collect();
            for ex in &self.installed.extras {
                tiles.push((ex.key.clone(), ex.name.clone(), [120, 140, 170], format!("{} · {}", ex.launcher, self.mode_label(&crate::games::extra_id(&ex.exe_name))), false));
            }
            let cols = ((ui.available_width() + 10.0) / 230.0).floor().clamp(1.0, 4.0) as usize;
            let tile_w = (ui.available_width() - 10.0 * (cols as f32 - 1.0)) / cols as f32;
            for row in tiles.chunks(cols).take(2) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    for (key, name, color, sub, known) in row {
                        if self.game_tile(ui, tile_w, key, name, *color, sub).clicked() {
                            if *known {
                                jump_game = Some(key.clone());
                            } else {
                                self.page = Page::Games;
                                self.game_filter = 3;
                            }
                        }
                    }
                });
                ui.add_space(10.0);
            }
            if let Some(gid) = jump_game {
                self.expanded_game = Some(gid);
                self.page = Page::Games;
            }
            ui.add_space(22.0);
        }

        if !self.items.is_empty() {
            ui.horizontal(|ui| {
                section(ui, "Derniers clips");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if kit::ghost(ui, "Voir tous les clips").clicked() {
                        self.page = Page::Library;
                    }
                });
            });
            let recent: Vec<Item> = self.items.iter().take(4).cloned().collect();
            self.grid(ui, &recent);
        }
    }

    fn library(&mut self, ui: &mut Ui) {
        let favs = self.items.iter().filter(|i| i.meta.favorite).count();
        title(ui, "", "Clips", &format!("{} clips, dont {} en favoris, dans {}", self.items.len(), favs, self.s.output().display()));
        let mut games: Vec<String> = self.items.iter().map(|i| i.meta.game.clone()).filter(|g| !g.is_empty()).collect();
        games.sort();
        games.dedup();

        // Barre de recherche et filtres (jeu, date, favoris, tri)
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.query.search).hint_text("Rechercher (titre, jeu, kill…)").desired_width(220.0));
            let mut date_idx = match self.query.date {
                DateRange::All => 0,
                DateRange::Today => 1,
                DateRange::Week => 2,
                DateRange::Month => 3,
            };
            choice(ui, "lib-date", &mut date_idx, &library::DATE_RANGES);
            self.query.date = match date_idx {
                1 => DateRange::Today,
                2 => DateRange::Week,
                3 => DateRange::Month,
                _ => DateRange::All,
            };
            let mut sort_idx = match self.query.sort {
                SortBy::Recent => 0,
                SortBy::Oldest => 1,
                SortBy::Longest => 2,
                SortBy::Largest => 3,
            };
            choice(ui, "lib-sort", &mut sort_idx, &library::SORT_MODES);
            self.query.sort = match sort_idx {
                1 => SortBy::Oldest,
                2 => SortBy::Longest,
                3 => SortBy::Largest,
                _ => SortBy::Recent,
            };
            if kit::pill(ui, "★ Favoris", if self.query.favorites_only { ACCENT() } else { FIELD() }, if self.query.favorites_only { kit::ON_AMBER() } else { INK_STRONG() }).clicked() {
                self.query.favorites_only = !self.query.favorites_only;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if kit::secondary(ui, "Ouvrir le dossier").clicked() {
                    open_path(&self.s.output());
                }
            });
        });
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            if kit::pill(ui, "Tous", if self.query.game.is_none() { ACCENT() } else { FIELD() }, if self.query.game.is_none() { kit::ON_AMBER() } else { INK_STRONG() }).clicked() {
                self.query.game = None;
            }
            for g in &games {
                let on = self.query.game.as_ref() == Some(g);
                if kit::pill(ui, g, if on { ACCENT() } else { FIELD() }, if on { kit::ON_AMBER() } else { INK_STRONG() }).clicked() {
                    self.query.game = Some(g.clone());
                }
            }
        });
        ui.add_space(16.0);

        let now_secs = library::now_unix_secs();
        let list: Vec<Item> = library::filter_and_sort(&self.items, &self.query, now_secs).into_iter().cloned().collect();
        if list.is_empty() {
            card(ui, |ui| {
                ui.label(RichText::new(if self.items.is_empty() { "Pas encore de clip." } else { "Aucun clip ne correspond aux filtres." }).font(semibold(18.0)).color(INK_STRONG()));
                ui.label(RichText::new(format!("Lance un jeu, ou appuie sur {} pendant une partie.", self.s.hotkeys.short)).color(MUTED()));
            });
            return;
        }

        if self.query.sort == SortBy::Recent {
            let mut idx = 0;
            while idx < list.len() {
                let bucket = library::date_bucket(list[idx].meta.created, now_secs);
                let start = idx;
                while idx < list.len() && library::date_bucket(list[idx].meta.created, now_secs) == bucket {
                    idx += 1;
                }
                section(ui, bucket);
                self.grid(ui, &list[start..idx]);
            }
        } else {
            self.grid(ui, &list);
        }
    }

    fn thumb(&mut self, ctx: &egui::Context, item: &Item) -> Option<TextureHandle> {
        self.thumbs
            .entry(item.video.clone())
            .or_insert_with(|| {
                let img = image::open(item.thumb()).ok()?.to_rgba8();
                let size = [img.width() as usize, img.height() as usize];
                Some(ctx.load_texture(item.video.display().to_string(), egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()), egui::TextureOptions::LINEAR))
            })
            .clone()
    }

    fn grid(&mut self, ui: &mut Ui, list: &[Item]) {
        let w = 250.0;
        let cols = ((ui.available_width() + 14.0) / (w + 14.0)).floor().max(1.0) as usize;
        let mut action: Option<(Item, &str)> = None;
        for chunk in list.chunks(cols) {
            ui.horizontal(|ui| {
                for item in chunk {
                    let tex = self.thumb(ui.ctx(), item);
                    Frame::new().fill(CARD_BG()).corner_radius(CornerRadius::same(14)).show(ui, |ui| {
                        ui.set_width(w);
                        ui.spacing_mut().item_spacing.y = 4.0;
                        let (r, resp) = ui.allocate_exact_size(vec2(w, w * 9.0 / 16.0), Sense::click());
                        let cr = CornerRadius { nw: 14, ne: 14, sw: 0, se: 0 };
                        match &tex {
                            Some(t) => {
                                ui.painter().add(egui::epaint::RectShape::filled(r, cr, Color32::WHITE).with_texture(t.id(), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))));
                            }
                            None => {
                                ui.painter().rect_filled(r, cr, WELL());
                            }
                        }
                        if resp.hovered() {
                            ui.painter().rect_filled(r, cr, Color32::from_black_alpha(90));
                            ui.painter().circle_filled(r.center(), 24.0, ACCENT());
                            pro::lucide(ui.painter(), Rect::from_center_size(r.center() + vec2(2.0, 0.0), Vec2::splat(22.0)), "play", kit::ON_AMBER());
                        }
                        if item.meta.favorite {
                            let badge = Rect::from_center_size(r.right_top() + vec2(-18.0, 18.0), Vec2::splat(24.0));
                            ui.painter().rect_filled(badge, CornerRadius::same(12), Color32::from_black_alpha(160));
                            pro::lucide(ui.painter(), badge.shrink(5.0), "star", ACCENT());
                        }
                        if !item.meta.event.is_empty() {
                            let g = ui.painter().layout_no_wrap(item.meta.event.clone(), semibold(11.0), kit::ON_AMBER());
                            let b = Rect::from_min_size(r.left_bottom() + vec2(8.0, -26.0), g.size() + vec2(12.0, 6.0));
                            ui.painter().rect_filled(b, CornerRadius::same(5), ACCENT());
                            ui.painter().galley(b.min + vec2(6.0, 3.0), g, kit::ON_AMBER());
                        }
                        let dur = format!("{}:{:02}", item.meta.duration as u32 / 60, item.meta.duration as u32 % 60);
                        let dg = ui.painter().layout_no_wrap(dur, egui::FontId::monospace(11.0), INK_STRONG());
                        let db = Rect::from_min_size(r.right_bottom() + vec2(-dg.size().x - 20.0, -26.0), dg.size() + vec2(12.0, 6.0));
                        ui.painter().rect_filled(db, CornerRadius::same(5), Color32::from_black_alpha(170));
                        ui.painter().galley(db.min + vec2(6.0, 3.0), dg, INK_STRONG());
                        if resp.clicked() {
                            action = Some((item.clone(), "edit"));
                        }
                        Frame::new().inner_margin(Margin { left: 12, right: 12, top: 8, bottom: 12 }).show(ui, |ui| {
                            ui.add(egui::Label::new(RichText::new(item.title()).font(semibold(13.5)).color(INK_STRONG())).truncate());
                            let gname = if item.meta.game.is_empty() { "Clip" } else { &item.meta.game };
                            let gcol = GAMES.iter().find(|g| g.name.eq_ignore_ascii_case(gname)).map_or([160, 175, 195], |g| g.color);
                            let tracks_info = if item.meta.tracks.is_empty() { String::new() } else { format!(" · {}", item.meta.tracks.join("/")) };
                            ui.horizontal(|ui| {
                                self.draw_game_icon(ui, gname, gname, gcol, 18.0, 4);
                                ui.add(egui::Label::new(RichText::new(format!("{} · {} Mo{}", gname, item.size >> 20, tracks_info)).size(11.5).color(MUTED())).truncate());
                            });
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                if kit::icon_button(ui, 26.0, item.meta.favorite, if item.meta.favorite { "Retirer des favoris" } else { "Ajouter aux favoris" }, |p, r, c| pro::lucide(p, r, "star", if item.meta.favorite { ACCENT() } else { c })).clicked() {
                                    action = Some((item.clone(), "fav"));
                                }
                                for (icon, tip, act) in [
                                    ("sliders", "Rogner et mixer", "edit"),
                                    ("external-link", "Lire dans le lecteur", "play"),
                                    ("folder-open", "Afficher dans le dossier", "show"),
                                    ("scissors", "Monter dans Cut", "cut"),
                                    (if item.meta.share_url.is_some() { "link" } else { "cloud-upload" }, if item.meta.share_url.is_some() { "Copier le lien" } else { "Envoyer sur le cloud" }, "cloud"),
                                    ("trash-2", "Supprimer", "delete"),
                                ] {
                                    if kit::icon_button(ui, 26.0, false, tip, |p, r, c| pro::lucide(p, r, icon, c)).clicked() {
                                        action = Some((item.clone(), act));
                                    }
                                }
                            });
                        });
                    });
                }
            });
            ui.add_space(14.0);
        }
        if let Some((item, act)) = action {
            match act {
                "edit" => self.open_editor(ui.ctx(), item),
                "fav" => self.toggle_favorite(&item),
                "play" => open_path(&item.video),
                "show" => show_in_folder(&item.video),
                "cut" => studio_ui::handoff::send(ui.ctx(), "cut", &item.video),
                "cloud" => match &item.meta.share_url {
                    Some(url) => {
                        ui.ctx().copy_text(url.clone());
                        self.notify("Lien copié");
                    }
                    None if !self.s.cloud.enabled || self.s.cloud.key.is_empty() => {
                        self.page = Page::Cloud;
                        self.notify("Connecte d'abord l'app au cloud");
                    }
                    None => {
                        ipc::send(&Command::Upload(item.video.display().to_string()));
                        self.notify("Envoi ajouté à la file : il part dès que tu ne joues plus");
                    }
                },
                "delete"
                    if library::delete(&item).is_ok() => {
                        self.thumbs.remove(&item.video);
                        self.rescan();
                        self.notify("Clip supprimé");
                    }
                _ => {}
            }
        }
    }

    fn editor_view(&mut self, ui: &mut Ui) {
        let Some(mut ed) = self.editor.take() else {
            self.page = Page::Library;
            return;
        };

        let ctx = ui.ctx().clone();
        while let Ok(msg) = ed.rx.try_recv() {
            match msg {
                EditorMsg::Tracks(p, names) if p == ed.item.video => {
                    if !names.is_empty() {
                        ed.tracks = source_tracks(names, &ed.tracks);
                    }
                }
                EditorMsg::Strip(p, paths) if p == ed.item.video => {
                    ed.strip.clear();
                    for (k, path) in paths.into_iter().enumerate() {
                        if let Ok(img) = image::open(&path) {
                            let rgba = img.to_rgba8();
                            let sz = [rgba.width() as usize, rgba.height() as usize];
                            ed.strip.push(ctx.load_texture(format!("strip-{}-{}", p.display(), k), egui::ColorImage::from_rgba_unmultiplied(sz, rgba.as_raw()), egui::TextureOptions::LINEAR));
                        }
                    }
                }
                EditorMsg::Preview(p, at, path) if p == ed.item.video => {
                    if let Ok(img) = image::open(&path) {
                        let rgba = img.to_rgba8();
                        let sz = [rgba.width() as usize, rgba.height() as usize];
                        ed.preview_tex = Some(ctx.load_texture(format!("prev-{}-{at:.2}", p.display()), egui::ColorImage::from_rgba_unmultiplied(sz, rgba.as_raw()), egui::TextureOptions::LINEAR));
                        ed.preview_at = at;
                    }
                }
                EditorMsg::Exported(res, replaced) => {
                    ed.busy_export = false;
                    match res {
                        Ok(out_path) => {
                            self.thumbs.remove(&out_path);
                            self.rescan();
                            self.notify(if replaced { "Clip mis à jour" } else { "Copie enregistrée dans tes clips" });
                            if let Some(updated) = self.items.iter().find(|i| i.video == out_path).cloned() {
                                ed = EditorState::open(updated, &ctx);
                            }
                        }
                        Err(e) => self.notify(e),
                    }
                }
                EditorMsg::Shared(res, target) => {
                    ed.busy_export = false;
                    match (res, target) {
                        (Ok(p), ShareTarget::Discord) => match copy_file_to_clipboard(&p) {
                            Ok(()) => {
                                let mb = std::fs::metadata(&p).map_or(0.0, |m| m.len() as f32 / 1_048_576.0);
                                self.notify(format!("Copié ({mb:.1} Mo) : colle-le dans Discord avec Ctrl+V"));
                            }
                            Err(e) => self.notify(e),
                        },
                        (Ok(p), t) => {
                            // Pas d'API publique d'envoi sans validation de l'app par TikTok/Google :
                            // on ouvre leur page d'envoi et le fichier prêt à glisser dedans.
                            let _ = copy_file_to_clipboard(&p);
                            show_in_folder(&p);
                            if t == ShareTarget::TikTok {
                                open_url("https://www.tiktok.com/tiktokstudio/upload");
                                self.notify("Vidéo 9:16 prête, sans filigrane : glisse-la dans TikTok");
                            } else {
                                open_url("https://www.youtube.com/upload");
                                self.notify("Vidéo prête, sans filigrane : glisse-la dans YouTube");
                            }
                        }
                        (Err(e), _) => self.notify(e),
                    }
                }
                _ => {}
            }
        }

        let dur = ed.item.meta.duration.max(1.0);
        if ed.playing {
            if let Some(pl) = &mut ed.player {
                ed.playhead = pl.pos();
                if let Some(rgba) = pl.frame() {
                    let img = egui::ColorImage::from_rgba_unmultiplied(pl.size, &rgba);
                    match &mut ed.video_tex {
                        Some(t) if t.size() == pl.size => t.set(img, egui::TextureOptions::LINEAR),
                        _ => ed.video_tex = Some(ctx.load_texture("lecture", img, egui::TextureOptions::LINEAR)),
                    }
                }
            } else {
                ed.playhead += ed.last_tick.elapsed().as_secs_f32().min(0.2);
            }
            if ed.playhead >= ed.end_secs {
                ed.playhead = ed.start_secs;
                ed.player = None;
            }
        }
        ed.last_tick = Instant::now();

        let mut scrub_dirty = false;
        let mut back = false;
        let mut do_fav = false;
        let mut do_save_title = false;
        let mut do_export: Option<bool> = None;
        let mut do_share: Option<ShareTarget> = None;

        // Barre supérieure de l'éditeur
        ui.horizontal(|ui| {
            if kit::secondary_icon(ui, "Clips", |p, r, c| pro::lucide(p, r, "arrow-left", c)).clicked() {
                back = true;
            }
            ui.add_space(6.0);
            let title_resp = ui.add(egui::TextEdit::singleline(&mut ed.title).desired_width(320.0).font(semibold(15.0)));
            if (title_resp.lost_focus() || (title_resp.has_focus() && ui.input(|i| i.key_pressed(Key::Enter)))) && ed.title.trim() != ed.item.title() {
                do_save_title = true;
            }
            if !title_resp.has_focus() && !ctx.egui_wants_keyboard_input() {
                if ui.input(|i| i.key_pressed(Key::Space)) {
                    ed.playing = !ed.playing;
                    ed.last_tick = Instant::now();
                    if !ed.playing {
                        scrub_dirty = true;
                    }
                }
                if ui.input(|i| i.key_pressed(Key::ArrowLeft)) {
                    ed.playhead = (ed.playhead - 1.0).max(0.0);
                    scrub_dirty = true;
                }
                if ui.input(|i| i.key_pressed(Key::ArrowRight)) {
                    ed.playhead = (ed.playhead + 1.0).min(dur);
                    scrub_dirty = true;
                }
                if ui.input(|i| i.key_pressed(Key::I)) {
                    ed.start_secs = ed.playhead.min(ed.end_secs - 0.5).max(0.0);
                }
                if ui.input(|i| i.key_pressed(Key::O)) {
                    ed.end_secs = ed.playhead.max(ed.start_secs + 0.5).min(dur);
                }
            }
            if !ed.item.meta.game.is_empty() {
                let gcol = GAMES.iter().find(|g| g.name.eq_ignore_ascii_case(&ed.item.meta.game)).map_or([160, 175, 195], |g| g.color);
                self.draw_game_icon(ui, &ed.item.meta.game, &ed.item.meta.game, gcol, 22.0, 5);
                kit::chip(ui, &ed.item.meta.game);
            }
            if !ed.item.meta.event.is_empty() {
                kit::pill(ui, &ed.item.meta.event, ACCENT(), Color32::BLACK);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if kit::secondary(ui, "Monter dans Cut").clicked() {
                    studio_ui::handoff::send(&ctx, "cut", &ed.item.video);
                }
                if kit::secondary(ui, "Lecteur").clicked() {
                    open_path(&ed.item.video);
                }
                if kit::icon_button(ui, 26.0, ed.item.meta.favorite, "Favori", |p, r, c| pro::lucide(p, r, "star", if ed.item.meta.favorite { ACCENT() } else { c })).clicked() {
                    do_fav = true;
                }
            });
        });
        ui.add_space(12.0);

        let total_w = ui.available_width();
        let inspector_w = 290.0f32.min(total_w * 0.34);
        let main_w = (total_w - inspector_w - 16.0).max(320.0);

        ui.horizontal_top(|ui| {
            // Colonne vidéo + timeline
            ui.vertical(|ui| {
                ui.set_width(main_w);
                let prev_h = (main_w * 9.0 / 16.0).min(460.0);
                let (vr, _) = ui.allocate_exact_size(vec2(main_w, prev_h), Sense::hover());
                ui.painter().rect_filled(vr, CornerRadius::same(10), Color32::BLACK);

                let frame_tex = if ed.playing && ed.video_tex.is_some() {
                    ed.video_tex.as_ref()
                } else if ed.playing && !ed.strip.is_empty() {
                    let idx = ((ed.playhead / dur) * (ed.strip.len() as f32)).floor().clamp(0.0, (ed.strip.len() - 1) as f32) as usize;
                    Some(&ed.strip[idx])
                } else {
                    ed.preview_tex.as_ref().or_else(|| {
                        if !ed.strip.is_empty() {
                            let idx = ((ed.playhead / dur) * (ed.strip.len() as f32)).floor().clamp(0.0, (ed.strip.len() - 1) as f32) as usize;
                            Some(&ed.strip[idx])
                        } else {
                            None
                        }
                    })
                };
                if let Some(t) = frame_tex {
                    let t_sz = t.size_vec2();
                    let scale = (vr.width() / t_sz.x.max(1.0)).min(vr.height() / t_sz.y.max(1.0));
                    let drawn = Rect::from_center_size(vr.center(), t_sz * scale);
                    ui.painter().image(t.id(), drawn, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    // Guide de recadrage 9:16 ou 1:1
                    let ratio = match ed.crop {
                        CropMode::Original => None,
                        CropMode::Portrait9x16 => Some(9.0 / 16.0),
                        CropMode::Square1x1 => Some(1.0),
                    };
                    if let Some(r) = ratio {
                        let cw = (drawn.height() * r).min(drawn.width());
                        let crop_rect = Rect::from_center_size(drawn.center(), vec2(cw, drawn.height()));
                        ui.painter().rect_stroke(crop_rect, CornerRadius::ZERO, Stroke::new(2.0, ACCENT()), StrokeKind::Inside);
                    }
                } else if let Some(t) = self.thumb(&ctx, &ed.item) {
                    ui.painter().image(t.id(), vr, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }

                ui.add_space(10.0);
                // Contrôles de lecture
                ui.horizontal(|ui| {
                    let play_icon = if ed.playing { "pause" } else { "play" };
                    if kit::primary_icon(ui, if ed.playing { "Pause" } else { "Lire" }, |p, r, c| pro::lucide(p, r, play_icon, c)).clicked() {
                        ed.playing = !ed.playing;
                        ed.last_tick = Instant::now();
                        if !ed.playing {
                            scrub_dirty = true;
                        }
                    }
                    if kit::secondary(ui, "−5 s").clicked() {
                        ed.playhead = (ed.playhead - 5.0).max(0.0);
                        scrub_dirty = true;
                    }
                    if kit::secondary(ui, "+5 s").clicked() {
                        ed.playhead = (ed.playhead + 5.0).min(dur);
                        scrub_dirty = true;
                    }
                    ui.label(RichText::new(format!("{} / {}", fmt_time(ed.playhead), fmt_time(dur))).monospace().color(INK_STRONG()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        kit::chip(ui, &format!("Sélection : {}", fmt_time((ed.end_secs - ed.start_secs).max(0.0))));
                    });
                });

                ui.add_space(10.0);
                // Pellicule façon Discord : poignées de début et de fin, tête de lecture.
                let (tr, tresp) = ui.allocate_exact_size(vec2(main_w, 64.0), Sense::click_and_drag());
                let painter = ui.painter();
                painter.rect_filled(tr, CornerRadius::same(8), WELL());
                if !ed.strip.is_empty() {
                    let cell_w = tr.width() / ed.strip.len() as f32;
                    for (k, tex) in ed.strip.iter().enumerate() {
                        let cr = Rect::from_min_size(pos2(tr.left() + k as f32 * cell_w, tr.top()), vec2(cell_w, tr.height()));
                        painter.image(tex.id(), cr, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    }
                }
                let x_for = |t: f32| tr.left() + (t / dur).clamp(0.0, 1.0) * tr.width();
                let t_for = |x: f32| ((x - tr.left()) / tr.width()).clamp(0.0, 1.0) * dur;
                let sx = x_for(ed.start_secs);
                let ex = x_for(ed.end_secs);
                painter.rect_filled(Rect::from_min_max(tr.min, pos2(sx, tr.bottom())), CornerRadius::ZERO, Color32::from_black_alpha(175));
                painter.rect_filled(Rect::from_min_max(pos2(ex, tr.top()), tr.max), CornerRadius::ZERO, Color32::from_black_alpha(175));
                let sel = Rect::from_min_max(pos2(sx, tr.top()), pos2(ex, tr.bottom()));
                painter.rect_stroke(sel, CornerRadius::same(6), Stroke::new(3.0, ACCENT()), StrokeKind::Inside);
                for (hx, left) in [(sx, true), (ex, false)] {
                    let hr = Rect::from_min_max(pos2(if left { hx } else { hx - 12.0 }, tr.top()), pos2(if left { hx + 12.0 } else { hx }, tr.bottom()));
                    let radius = if left { CornerRadius { nw: 6, sw: 6, ne: 0, se: 0 } } else { CornerRadius { nw: 0, sw: 0, ne: 6, se: 6 } };
                    painter.rect_filled(hr, radius, ACCENT());
                    for dy in [-6.0, 0.0, 6.0] {
                        painter.line_segment([pos2(hr.center().x - 2.5, hr.center().y + dy), pos2(hr.center().x + 2.5, hr.center().y + dy)], Stroke::new(1.5, kit::ON_AMBER()));
                    }
                }
                for (mt, _) in &ed.item.meta.marks {
                    let mx = x_for(*mt);
                    painter.circle_filled(pos2(mx, tr.bottom() - 6.0), 3.5, ACCENT());
                }
                let px = x_for(ed.playhead);
                painter.line_segment([pos2(px, tr.top() - 4.0), pos2(px, tr.bottom() + 4.0)], Stroke::new(2.0, Color32::WHITE));
                painter.circle_filled(pos2(px, tr.top() - 4.0), 4.0, Color32::WHITE);

                if let Some(pos) = ui.input(|i| i.pointer.hover_pos()).filter(|p| tr.expand(4.0).contains(*p)) {
                    let near = |x: f32| (pos.x - x).abs() < 14.0;
                    if near(sx) || near(ex) || ed.drag.is_some_and(|d| d < 2) {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                    } else if let Some((_, label)) = ed.item.meta.marks.iter().find(|(t, _)| (pos.x - x_for(*t)).abs() < 6.0) {
                        tresp.clone().on_hover_text(label);
                    }
                }
                if tresp.drag_started()
                    && let Some(pos) = tresp.interact_pointer_pos()
                {
                    let (ds, de) = ((pos.x - sx).abs(), (pos.x - ex).abs());
                    ed.drag = Some(if ds < 14.0 && ds <= de { 0 } else if de < 14.0 { 1 } else { 2 });
                }
                if (tresp.clicked() || tresp.dragged())
                    && let Some(pos) = tresp.interact_pointer_pos()
                {
                    let t = t_for(pos.x);
                    match ed.drag {
                        Some(0) => {
                            ed.start_secs = t.min(ed.end_secs - 0.5).max(0.0);
                            ed.playhead = ed.start_secs;
                        }
                        Some(1) => {
                            ed.end_secs = t.max(ed.start_secs + 0.5).min(dur);
                            ed.playhead = ed.end_secs;
                        }
                        _ => ed.playhead = t,
                    }
                    ed.playing = false;
                    scrub_dirty = true;
                }
                if tresp.drag_stopped() {
                    ed.drag = None;
                }

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("Début {}", fmt_time(ed.start_secs))).monospace().color(MUTED()));
                    ui.add_space(10.0);
                    ui.label(RichText::new(format!("Fin {}", fmt_time(ed.end_secs))).monospace().color(MUTED()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if (ed.start_secs > 0.01 || ed.end_secs < dur - 0.01) && kit::ghost(ui, "Tout garder").clicked() {
                            ed.start_secs = 0.0;
                            ed.end_secs = dur;
                        }
                        ui.label(RichText::new("tire les poignées, ou I et O à la tête de lecture").size(11.5).color(FAINT()));
                    });
                });
                if !ed.item.meta.marks.is_empty() {
                    ui.add_space(10.0);
                    ui.label(RichText::new("Moments").size(12.0).color(MUTED()));
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        for (t, label) in &ed.item.meta.marks {
                            let here = (ed.playhead - (t - 3.0).max(0.0)).abs() < 0.5;
                            let (fill, ink) = if here { (ACCENT(), kit::ON_AMBER()) } else { (FIELD(), INK_STRONG()) };
                            if kit::pill(ui, &format!("{}  {label}", fmt_time(*t)), fill, ink).on_hover_text("Aller 3 s avant ce moment").clicked() {
                                ed.playhead = (t - 3.0).max(0.0);
                                ed.playing = false;
                                scrub_dirty = true;
                            }
                        }
                    });
                }
            });

            ui.add_space(16.0);

            // Panneau inspecteur à droite
            ui.vertical(|ui| {
                ui.set_width(inspector_w);
                card(ui, |ui| {
                    section(ui, "Infos");
                    ui.label(RichText::new(format!("{} · {} × {} · {} Mo", if ed.item.meta.game.is_empty() { "Clip" } else { &ed.item.meta.game }, ed.item.meta.width, ed.item.meta.height, ed.item.size >> 20)).size(12.0).color(MUTED()));
                });

                card(ui, |ui| {
                    section(ui, "Recadrage");
                    let mut crop_idx = match ed.crop {
                        CropMode::Original => 0,
                        CropMode::Portrait9x16 => 1,
                        CropMode::Square1x1 => 2,
                    };
                    for (k, label) in editor::CROP_MODES.iter().enumerate() {
                        if ui.radio(crop_idx == k, *label).clicked() {
                            crop_idx = k;
                        }
                    }
                    ed.crop = match crop_idx {
                        1 => CropMode::Portrait9x16,
                        2 => CropMode::Square1x1,
                        _ => CropMode::Original,
                    };
                });

                card(ui, |ui| {
                    section(ui, "Pistes audio");
                    if ed.tracks.is_empty() {
                        ui.label(RichText::new("Aucune piste audio détectée").size(12.0).color(FAINT()));
                    } else {
                        for t in &mut ed.tracks {
                            ui.horizontal(|ui| {
                                let icon = if t.muted || t.volume < 0.01 { "volume-x" } else { "volume-2" };
                                if kit::icon_button(ui, 24.0, t.muted, "Couper le son", |p, r, c| pro::lucide(p, r, icon, c)).clicked() {
                                    t.muted = !t.muted;
                                }
                                ui.label(RichText::new(&t.name).color(if t.muted { FAINT() } else { INK() }));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let mut pct = (t.volume * 100.0).round() as u32;
                                    if ui.add_enabled(!t.muted, egui::Slider::new(&mut pct, 0..=200).suffix(" %")).changed() {
                                        t.volume = pct as f32 / 100.0;
                                    }
                                });
                            });
                            ui.add_space(4.0);
                        }
                        if ed.tracks.len() >= 2 {
                            ui.add_space(4.0);
                            ui.checkbox(&mut ed.mix_audio, "Fusionner l'audio (partage web)");
                        }
                    }
                });

                card(ui, |ui| {
                    section(ui, "Partager");
                    ui.add_enabled_ui(!ed.busy_export, |ui| {
                        if kit::primary_icon(ui, if ed.busy_export { "Préparation…" } else { "Copier pour Discord" }, |p, r, c| pro::lucide(p, r, "clipboard-copy", c))
                            .on_hover_text("La sélection en 720p, moins de 10 Mo, son mélangé : colle-la dans Discord avec Ctrl+V.")
                            .clicked()
                        {
                            do_share = Some(ShareTarget::Discord);
                        }
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if kit::secondary(ui, "TikTok").on_hover_text("Vertical 9:16 en 1080×1920, son mélangé, sans filigrane. Ouvre TikTok Studio.").clicked() {
                                do_share = Some(ShareTarget::TikTok);
                            }
                            if kit::secondary(ui, "YouTube").on_hover_text("Qualité d'origine, son mélangé, sans filigrane. En 9:16 et moins de 3 min, YouTube en fait un Short.").clicked() {
                                do_share = Some(ShareTarget::YouTube);
                            }
                        });
                        ui.add_space(6.0);
                        if kit::secondary(ui, "Enregistrer une copie").clicked() {
                            do_export = Some(false);
                        }
                        ui.add_space(6.0);
                        if kit::secondary(ui, "Remplacer l'original").clicked() {
                            do_export = Some(true);
                        }
                        ui.add_space(6.0);
                        if kit::ghost(ui, if ed.item.meta.share_url.is_some() { "Copier le lien cloud" } else { "Envoyer sur le cloud" }).clicked() {
                            match &ed.item.meta.share_url {
                                Some(u) => {
                                    ctx.copy_text(u.clone());
                                    self.notify("Lien copié");
                                }
                                None if !self.s.cloud.enabled || self.s.cloud.key.is_empty() => {
                                    self.notify("Connecte d'abord l'app au cloud");
                                }
                                None => {
                                    ipc::send(&Command::Upload(ed.item.video.display().to_string()));
                                    self.notify("Envoi ajouté à la file");
                                }
                            }
                        }
                    });
                });
            });
        });

        // Mise à jour différée de l'aperçu haute résolution
        if scrub_dirty && ed.playing {
            ed.player = None;
        }
        if !ed.playing {
            ed.player = None;
            ed.video_tex = None;
        } else if ed.player.is_some() && ed.played_tracks != ed.tracks {
            ed.player = None;
        }
        if ed.playing
            && ed.player.is_none()
            && let Some(ff) = ffmpeg::locate()
        {
            if ed.playhead < ed.start_secs || ed.playhead >= ed.end_secs - 0.1 {
                ed.playhead = ed.start_secs;
            }
            let src = [ed.item.meta.width, ed.item.meta.height];
            match crate::player::Player::start(&ff, &ed.item.video, ed.playhead, ed.end_secs, src, &ed.tracks) {
                Ok(p) => ed.player = Some(p),
                Err(e) => {
                    ed.playing = false;
                    self.notify(e);
                }
            }
            ed.played_tracks = ed.tracks.clone();
        }
        if scrub_dirty && !ed.playing {
            ed.last_scrub_req = Some((ed.playhead, Instant::now()));
        }
        if let Some((target_t, asked_at)) = ed.last_scrub_req
            && asked_at.elapsed() >= Duration::from_millis(120)
            && (target_t - ed.preview_at).abs() > 0.15
            && let Some(ff) = ffmpeg::locate()
        {
            ed.last_scrub_req = None;
            let (tx, v, c) = (ed.tx.clone(), ed.item.video.clone(), ctx.clone());
            std::thread::spawn(move || {
                if let Some(p) = editor::extract_frame(&ff, &v, target_t) {
                    let _ = tx.send(EditorMsg::Preview(v, target_t, p));
                    c.request_repaint();
                }
            });
        }

        if do_save_title {
            let mut m = ed.item.meta.clone();
            m.title = if ed.title.trim().is_empty() { None } else { Some(ed.title.trim().to_string()) };
            if library::write_meta(&ed.item.video, &m).is_ok() {
                ed.item.meta = m;
                self.rescan();
                self.notify("Titre mis à jour");
            }
        }

        if let Some(replace) = do_export {
            if let Some(ff) = ffmpeg::locate() {
                ed.busy_export = true;
                let out_path = if replace {
                    ed.item.video.clone()
                } else {
                    let parent = ed.item.video.parent().unwrap_or_else(|| Path::new("."));
                    let stem = ed.item.video.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Clip".into());
                    let mut cand = parent.join(format!("{stem} (édité).mp4"));
                    for n in 2.. {
                        if !cand.exists() {
                            break;
                        }
                        cand = parent.join(format!("{stem} (édité {n}).mp4"));
                    }
                    cand
                };
                let params = ExportParams {
                    input: ed.item.video.clone(),
                    output: out_path,
                    start_secs: ed.start_secs,
                    end_secs: ed.end_secs,
                    crop: ed.crop,
                    tracks: ed.tracks.clone(),
                    mix_audio: ed.mix_audio,
                    title: ed.title.clone(),
                    max_mb: None,
                    scale_h: None,
                };
                let meta = ed.item.meta.clone();
                let (tx, c) = (ed.tx.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let res = editor::export_clip(&ff, &params, &meta, replace);
                    let _ = tx.send(EditorMsg::Exported(res, replace));
                    c.request_repaint();
                });
            } else {
                self.notify("FFmpeg introuvable");
            }
        }

        if let Some(target) = do_share {
            match ffmpeg::locate() {
                Some(ff) => {
                    ed.busy_export = true;
                    let dir = settings::dir().join("partage");
                    let _ = std::fs::remove_dir_all(&dir);
                    let _ = std::fs::create_dir_all(&dir);
                    let name = format!("{}.mp4", sanitize_file_name(&ed.title));
                    let params = ExportParams {
                        input: ed.item.video.clone(),
                        output: dir.join(name),
                        start_secs: ed.start_secs,
                        end_secs: ed.end_secs,
                        crop: if target == ShareTarget::TikTok { CropMode::Portrait9x16 } else { ed.crop },
                        tracks: ed.tracks.clone(),
                        mix_audio: true,
                        title: ed.title.clone(),
                        max_mb: (target == ShareTarget::Discord).then_some(10),
                        scale_h: (target == ShareTarget::TikTok).then_some(1920),
                    };
                    let meta = ed.item.meta.clone();
                    let (tx, c) = (ed.tx.clone(), ctx.clone());
                    std::thread::spawn(move || {
                        let _ = tx.send(EditorMsg::Shared(editor::export_clip(&ff, &params, &meta, false), target));
                        c.request_repaint();
                    });
                }
                None => self.notify("FFmpeg introuvable"),
            }
        }

        let fav_item = if do_fav { Some(ed.item.clone()) } else { None };
        if !back {
            self.editor = Some(ed);
        } else {
            self.page = Page::Library;
        }
        if let Some(item) = fav_item {
            self.toggle_favorite(&item);
        }
    }

    fn games(&mut self, ui: &mut Ui) {
        let installed_total = self.installed.known.len() + self.installed.extras.len();
        title(ui, "", "Jeux", &format!("{installed_total} jeux installés trouvés sur ton PC (Steam, Epic, Riot, Xbox…)."));
        card(ui, |ui| {
            let mut auto = self.s.auto_detect;
            row(ui, "Reconnaître tous les jeux", "Un jeu installé par une boutique et lancé en plein écran est enregistré, même s'il n'est pas dans la liste. En auto-clip, Clip apprend tout seul l'image qui revient à chaque action (kill, médaille…) et la clippe.", |ui| {
                toggle(ui, &mut auto);
            });
            self.s.auto_detect = auto;
        });
        let active_game = self.status().and_then(|s| s.game);

        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.game_search).hint_text("Rechercher un jeu…").desired_width(240.0));
            ui.add_space(8.0);
            kit::segmented(ui, &mut self.game_filter, &["Tous", "Installés", "Actifs", "Hors liste"]);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if kit::icon_button(ui, 30.0, false, "Actualiser les jeux installés", |p, r, c| pro::lucide(p, r, "refresh-cw", c)).clicked() {
                    self.game_rx = spawn_game_scan(ui.ctx().clone());
                    self.notify("Analyse des jeux du PC relancée");
                }
            });
        });
        ui.add_space(16.0);

        let needle = self.game_search.trim().to_ascii_lowercase();
        let show_known = self.game_filter != 3;
        let show_extras = true;

        if show_known {
            let matching: Vec<_> = GAMES
                .iter()
                .filter(|g| {
                    if !needle.is_empty() && !g.name.to_ascii_lowercase().contains(&needle) {
                        return false;
                    }
                    match self.game_filter {
                        1 => self.installed.known.contains_key(g.id),
                        2 => self.s.game(g.id).enabled,
                        _ => true,
                    }
                })
                .collect();

            let mut any_shown = false;
            for pair in matching.chunks(2) {
                any_shown = true;
                let cols_n = if pair.len() == 1 && self.expanded_game.as_deref() == Some(pair[0].id) { 1 } else { 2 };
                ui.columns(cols_n, |cols| {
                    for (ci, g) in pair.iter().enumerate() {
                        let col_ui = &mut cols[ci.min(cols_n - 1)];
                        let mut gs = self.s.game(g.id);
                        let inst_launcher = self.installed.known.get(g.id).map(|info| info.launcher);
                        let is_running = active_game.as_deref() == Some(g.name);
                        let expanded = self.expanded_game.as_deref() == Some(g.id);
                        let border = if is_running {
                            REC().gamma_multiply(0.7)
                        } else if expanded {
                            ACCENT().gamma_multiply(0.6)
                        } else {
                            Color32::TRANSPARENT
                        };

                        Frame::new().fill(CARD_BG()).stroke(Stroke::new(1.0, border)).corner_radius(CornerRadius::same(14)).inner_margin(Margin::same(16)).show(col_ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                self.draw_game_icon(ui, g.id, g.name, g.color, 44.0, 10);
                                ui.add_space(8.0);
                                ui.vertical(|ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(RichText::new(g.name).font(semibold(16.0)).color(INK_STRONG()));
                                        if is_running {
                                            kit::pill(ui, "En cours", REC(), Color32::WHITE);
                                        }
                                    });
                                    ui.horizontal_wrapped(|ui| {
                                        kit::chip(ui, g.source.label());
                                        if let Some(launcher) = inst_launcher {
                                            kit::pill(ui, launcher, kit::READY().gamma_multiply(0.16), kit::READY());
                                        }
                                    });
                                });
                            });
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                mode_picker(ui, &mut gs);
                                if gs.enabled {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let lbl = if expanded { "Masquer" } else { "Configurer" };
                                        if kit::ghost(ui, lbl).clicked() {
                                            self.expanded_game = if expanded { None } else { Some(g.id.to_string()) };
                                        }
                                    });
                                }
                            });

                            if gs.enabled && expanded {
                                ui.add_space(8.0);
                                ui.separator();
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    let mut custom_dur = gs.before_secs.is_some() || gs.after_secs.is_some();
                                    if ui.checkbox(&mut custom_dur, "Durée personnalisée").changed() {
                                        if custom_dur {
                                            gs.before_secs = Some(self.s.before_secs);
                                            gs.after_secs = Some(self.s.after_secs);
                                        } else {
                                            gs.before_secs = None;
                                            gs.after_secs = None;
                                        }
                                    }
                                    if custom_dur {
                                        let mut b = gs.before_secs.unwrap_or(self.s.before_secs);
                                        let mut a = gs.after_secs.unwrap_or(self.s.after_secs);
                                        ui.label(RichText::new("Avant").size(11.5).color(MUTED()));
                                        ui.add(egui::DragValue::new(&mut b).range(5..=120).suffix(" s"));
                                        ui.label(RichText::new("Après").size(11.5).color(MUTED()));
                                        ui.add(egui::DragValue::new(&mut a).range(0..=30).suffix(" s"));
                                        gs.before_secs = Some(b);
                                        gs.after_secs = Some(a);
                                    }
                                });
                                if gs.auto_clip {
                                    ui.add_space(8.0);
                                    ui.horizontal_wrapped(|ui| {
                                        for e in g.events {
                                            let mut on = gs.events.get(e.id).copied().unwrap_or(e.on);
                                            if ui.checkbox(&mut on, e.label).changed() {
                                                gs.events.insert(e.id.to_string(), on);
                                            }
                                            ui.add_space(6.0);
                                        }
                                    });
                                }
                                match g.source {
                                    Source::Screen => {
                                        ui.add_space(8.0);
                                        let calibrated = crate::detect::screen::template_path(g.id).exists();
                                        ui.label(
                                            RichText::new(if calibrated {
                                                format!("Bannière de kill reconnue. Pour la refaire, appuie sur {} pendant une bannière.", self.s.hotkeys.calibrate)
                                            } else {
                                                format!("Clip apprend la bannière de kill tout seul : après 3 kills, les suivants sont clippés. Pour aller plus vite, appuie sur {} pendant une bannière.", self.s.hotkeys.calibrate)
                                            })
                                            .size(11.5)
                                            .color(if calibrated { MUTED() } else { ACCENT() }),
                                        );
                                        ui.add_space(6.0);
                                        let mut roi = gs.roi.unwrap_or(g.roi);
                                        ui.horizontal_wrapped(|ui| {
                                            for (k, l) in ["X", "Y", "L", "H"].iter().enumerate() {
                                                ui.label(RichText::new(*l).size(11.0).color(MUTED()));
                                                ui.add(egui::DragValue::new(&mut roi[k]).range(0.0..=1.0).speed(0.002).fixed_decimals(3));
                                            }
                                        });
                                        if roi != g.roi || gs.roi.is_some() {
                                            gs.roi = Some(roi);
                                        }
                                        pro::option_slider(ui, "Seuil de détection", &mut gs.sensitivity, 0.5..=0.98, "", false);
                                    }
                                    Source::StatsApi => {
                                        ui.add_space(8.0);
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(RichText::new("Pseudo").color(MUTED()));
                                            ui.add(egui::TextEdit::singleline(&mut gs.player).hint_text("auto").desired_width(140.0));
                                            if kit::secondary(ui, "Activer API RL").clicked() {
                                                let msg = enable_rocket_league_api();
                                                self.notify(msg);
                                            }
                                        });
                                    }
                                    Source::Gsi => {
                                        ui.add_space(6.0);
                                        ui.label(RichText::new("Intégration GSI posée dans le dossier du jeu (relance le jeu une fois).").size(11.5).color(MUTED()));
                                    }
                                    Source::LiveClient => {}
                                }
                            }
                        });
                        col_ui.add_space(10.0);
                        if gs != self.s.game(g.id) {
                            self.s.games.insert(g.id.to_string(), gs);
                        }
                    }
                });
            }
            if !any_shown && self.game_filter != 0 {
                card(ui, |ui| {
                    ui.label(RichText::new("Aucun jeu intégré dans ce filtre.").color(MUTED()));
                });
            }
            ui.add_space(16.0);
        }

        if show_extras {
            let extras: Vec<_> = self
                .installed
                .extras
                .iter()
                .filter(|ex| needle.is_empty() || ex.name.to_ascii_lowercase().contains(&needle) || ex.exe_name.to_ascii_lowercase().contains(&needle))
                .filter(|ex| self.game_filter != 2 || self.s.game(&crate::games::extra_id(&ex.exe_name)).enabled)
                .cloned()
                .collect();
            if !extras.is_empty() {
                section(ui, &format!("Autres jeux de ce PC ({})", extras.len()));
                ui.label(RichText::new("Pas d'intégration officielle : en auto-clip, Clip repère tout seul l'image qui revient à chaque action.").size(12.0).color(MUTED()));
                ui.add_space(10.0);
                for pair in extras.chunks(2) {
                    ui.columns(2, |cols| {
                        for (ci, ex) in pair.iter().enumerate() {
                            let col_ui = &mut cols[ci];
                            let id = crate::games::extra_id(&ex.exe_name);
                            let mut gs = self.s.game(&id);
                            Frame::new()
                                .fill(CARD_BG())
                                .corner_radius(CornerRadius::same(14))
                                .inner_margin(Margin::same(14))
                                .show(col_ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        self.draw_game_icon(ui, &ex.key, &ex.name, [120, 140, 170], 40.0, 9);
                                        ui.add_space(8.0);
                                        ui.vertical(|ui| {
                                            ui.add(egui::Label::new(RichText::new(&ex.name).font(semibold(14.5)).color(INK_STRONG())).truncate());
                                            ui.horizontal(|ui| {
                                                kit::chip(ui, ex.launcher);
                                                ui.label(RichText::new(&ex.exe_name).size(11.0).color(FAINT()));
                                            });
                                        });
                                    });
                                    ui.add_space(10.0);
                                    mode_picker(ui, &mut gs);
                                });
                            col_ui.add_space(10.0);
                            if gs != self.s.game(&id) {
                                // Suivi même en fenêtré et sans la reconnaissance auto, sauf s'il est ignoré.
                                self.s.extra_games.retain(|x| !x.eq_ignore_ascii_case(&ex.exe_name));
                                if gs.enabled {
                                    self.s.extra_games.push(ex.exe_name.clone());
                                }
                                self.s.games.insert(id, gs);
                            }
                        }
                    });
                }
                ui.add_space(14.0);
            }
        }

        card(ui, |ui| {
            section(ui, "Ajouter un exécutable manuellement");
            ui.label(RichText::new("Ajoute n'importe quel programme, même une app qui n'est pas un jeu : Clip l'enregistre dès qu'il tourne.").size(12.0).color(MUTED()));
            ui.add_space(8.0);
            let mut remove = None;
            ui.horizontal_wrapped(|ui| {
                for (k, e) in self.s.extra_games.iter().enumerate() {
                    if kit::pill(ui, &format!("{e}  ×"), FIELD(), INK_STRONG()).clicked() {
                        remove = Some(k);
                    }
                }
            });
            if let Some(k) = remove {
                self.s.extra_games.remove(k);
            }
            if !self.s.extra_games.is_empty() {
                ui.add_space(8.0);
            }
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.new_game).hint_text("jeu.exe").desired_width(220.0));
                if kit::secondary(ui, "Ajouter").clicked()
                    && self.new_game.to_ascii_lowercase().ends_with(".exe")
                    && !self.s.extra_games.iter().any(|x| x.eq_ignore_ascii_case(&self.new_game))
                {
                    self.s.extra_games.push(std::mem::take(&mut self.new_game));
                }
                ui.menu_button("Fenêtre ouverte…", |ui| {
                    let open = crate::agent::win::open_window_exes();
                    if open.is_empty() {
                        ui.label("Aucune fenêtre trouvée");
                    }
                    for e in open {
                        let known = self.s.extra_games.iter().any(|x| x.eq_ignore_ascii_case(&e));
                        if ui.add_enabled(!known, egui::Button::new(&e)).clicked() {
                            self.s.extra_games.push(e);
                            ui.close();
                        }
                    }
                });
                if kit::ghost(ui, "Parcourir .exe…").clicked()
                    && let Some(p) = rfd::FileDialog::new().add_filter("Programme", &["exe"]).pick_file()
                    && let Some(n) = p.file_name()
                {
                    let name = n.to_string_lossy().into_owned();
                    if !self.s.extra_games.iter().any(|x| x.eq_ignore_ascii_case(&name)) {
                        self.s.extra_games.push(name);
                    }
                }
            });
        });
    }

    fn capture(&mut self, ui: &mut Ui) {
        title(ui, "", "Capture", "Capture et encodage passent par la carte graphique : le processeur et tes FPS restent au jeu.");
        let s = &mut self.s;
        card(ui, |ui| {
            section(ui, "Enregistrement");
            row(ui, "Quand enregistrer", "« Seulement en jeu » ne prend rien quand tu ne joues pas.", |ui| {
                let mut v = usize::from(s.record_mode);
                kit::segmented(ui, &mut v, &settings::RECORD_MODES);
                s.record_mode = v as u8;
            });
            row(ui, "Durée gardée en mémoire", &format!("≈ {} Mo de RAM en jeu", s.buffer_mb()), |ui| {
                ui.add(egui::Slider::new(&mut s.buffer_secs, 15..=300).suffix(" s"));
            });
            row(ui, "Auto-clip : avant l'action", "", |ui| {
                ui.add(egui::Slider::new(&mut s.before_secs, 5..=120).suffix(" s"));
            });
            row(ui, "Auto-clip : après l'action", "", |ui| {
                ui.add(egui::Slider::new(&mut s.after_secs, 0..=30).suffix(" s"));
            });
            row(ui, "Regrouper les actions proches", "Des kills à moins de cet écart finissent dans le même clip.", |ui| {
                ui.add(egui::Slider::new(&mut s.merge_secs, 0..=30).suffix(" s"));
            });
            row(ui, "Partie entière", "Garde aussi toute la partie, avec la liste des moments pour sauter de l'un à l'autre. Compte environ 1 Go par heure à 20 Mb/s.", |ui| {
                toggle(ui, &mut s.full_match);
            });
            row(ui, "Montage des meilleurs moments", "À la fin de la partie, ses clips sont mis bout à bout dans une seule vidéo, sans réencodage.", |ui| {
                toggle(ui, &mut s.montage);
            });
        });
        card(ui, |ui| {
            section(ui, "Image");
            row(ui, "Source", "« Fenêtre du jeu » capture le jeu même s'il est recouvert (FFmpeg 9.1).", |ui| {
                let mut v = usize::from(s.capture_mode);
                kit::segmented(ui, &mut v, &settings::CAPTURE_MODES);
                s.capture_mode = v as u8;
            });
            row(ui, "Définition", "La mise à l'échelle se fait sur le GPU (FFmpeg 8 et plus).", |ui| {
                let mut k = settings::RESOLUTIONS.iter().position(|r| r.1 == s.height).unwrap_or(0);
                let labels: Vec<&str> = settings::RESOLUTIONS.iter().map(|r| r.0).collect();
                choice(ui, "res", &mut k, &labels);
                s.height = settings::RESOLUTIONS[k].1;
            });
            row(ui, "Images par seconde", "", |ui| {
                let mut k = settings::FPS.iter().position(|f| *f == s.fps).unwrap_or(1);
                let labels: Vec<String> = settings::FPS.iter().map(|f| f.to_string()).collect();
                let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
                kit::segmented(ui, &mut k, &refs);
                s.fps = settings::FPS[k];
            });
            row(ui, "Format", "HEVC : même qualité pour moitié moins de place.", |ui| {
                let mut k = usize::from(s.codec);
                choice(ui, "codec", &mut k, &settings::CODECS);
                s.codec = k as u8;
            });
            row(ui, "Encodeur", "Automatique choisit celui de ta carte graphique.", |ui| {
                let mut k = usize::from(s.encoder);
                choice(ui, "enc", &mut k, &settings::ENCODERS);
                s.encoder = k as u8;
            });
            row(ui, "Débit", "Plus haut : plus net, plus lourd.", |ui| {
                ui.add(egui::Slider::new(&mut s.bitrate_mbps, 4..=80).suffix(" Mb/s"));
            });
            row(ui, "Écran", "0 = écran principal.", |ui| {
                ui.add(egui::DragValue::new(&mut s.monitor).range(0..=7));
            });
            row(ui, "Afficher le curseur", "", |ui| {
                toggle(ui, &mut s.capture_cursor);
            });
            row(ui, "Repli CPU (x264)", "Uniquement si aucun encodeur GPU (NVENC, AMF, Quick Sync) n'est disponible.", |ui| {
                toggle(ui, &mut s.software_fallback);
            });
        });
    }

    fn sound(&mut self, ui: &mut Ui) {
        title(ui, "", "Son", "Le jeu, ton chat vocal et ton micro sont enregistrés chacun à part : choisis ce qui part dans tes clips et à quel volume.");
        let st = self.status().unwrap_or_default();
        let live = st.state == "enregistre";
        let s = &mut self.s;

        source_card(ui, "gamepad-2", "Jeu", "Le son du jeu en cours, sans ton chat vocal.", &mut s.audio_game, &mut s.vol_game, live.then_some(st.game_level), |ui| {
            let mut v = usize::from(s.audio_whole_pc);
            ui.horizontal(|ui| {
                kit::segmented(ui, &mut v, &["Le jeu seul", "Tout le PC"]);
                ui.add_space(8.0);
                ui.label(RichText::new(if v == 1 { "Musique, navigateur et autres apps aussi, toujours sans le chat vocal." } else { "Rien d'autre que le jeu : pas de musique ni de notifications." }).size(11.5).color(FAINT()));
            });
            s.audio_whole_pc = v == 1;
        });

        source_card(ui, "headphones", "Discord et chat vocal", "Les voix de tes coéquipiers, sur leur propre piste.", &mut s.audio_discord, &mut s.vol_discord, live.then_some(st.discord_level), |ui| {
            ui.label(RichText::new("Applications écoutées").size(11.5).color(MUTED()));
            ui.add_space(4.0);
            let mut remove_chat = None;
            ui.horizontal_wrapped(|ui| {
                for (k, exe) in s.chat_apps.iter().enumerate() {
                    if kit::pill(ui, &format!("{exe}  ×"), FIELD(), INK_STRONG()).on_hover_text("Retirer").clicked() {
                        remove_chat = Some(k);
                    }
                }
                ui.add(egui::TextEdit::singleline(&mut self.new_chat_app).hint_text("autre appli.exe").desired_width(150.0));
                if kit::secondary(ui, "Ajouter").clicked()
                    && self.new_chat_app.to_ascii_lowercase().ends_with(".exe")
                    && !s.chat_apps.iter().any(|x| x.eq_ignore_ascii_case(&self.new_chat_app))
                {
                    s.chat_apps.push(std::mem::take(&mut self.new_chat_app));
                }
            });
            if let Some(k) = remove_chat {
                s.chat_apps.remove(k);
            }
        });

        let mics = &self.mics;
        let mut bind_ptt = false;
        let binding_ptt = self.binding == Some(6);
        source_card(ui, "mic", "Micro", "Ta voix, nettoyée en local avant d'être gardée.", &mut s.audio_mic, &mut s.vol_mic, live.then_some((st.mic_level * 1.4).min(1.0)), |ui| {
            row(ui, "Micro utilisé", "", |ui| {
                let current = mics.iter().find(|(id, _)| *id == s.mic_device).map_or("Micro par défaut de Windows", |(_, n)| n.as_str());
                egui::ComboBox::from_id_salt("micro").selected_text(current).width(260.0).truncate().show_ui(ui, |ui| {
                    ui.selectable_value(&mut s.mic_device, String::new(), "Micro par défaut de Windows");
                    for (id, name) in mics {
                        ui.selectable_value(&mut s.mic_device, id.clone(), name);
                    }
                });
            });
            row(ui, "Quand enregistrer", "", |ui| {
                let mut v = usize::from(s.mic_ptt);
                kit::segmented(ui, &mut v, &["Tout le temps", "Seulement en appuyant"]);
                s.mic_ptt = v == 1;
            });
            if s.mic_ptt {
                row(ui, "Touche pour parler", "Ta voix n'est gardée que pendant l'appui. Mets la même touche que dans Discord ou le jeu.", |ui| {
                    let text = if binding_ptt { "Appuie sur une touche…".to_string() } else { s.hotkeys.ptt.clone() };
                    if kit::secondary(ui, &text).clicked() {
                        bind_ptt = true;
                    }
                });
            }
            row(ui, "Couper le micro", "Coupe ou rouvre le micro à tout moment, même en partie.", |ui| {
                kit::kbd(ui, &s.hotkeys.mic_mute);
            });
            row(ui, "Suppression de bruit", "Coupe clavier, ventilateur et souffle (RNNoise, sur ton PC).", |ui| {
                toggle(ui, &mut s.mic_denoise);
            });
            row(ui, "Voix améliorée", "Garde ta voix au même volume, que tu chuchotes ou que tu cries.", |ui| {
                toggle(ui, &mut s.mic_enhance);
            });
            row(ui, "Seuil de silence", "Sous ce niveau le micro reste coupé (−80 dB = jamais).", |ui| {
                ui.add(egui::Slider::new(&mut s.mic_gate_db, -80.0..=-20.0).fixed_decimals(0).suffix(" dB"));
            });
            row(ui, "Gain", "", |ui| {
                ui.add(egui::Slider::new(&mut s.mic_gain_db, -12.0..=18.0).fixed_decimals(1).suffix(" dB"));
            });
        });

        card(ui, |ui| {
            row(ui, "Garder chaque son à part", "Le clip contient toujours un mélange, lu partout (Discord, lecteurs). Avec cette option, il garde aussi le jeu, les voix et le micro séparés pour les régler au montage.", |ui| {
                toggle(ui, &mut s.separate_tracks);
            });
        });
        if !live {
            ui.label(RichText::new("Les niveaux s'animent pendant que tu joues.").size(11.5).color(FAINT()));
        }
        if bind_ptt {
            self.binding = Some(6);
        }
        self.read_binding(ui);
    }

    /// Enregistre la combinaison appuyée pour le raccourci en cours de changement.
    fn read_binding(&mut self, ui: &mut Ui) {
        if let Some(k) = self.binding
            && let Some(combo) = ui.input(read_combo)
        {
            let h = &mut self.s.hotkeys;
            *[&mut h.short, &mut h.long, &mut h.marker, &mut h.calibrate, &mut h.screenshot, &mut h.mic_mute, &mut h.ptt][k] = combo;
            self.binding = None;
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.binding = None;
        }
    }

    fn hotkeys(&mut self, ui: &mut Ui) {
        title(ui, "", "Raccourcis", "Les raccourcis marchent partout, même en plein écran. Clique sur un raccourci puis appuie sur la nouvelle combinaison.");
        self.read_binding(ui);
        let binding = self.binding;
        let h = &mut self.s.hotkeys;
        let mut start = None;
        card(ui, |ui| {
            let rows: [(&str, &str, &String); 6] = [
                ("Clip court", "Garde les dernières secondes ci-dessous.", &h.short),
                ("Clip long", "", &h.long),
                ("Marquer le moment", "Ajoute un marqueur : un clip part comme pour un kill.", &h.marker),
                ("Calibrer la détection", "Pendant qu'une bannière de kill est affichée.", &h.calibrate),
                ("Capture d'écran", "Image en PNG, rangée dans le dossier Captures.", &h.screenshot),
                ("Couper le micro", "Coupe ou rouvre ta voix dans les clips.", &h.mic_mute),
            ];
            for (k, (label, hint, combo)) in rows.into_iter().enumerate() {
                row(ui, label, hint, |ui| {
                    let text = if binding == Some(k) { "Appuie sur une combinaison…".to_string() } else { combo.clone() };
                    if kit::secondary(ui, &text).clicked() {
                        start = Some(k);
                    }
                });
            }
            row(ui, "Durée du clip court", "", |ui| {
                ui.add(egui::Slider::new(&mut h.short_secs, 5..=120).suffix(" s"));
            });
            row(ui, "Durée du clip long", "", |ui| {
                ui.add(egui::Slider::new(&mut h.long_secs, 30..=300).suffix(" s"));
            });
        });
        if start.is_some() {
            self.binding = start;
        }
    }

    fn cloud(&mut self, ui: &mut Ui) {
        title(ui, "", "Cloud", "Optionnel : relie ce PC à ton compte et Clip envoie tes clips sur clip.ethone.dev après tes parties, jamais pendant. 2 Go gratuits.");
        let s = &mut self.s.cloud;
        let mut open_web = false;
        let mut connect = false;
        let mut test_server = false;
        let (probing, probe_res) = self.cloud_probe.lock().map(|g| g.clone()).unwrap_or((false, None));

        card(ui, |ui| {
            section(ui, "État du serveur");
            match &probe_res {
                Some((true, msg)) => {
                    ui.label(RichText::new(msg).color(kit::READY()));
                }
                Some((false, msg)) => {
                    ui.label(RichText::new(msg).color(ACCENT()));
                }
                None => {
                    ui.label(RichText::new("Clique « Se connecter » plus bas : ton navigateur s'ouvre, tu te connectes avec Discord et Clip se relie tout seul.").size(12.5).color(MUTED()));
                }
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(!probing, egui::Button::new(RichText::new(if probing { "Test en cours…" } else { "Tester le serveur" }).color(INK_STRONG())).fill(FIELD()).corner_radius(8)).clicked() {
                    test_server = true;
                }
                if kit::secondary(ui, "Ouvrir le portail web").on_hover_text(format!("{}/app", s.server.trim_end_matches('/'))).clicked() {
                    open_web = true;
                }
                if s.server != "https://clip.ethone.dev" && kit::ghost(ui, "URL par défaut").clicked() {
                    s.server = "https://clip.ethone.dev".into();
                }
            });
        });

        card(ui, |ui| {
            section(ui, "Synchronisation");
            if s.key.is_empty() {
                row(ui, "Relier ce PC à ton compte", "Connecte-toi dans ton navigateur : Clip récupère sa clé tout seul.", |ui| {
                    if kit::primary_icon(ui, "Se connecter", |p, r, c| pro::lucide(p, r, "log-in", c)).clicked() {
                        connect = true;
                    }
                });
            }
            row(ui, "Envoyer mes clips sur le cloud", "", |ui| {
                toggle(ui, &mut s.enabled);
            });
            row(ui, "Clé de ce PC", "Remplie par « Se connecter », ou à coller depuis clip.ethone.dev/app.", |ui| {
                ui.add(egui::TextEdit::singleline(&mut s.key).password(true).hint_text("ec_…").desired_width(260.0));
            });
            row(ui, "Quand envoyer", "", |ui| {
                let mut k = usize::from(s.upload);
                kit::segmented(ui, &mut k, &settings::UPLOAD_MODES);
                s.upload = k as u8;
            });
            row(ui, "Nouveaux clips publics", "Sinon privés : seul toi les vois.", |ui| {
                toggle(ui, &mut s.public_default);
            });
            row(ui, "Serveur", "Ton Worker Cloudflare (clip-site).", |ui| {
                ui.add(egui::TextEdit::singleline(&mut s.server).desired_width(260.0));
            });
        });

        if test_server {
            let url = format!("{}/app", self.s.cloud.server.trim_end_matches('/'));
            let state = self.cloud_probe.clone();
            if let Ok(mut g) = state.lock() {
                g.0 = true;
            }
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(3))).http_status_as_error(false).build().into();
                let res = match agent.get(&url).call() {
                    Ok(r) => (r.status().as_u16() < 500, format!("Serveur joignable (HTTP {}) : {url}", r.status().as_u16())),
                    Err(_) => (false, format!("Serveur inaccessible ou non déployé ({url}). Utilise le mode local ou déploie clip-site.")),
                };
                if let Ok(mut g) = state.lock() {
                    *g = (false, Some(res));
                }
                ctx.request_repaint();
            });
        }
        if connect {
            let pc: String = std::env::var("COMPUTERNAME").unwrap_or_default().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
            open_url(&format!("{}/app?connect={}", self.s.cloud.server.trim_end_matches('/'), if pc.is_empty() { "PC" } else { &pc }));
        }
        if open_web {
            open_url(&format!("{}/app", self.s.cloud.server.trim_end_matches('/')));
        }
    }

    fn general(&mut self, ui: &mut Ui) {
        title(ui, "", "Général", "Apparence, dossier des clips, noms de fichiers et démarrage avec Windows.");
        let s = &mut self.s;
        let mut pick = false;
        card(ui, |ui| {
            row(ui, "Thème", "Régie : bleu nuit et ambre. Néon : violet et cyan. Clair : pour les pièces lumineuses.", |ui| {
                let mut v = usize::from(s.theme);
                if kit::segmented(ui, &mut v, &settings::THEMES) {
                    s.theme = v as u8;
                }
            });
        });
        card(ui, |ui| {
            row(ui, "Dossier des clips", &s.output().display().to_string(), |ui| {
                ui.horizontal(|ui| {
                    if kit::ghost(ui, "Ouvrir").clicked() {
                        open_path(&s.output());
                    }
                    if kit::secondary(ui, "Changer…").clicked() {
                        pick = true;
                    }
                });
            });
            row(ui, "Réglages, logs & icônes", &settings::dir().display().to_string(), |ui| {
                if kit::ghost(ui, "Ouvrir le dossier").clicked() {
                    open_path(&settings::dir());
                }
            });
            row(ui, "Nom des fichiers", "{jeu} {date} {heure} {evenement}", |ui| {
                ui.add(egui::TextEdit::singleline(&mut s.name_pattern).desired_width(260.0));
            });
            row(ui, "Place maximale", "Au-delà, les clips les plus anciens partent. 0 = sans limite.", |ui| {
                ui.add(egui::Slider::new(&mut s.max_disk_gb, 0..=500).suffix(" Go"));
            });
            row(ui, "Bip quand un clip est enregistré", "", |ui| {
                toggle(ui, &mut s.sound);
            });
            row(ui, "Notification par-dessus le jeu", "Un petit encart en haut à droite, sans prendre la main sur le jeu. Invisible en plein écran exclusif.", |ui| {
                toggle(ui, &mut s.overlay);
            });
            row(ui, "Lancer avec Windows", "L'agent démarre discrètement, près de l'horloge.", |ui| {
                toggle(ui, &mut s.autostart);
            });
        });
        if pick && let Some(d) = rfd::FileDialog::new().set_directory(s.output()).pick_folder() {
            s.output_dir = Some(d);
            self.scanned = None;
        }
        card(ui, |ui| {
            section(ui, "Agent");
            ui.horizontal(|ui| {
                if kit::secondary(ui, "Redémarrer l'agent").clicked() {
                    ipc::send(&Command::Quit);
                    std::thread::sleep(Duration::from_millis(300));
                    start_agent();
                }
                if kit::ghost(ui, "Arrêter l'agent").clicked() {
                    ipc::send(&Command::Quit);
                }
            });
        });
    }
}

fn fmt_time(secs: f32) -> String {
    let total = secs.max(0.0);
    let mins = total as u32 / 60;
    let rem = total - (mins * 60) as f32;
    format!("{mins:02}:{rem:04.1}")
}

/// Une source de son : interrupteur, volume, niveau en direct, et ses réglages quand elle est active.
fn source_card(ui: &mut Ui, icon: &str, name: &str, hint: &str, on: &mut bool, vol: &mut f32, level: Option<f32>, extra: impl FnOnce(&mut Ui)) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
            let ink = if *on { ACCENT() } else { FAINT() };
            ui.painter().rect_filled(r, CornerRadius::same(10), if *on { ACCENT().gamma_multiply(0.14) } else { WELL() });
            pro::lucide(ui.painter(), Rect::from_center_size(r.center(), Vec2::splat(20.0)), icon, ink);
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(name).font(semibold(15.0)).color(if *on { INK_STRONG() } else { MUTED() }));
                ui.label(RichText::new(hint).size(12.0).color(MUTED()));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                toggle(ui, on);
                ui.add_space(16.0);
                ui.add_enabled_ui(*on, |ui| {
                    let mut pct = (*vol * 100.0).round() as u32;
                    if ui.add(egui::Slider::new(&mut pct, 0..=200).suffix(" %")).on_hover_text("Volume dans le clip").changed() {
                        *vol = pct as f32 / 100.0;
                    }
                    ui.add_space(12.0);
                    level_meter(ui, if *on { level } else { None });
                });
            });
        });
        if *on {
            ui.add_space(12.0);
            extra(ui);
        }
    });
}

/// Vu-mètre en segments : vert, puis ambre, puis rouge près de la saturation.
fn level_meter(ui: &mut Ui, level: Option<f32>) {
    let (r, _) = ui.allocate_exact_size(vec2(120.0, 14.0), Sense::hover());
    let lit = level.map_or(0, |l| (l.clamp(0.0, 1.0) * 16.0).round() as usize);
    let w = r.width() / 16.0;
    for k in 0..16 {
        let seg = Rect::from_min_size(pos2(r.left() + k as f32 * w, r.top()), vec2(w - 2.0, r.height()));
        let col = match k {
            0..=10 => kit::READY(),
            11..=13 => ACCENT(),
            _ => REC(),
        };
        ui.painter().rect_filled(seg, CornerRadius::same(2), if k < lit { col } else { WELL() });
    }
}

/// Combinaison pressée (« Ctrl+Alt+F9 »), pour l'affectation d'un raccourci.
fn read_combo(i: &egui::InputState) -> Option<String> {
    i.events.iter().find_map(|e| match e {
        egui::Event::Key { key, pressed: true, modifiers, .. } if *key != Key::Escape => {
            let mut parts = Vec::new();
            if modifiers.ctrl {
                parts.push("Ctrl".to_string());
            }
            if modifiers.alt {
                parts.push("Alt".to_string());
            }
            if modifiers.shift {
                parts.push("Shift".to_string());
            }
            parts.push(key.name().to_string());
            Some(parts.join("+"))
        }
        _ => None,
    })
}

/* ---------- Système ---------- */

fn shell(args: &[&str]) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("cmd").arg("/c").args(args).creation_flags(0x0800_0000).spawn();
}

pub fn open_path(p: &Path) {
    let _ = std::fs::create_dir_all(if p.extension().is_some() { p.parent().unwrap_or(p) } else { p });
    shell(&["start", "", &p.display().to_string()]);
}

fn open_url(url: &str) {
    shell(&["start", "", url]);
}

fn show_in_folder(p: &Path) {
    let _ = std::process::Command::new("explorer").arg(format!("/select,{}", p.display())).spawn();
}

/// Lance l'agent en arrière-plan s'il ne tourne pas.
pub fn start_agent() {
    use std::os::windows::process::CommandExt;
    if ipc::send(&Command::Status).is_some() {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        // DETACHED_PROCESS | CREATE_NO_WINDOW : l'agent survit à la fermeture de la fenêtre.
        let _ = std::process::Command::new(exe).arg("--agent").creation_flags(0x0000_0008 | 0x0800_0000).spawn();
    }
}

/// Lien ethone-clip://link?key=…&server=… ouvert depuis le site.
pub fn apply_link(url: &str) -> bool {
    let Some(q) = url.split_once('?').map(|x| x.1) else { return false };
    let mut s = Settings::load();
    let mut key = None;
    for (k, v) in q.split('&').filter_map(|kv| kv.split_once('=')) {
        let v = percent_decode(v);
        match k {
            "key" if v.starts_with("ec_") => key = Some(v),
            "server" if v.starts_with("https://") => s.cloud.server = v,
            _ => {}
        }
    }
    let Some(key) = key else { return false };
    s.cloud.key = key;
    s.cloud.enabled = true;
    let ok = s.save().is_ok();
    ipc::send(&Command::Reload);
    ok
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(if b[i] == b'+' { b' ' } else { b[i] });
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Met PacketSendRate à 30 dans DefaultStatsAPI.ini (installations Epic et Steam habituelles).
fn enable_rocket_league_api() -> String {
    let mut candidates = vec![PathBuf::from(r"C:\Program Files\Epic Games\rocketleague")];
    if let Some(steam) = win::steam_path() {
        for lib in crate::detect::gsi::steam_libraries(&steam) {
            candidates.push(lib.join("steamapps").join("common").join("rocketleague"));
        }
    }
    let Some(ini) = candidates.into_iter().map(|d| d.join("TAGame").join("Config").join("DefaultStatsAPI.ini")).find(|p| p.is_file()) else {
        return "Rocket League introuvable : ouvre TAGame\\Config\\DefaultStatsAPI.ini et mets PacketSendRate=30".into();
    };
    let Ok(text) = std::fs::read_to_string(&ini) else { return "Lecture impossible du fichier de Rocket League".into() };
    let mut found = false;
    let out: Vec<String> = text
        .lines()
        .map(|l| {
            if l.trim_start().to_ascii_lowercase().starts_with("packetsendrate") {
                found = true;
                "PacketSendRate=30".to_string()
            } else {
                l.to_string()
            }
        })
        .collect();
    let mut out = out.join("\r\n");
    if !found {
        out.push_str("\r\nPacketSendRate=30\r\n");
    }
    match std::fs::write(&ini, out) {
        Ok(()) => "API activée : relance Rocket League".into(),
        Err(_) => format!("Écriture refusée : modifie {} à la main (PacketSendRate=30)", ini.display()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn decode() {
        assert_eq!(super::percent_decode("https%3A%2F%2Fclip.ethone.dev"), "https://clip.ethone.dev");
    }
}
