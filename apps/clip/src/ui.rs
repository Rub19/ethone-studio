//! L'interface de Clip : état de l'enregistreur, bibliothèque, jeux et réglages.
//! Elle ne capture rien elle-même : fermer la fenêtre libère toute sa mémoire, l'agent continue.

use crate::agent::win;
use crate::games::{GAMES, Source};
use crate::ipc::{self, Command, Status};
use crate::library::{self, Item};
use crate::settings::{self, Settings};
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, Frame, Key, Layout, Margin, Rect, RichText, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2, pos2, vec2};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use studio_ui::pro::{self, CHROME, FAINT, FIELD, INK, INK_STRONG, LINE, MUTED, PANEL, PASTEBOARD, WELL, semibold};

const ACCENT: Color32 = Color32::from_rgb(200, 255, 61);
const REC: Color32 = Color32::from_rgb(255, 59, 48);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    Library,
    Games,
    Capture,
    Hotkeys,
    Cloud,
    General,
}

const PAGES: [(Page, &str, &str); 7] = [
    (Page::Home, "Accueil", "house"),
    (Page::Library, "Clips", "film"),
    (Page::Games, "Jeux", "gamepad-2"),
    (Page::Capture, "Capture", "monitor"),
    (Page::Hotkeys, "Raccourcis", "keyboard"),
    (Page::Cloud, "Cloud", "cloud"),
    (Page::General, "Général", "settings"),
];

pub struct App {
    s: Settings,
    saved: Settings,
    page: Page,
    status: Arc<Mutex<Option<Status>>>,
    items: Vec<Item>,
    scanned: Option<Instant>,
    thumbs: HashMap<PathBuf, Option<TextureHandle>>,
    filter: Option<String>,
    binding: Option<usize>,
    new_game: String,
    toast: Option<(String, Instant)>,
    icon: TextureHandle,
    palette: studio_ui::palette::Palette,
    help: studio_ui::help::Help,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, page: Page) -> Self {
        pro::apply(&cc.egui_ctx);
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
        Self {
            saved: s.clone(),
            s,
            page,
            status,
            items: Vec::new(),
            scanned: None,
            thumbs: HashMap::new(),
            filter: None,
            binding: None,
            new_game: String::new(),
            toast: None,
            icon: studio_ui::icon_texture(&cc.egui_ctx, "clip"),
            palette: studio_ui::palette::Palette::new(&cc.egui_ctx),
            help: studio_ui::help::Help::new("Clip", crate::tutos::CLIP),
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
        if self.s == self.saved {
            return;
        }
        match self.s.save() {
            Ok(()) => {
                self.saved = self.s.clone();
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
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        studio_ui::chrome::resize(ctx);
        self.palette.keys(ctx);
        if self.palette.open {
            let cmds = self.commands();
            if let Some(id) = self.palette.show(ctx, &mut self.help, cmds) {
                self.run(&id);
            }
        }
        if self.scanned.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
            self.rescan();
        }
        self.top_bar(root);
        self.sidebar(root);
        egui::CentralPanel::default().frame(Frame::new().fill(PASTEBOARD).inner_margin(Margin::same(28))).show(root, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(1100.0);
                match self.page {
                    Page::Home => self.home(ui),
                    Page::Library => self.library(ui),
                    Page::Games => self.games(ui),
                    Page::Capture => self.capture(ui),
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
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

/* ---------- Cadre ---------- */

impl App {
    fn top_bar(&mut self, root: &mut Ui) {
        let status = self.status();
        egui::Panel::top("barre").exact_size(34.0).frame(Frame::new().fill(CHROME).inner_margin(Margin::symmetric(12, 0)).stroke(Stroke::new(1.0, LINE))).show(root, |ui| {
            let full = studio_ui::chrome::bar(ui, 12.0);
            ui.scope_builder(egui::UiBuilder::new().max_rect(full), |ui| {
                ui.horizontal_centered(|ui| {
                    ui.add(egui::Image::new((self.icon.id(), Vec2::splat(22.0))));
                    ui.label(RichText::new("Ethone Clip").font(semibold(13.0)).color(INK_STRONG));
                    ui.add_space(10.0);
                    state_pill(ui, status.as_ref());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let rec = status.as_ref().is_some_and(|s| s.state == "enregistre");
                        ui.add_enabled_ui(rec, |ui| {
                            if pro::primary(ui, &format!("Clipper {} s", self.s.hotkeys.short_secs)).on_hover_text(&self.s.hotkeys.short).clicked() {
                                self.clip(self.s.hotkeys.short_secs);
                            }
                        });
                        if pro::ghost(ui, "Ctrl+K").clicked() {
                            self.palette.open = true;
                        }
                    });
                });
            });
        });
    }

    fn sidebar(&mut self, root: &mut Ui) {
        egui::Panel::left("menu").resizable(false).exact_size(208.0).frame(Frame::new().fill(PANEL).inner_margin(Margin::symmetric(10, 16)).stroke(Stroke::new(1.0, LINE))).show(root, |ui| {
            for (p, label, icon) in PAGES {
                let on = self.page == p;
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
                let fill = if on { FIELD } else if resp.hovered() { Color32::from_white_alpha(8) } else { Color32::TRANSPARENT };
                ui.painter().rect_filled(r, CornerRadius::same(8), fill);
                if on {
                    ui.painter().rect_filled(Rect::from_min_size(r.min + vec2(0.0, 9.0), vec2(3.0, 18.0)), CornerRadius::same(2), ACCENT);
                }
                let col = if on { INK_STRONG } else { MUTED };
                pro::lucide(ui.painter(), Rect::from_center_size(pos2(r.left() + 22.0, r.center().y), Vec2::splat(17.0)), icon, col);
                ui.painter().text(pos2(r.left() + 42.0, r.center().y), Align2::LEFT_CENTER, label, if on { semibold(13.5) } else { egui::FontId::proportional(13.5) }, col);
                if p == Page::Library && !self.items.is_empty() {
                    ui.painter().text(pos2(r.right() - 12.0, r.center().y), Align2::RIGHT_CENTER, self.items.len().to_string(), egui::FontId::proportional(11.5), FAINT);
                }
                if resp.clicked() {
                    self.page = p;
                }
                ui.add_space(2.0);
            }
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                ui.label(RichText::new(format!("Clip {}", env!("CARGO_PKG_VERSION"))).size(11.0).color(FAINT));
            });
        });
    }
}

fn state_pill(ui: &mut Ui, s: Option<&Status>) {
    let (txt, col) = match s.map(|s| s.state.as_str()) {
        None => ("Agent arrêté".to_string(), FAINT),
        Some("enregistre") => (format!("REC · {} · {:.0} s", s.and_then(|s| s.game.clone()).unwrap_or_else(|| "Bureau".into()), s.map_or(0.0, |s| s.buffered_secs)), REC),
        Some("prepare") => ("Préparation…".into(), ACCENT),
        Some("pause") => ("En pause".into(), MUTED),
        Some("erreur") => ("Erreur".into(), REC),
        _ => ("En veille · attend un jeu".into(), MUTED),
    };
    let galley = ui.painter().layout_no_wrap(txt, egui::FontId::proportional(11.5), INK);
    let (r, _) = ui.allocate_exact_size(vec2(galley.size().x + 30.0, 22.0), Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(11), WELL);
    let pulse = if col == REC { 0.55 + 0.45 * ((ui.input(|i| i.time) * 3.0).sin() as f32).abs() } else { 1.0 };
    ui.painter().circle_filled(pos2(r.left() + 12.0, r.center().y), 4.0, col.gamma_multiply(pulse));
    ui.painter().galley(pos2(r.left() + 22.0, r.center().y - galley.size().y / 2.0), galley, INK);
}

fn toast(ctx: &egui::Context, text: &str) {
    egui::Area::new(egui::Id::NULL.with("toast")).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -28.0)).order(egui::Order::Foreground).show(ctx, |ui| {
        Frame::new().fill(CHROME).stroke(Stroke::new(1.0, LINE)).corner_radius(CornerRadius::same(12)).inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| {
            ui.label(RichText::new(text).color(INK_STRONG));
        });
    });
}

fn title(ui: &mut Ui, eyebrow: &str, text: &str, sub: &str) {
    ui.label(RichText::new(eyebrow.to_uppercase()).size(11.0).strong().color(ACCENT));
    ui.add_space(4.0);
    ui.label(RichText::new(text).font(semibold(30.0)).color(INK_STRONG));
    if !sub.is_empty() {
        ui.add_space(4.0);
        ui.label(RichText::new(sub).size(13.5).color(MUTED));
    }
    ui.add_space(22.0);
}

fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Frame::new().fill(PANEL).stroke(Stroke::new(1.0, LINE)).corner_radius(CornerRadius::same(14)).inner_margin(Margin::same(20)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
    ui.add_space(14.0);
}

fn section(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(semibold(15.0)).color(INK_STRONG));
    ui.add_space(10.0);
}

fn row(ui: &mut Ui, label: &str, hint: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width(ui.available_width() * 0.5);
            ui.label(RichText::new(label).color(INK));
            if !hint.is_empty() {
                ui.label(RichText::new(hint).size(11.5).color(FAINT));
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), add);
    });
    ui.add_space(12.0);
}

fn toggle(ui: &mut Ui, on: &mut bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(38.0, 22.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
    }
    let t = ui.ctx().animate_bool(resp.id, *on);
    ui.painter().rect_filled(r, CornerRadius::same(11), Color32::from(egui::lerp(egui::Rgba::from(FIELD)..=egui::Rgba::from(pro::BLUE), t)));
    ui.painter().circle_filled(pos2(egui::lerp(r.left() + 11.0..=r.right() - 11.0, t), r.center().y), 8.0, INK_STRONG);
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
        title(ui, "Ethone Clip", "Ton action, déjà clippée.", "Clip garde les dernières minutes de ta partie en mémoire et enregistre les moments forts tout seul.");
        card(ui, |ui| {
            match &status {
                None => {
                    ui.label(RichText::new("L'agent n'est pas lancé.").font(semibold(18.0)).color(INK_STRONG));
                    ui.label(RichText::new("C'est lui qui enregistre, même quand cette fenêtre est fermée.").color(MUTED));
                    ui.add_space(10.0);
                    if pro::primary(ui, "Lancer l'agent").clicked() {
                        start_agent();
                    }
                }
                Some(s) => {
                    let (head, sub) = match s.state.as_str() {
                        "enregistre" => (format!("Enregistre {}", s.game.clone().unwrap_or_else(|| "le bureau".into())), format!("{} · {:.0} s en mémoire · {:.0} Mo", s.encoder, s.buffered_secs, s.buffer_mb)),
                        "prepare" => ("Préparation de l'enregistreur".into(), s.preparing.map_or(String::new(), |(a, b)| format!("{} / {} Mo", a >> 20, b >> 20))),
                        "pause" => ("En pause".into(), "Reprends depuis l'icône près de l'horloge.".into()),
                        "erreur" => ("Problème".into(), s.error.clone().unwrap_or_default()),
                        _ => ("En veille".into(), "Lance un jeu : l'enregistrement démarre tout seul, et s'arrête avec lui.".into()),
                    };
                    ui.label(RichText::new(head).font(semibold(22.0)).color(INK_STRONG));
                    ui.add_space(4.0);
                    ui.label(RichText::new(sub).color(MUTED));
                    if s.state == "enregistre" {
                        ui.add_space(14.0);
                        buffer_bar(ui, s.buffered_secs / self.s.buffer_secs.max(1) as f32);
                    }
                    if let Some((a, b)) = s.preparing {
                        ui.add_space(14.0);
                        buffer_bar(ui, a as f32 / b.max(1) as f32);
                    }
                    if let Some(e) = &s.error
                        && s.state != "erreur"
                    {
                        ui.add_space(8.0);
                        ui.label(RichText::new(e).size(12.0).color(REC));
                    }
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        pro::kbd(ui, &self.s.hotkeys.short);
                        ui.label(RichText::new(format!("{} dernières secondes", self.s.hotkeys.short_secs)).size(12.0).color(MUTED));
                        ui.add_space(12.0);
                        pro::kbd(ui, &self.s.hotkeys.long);
                        ui.label(RichText::new(format!("{} dernières secondes", self.s.hotkeys.long_secs)).size(12.0).color(MUTED));
                        ui.add_space(12.0);
                        pro::kbd(ui, &self.s.hotkeys.marker);
                        ui.label(RichText::new("marquer le moment").size(12.0).color(MUTED));
                    });
                }
            }
        });
        ui.horizontal(|ui| {
            let s = status.unwrap_or_default();
            for (n, l) in [(s.clips_session.to_string(), "clips cette session"), (self.items.len().to_string(), "clips sur ton PC"), (format!("{} Mo", self.s.buffer_mb()), "réservés au tampon en jeu"), (s.uploads_pending.to_string(), "envois en attente")] {
                Frame::new().fill(PANEL).stroke(Stroke::new(1.0, LINE)).corner_radius(CornerRadius::same(14)).inner_margin(Margin::same(16)).show(ui, |ui| {
                    ui.set_width(180.0);
                    ui.label(RichText::new(n).font(semibold(26.0)).color(INK_STRONG));
                    ui.label(RichText::new(l).size(12.0).color(MUTED));
                });
            }
        });
        ui.add_space(24.0);
        if !self.items.is_empty() {
            section(ui, "Derniers clips");
            let recent: Vec<Item> = self.items.iter().take(4).cloned().collect();
            self.grid(ui, &recent);
        }
    }

    fn library(&mut self, ui: &mut Ui) {
        title(ui, "Bibliothèque", "Tes clips.", &format!("{} · {}", self.items.len(), self.s.output().display()));
        let mut games: Vec<String> = self.items.iter().map(|i| i.meta.game.clone()).filter(|g| !g.is_empty()).collect();
        games.sort();
        games.dedup();
        ui.horizontal_wrapped(|ui| {
            if pro::pill(ui, "Tous", if self.filter.is_none() { pro::BLUE } else { FIELD }, INK_STRONG).clicked() {
                self.filter = None;
            }
            for g in &games {
                let on = self.filter.as_ref() == Some(g);
                if pro::pill(ui, g, if on { pro::BLUE } else { FIELD }, INK_STRONG).clicked() {
                    self.filter = Some(g.clone());
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if pro::secondary(ui, "Ouvrir le dossier").clicked() {
                    open_path(&self.s.output());
                }
            });
        });
        ui.add_space(16.0);
        let list: Vec<Item> = self.items.iter().filter(|i| self.filter.as_ref().is_none_or(|g| &i.meta.game == g)).cloned().collect();
        if list.is_empty() {
            card(ui, |ui| {
                ui.label(RichText::new("Pas encore de clip.").font(semibold(18.0)).color(INK_STRONG));
                ui.label(RichText::new(format!("Lance un jeu, ou appuie sur {} pendant une partie.", self.s.hotkeys.short)).color(MUTED));
            });
        }
        self.grid(ui, &list);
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
                    Frame::new().fill(PANEL).stroke(Stroke::new(1.0, LINE)).corner_radius(CornerRadius::same(12)).show(ui, |ui| {
                        ui.set_width(w);
                        ui.spacing_mut().item_spacing.y = 4.0;
                        let (r, resp) = ui.allocate_exact_size(vec2(w, w * 9.0 / 16.0), Sense::click());
                        let cr = CornerRadius { nw: 12, ne: 12, sw: 0, se: 0 };
                        match &tex {
                            Some(t) => {
                                ui.painter().add(egui::epaint::RectShape::filled(r, cr, Color32::WHITE).with_texture(t.id(), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))));
                            }
                            None => {
                                ui.painter().rect_filled(r, cr, WELL);
                            }
                        }
                        if resp.hovered() {
                            ui.painter().rect_filled(r, cr, Color32::from_black_alpha(90));
                            pro::lucide(ui.painter(), Rect::from_center_size(r.center(), Vec2::splat(34.0)), "play", INK_STRONG);
                        }
                        if !item.meta.event.is_empty() {
                            let g = ui.painter().layout_no_wrap(item.meta.event.clone(), semibold(11.0), Color32::from_rgb(14, 14, 14));
                            let b = Rect::from_min_size(r.left_bottom() + vec2(8.0, -26.0), g.size() + vec2(12.0, 6.0));
                            ui.painter().rect_filled(b, CornerRadius::same(5), ACCENT);
                            ui.painter().galley(b.min + vec2(6.0, 3.0), g, Color32::BLACK);
                        }
                        let dur = format!("{}:{:02}", item.meta.duration as u32 / 60, item.meta.duration as u32 % 60);
                        ui.painter().text(r.right_bottom() + vec2(-10.0, -13.0), Align2::RIGHT_CENTER, dur, semibold(11.0), INK_STRONG);
                        if resp.clicked() {
                            action = Some((item.clone(), "play"));
                        }
                        Frame::new().inner_margin(Margin { left: 12, right: 12, top: 6, bottom: 12 }).show(ui, |ui| {
                            ui.add(egui::Label::new(RichText::new(item.title()).font(semibold(13.0)).color(INK_STRONG)).truncate());
                            ui.label(RichText::new(format!("{} · {} Mo", if item.meta.game.is_empty() { "Clip" } else { &item.meta.game }, item.size >> 20)).size(11.5).color(MUTED));
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                for (icon, tip, act) in [("folder-open", "Afficher dans le dossier", "show"), ("scissors", "Monter dans Cut", "cut"), (if item.meta.share_url.is_some() { "link" } else { "cloud-upload" }, if item.meta.share_url.is_some() { "Copier le lien" } else { "Envoyer sur le cloud" }, "cloud"), ("trash-2", "Supprimer", "delete")] {
                                    if pro::icon_button(ui, 26.0, false, tip, |p, r, c| pro::lucide(p, r, icon, c)).clicked() {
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

    fn games(&mut self, ui: &mut Ui) {
        title(ui, "Jeux", "Ce qui déclenche un clip.", "Clip lit les API officielles quand le jeu en a, et regarde une petite zone de l'écran sinon. Il ne touche jamais à la mémoire du jeu.");
        for g in GAMES {
            let mut gs = self.s.game(g.id);
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    let [r, gg, b] = g.color;
                    let (dot, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                    ui.painter().circle_filled(dot.center(), 6.0, Color32::from_rgb(r, gg, b));
                    ui.label(RichText::new(g.name).font(semibold(17.0)).color(INK_STRONG));
                    pro::chip(ui, g.source.label());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        toggle(ui, &mut gs.enabled);
                    });
                });
                if !gs.enabled {
                    return;
                }
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    for e in g.events {
                        let mut on = gs.events.get(e.id).copied().unwrap_or(e.on);
                        if ui.checkbox(&mut on, e.label).changed() {
                            gs.events.insert(e.id.to_string(), on);
                        }
                        ui.add_space(8.0);
                    }
                });
                match g.source {
                    Source::Screen => {
                        ui.add_space(10.0);
                        let calibrated = crate::detect::screen::template_path(g.id).exists();
                        ui.label(
                            RichText::new(if calibrated {
                                format!("Calibré. Pour recommencer : pendant qu'une bannière de kill est affichée, appuie sur {}.", self.s.hotkeys.calibrate)
                            } else {
                                format!("À calibrer une fois : fais un kill en jeu (mode plein écran fenêtré), puis appuie sur {} tant que la bannière est affichée. Un bip confirme.", self.s.hotkeys.calibrate)
                            })
                            .size(12.0)
                            .color(if calibrated { MUTED } else { ACCENT }),
                        );
                        ui.add_space(8.0);
                        let mut roi = gs.roi.unwrap_or(g.roi);
                        ui.horizontal(|ui| {
                            for (k, l) in ["Gauche", "Haut", "Largeur", "Hauteur"].iter().enumerate() {
                                ui.label(RichText::new(*l).size(11.5).color(MUTED));
                                ui.add(egui::DragValue::new(&mut roi[k]).range(0.0..=1.0).speed(0.002).fixed_decimals(3));
                            }
                        });
                        if roi != g.roi || gs.roi.is_some() {
                            gs.roi = Some(roi);
                        }
                        pro::option_slider(ui, "Exigence de la détection", &mut gs.sensitivity, 0.5..=0.98, "", false);
                    }
                    Source::StatsApi => {
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Ton pseudo (facultatif)").color(MUTED));
                            ui.add(egui::TextEdit::singleline(&mut gs.player).hint_text("détecté tout seul").desired_width(180.0));
                            if pro::secondary(ui, "Activer l'API dans Rocket League").clicked() {
                                let msg = enable_rocket_league_api();
                                self.notify(msg);
                            }
                        });
                    }
                    Source::Gsi => {
                        ui.add_space(8.0);
                        ui.label(RichText::new("Clip a déposé son fichier d'intégration dans le dossier du jeu. Relance le jeu une fois s'il était ouvert.").size(12.0).color(MUTED));
                    }
                    Source::LiveClient => {}
                }
            });
            if gs != self.s.game(g.id) {
                self.s.games.insert(g.id.to_string(), gs);
            }
        }
        card(ui, |ui| {
            section(ui, "Autres jeux");
            ui.label(RichText::new("Ajoute l'exécutable d'un jeu : Clip enregistre pendant qu'il tourne, et les raccourcis marchent.").size(12.0).color(MUTED));
            ui.add_space(8.0);
            let mut remove = None;
            for (k, e) in self.s.extra_games.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(e).color(INK));
                    if pro::ghost(ui, "Retirer").clicked() {
                        remove = Some(k);
                    }
                });
            }
            if let Some(k) = remove {
                self.s.extra_games.remove(k);
            }
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.new_game).hint_text("jeu.exe").desired_width(220.0));
                if pro::secondary(ui, "Ajouter").clicked() && self.new_game.to_ascii_lowercase().ends_with(".exe") {
                    self.s.extra_games.push(std::mem::take(&mut self.new_game));
                }
                if pro::ghost(ui, "Choisir…").clicked()
                    && let Some(p) = rfd::FileDialog::new().add_filter("Programme", &["exe"]).pick_file()
                    && let Some(n) = p.file_name()
                {
                    self.s.extra_games.push(n.to_string_lossy().into_owned());
                }
            });
        });
    }

    fn capture(&mut self, ui: &mut Ui) {
        title(ui, "Capture", "Qualité et mémoire.", "Capture et encodage passent par la carte graphique : le processeur et tes FPS restent au jeu.");
        let s = &mut self.s;
        card(ui, |ui| {
            section(ui, "Enregistrement");
            row(ui, "Quand enregistrer", "« Seulement en jeu » ne prend rien quand tu ne joues pas.", |ui| {
                let mut v = usize::from(s.record_mode);
                pro::segmented(ui, &mut v, &settings::RECORD_MODES);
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
        });
        card(ui, |ui| {
            section(ui, "Image");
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
                pro::segmented(ui, &mut k, &refs);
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
        });
        card(ui, |ui| {
            section(ui, "Son");
            row(ui, "Son du jeu", "Tout ce que joue ta sortie audio.", |ui| {
                toggle(ui, &mut s.audio_game);
            });
            row(ui, "Micro", "", |ui| {
                toggle(ui, &mut s.audio_mic);
            });
            row(ui, "Pistes séparées", "Jeu et micro réglables séparément au montage.", |ui| {
                toggle(ui, &mut s.separate_tracks);
            });
        });
    }

    fn hotkeys(&mut self, ui: &mut Ui) {
        title(ui, "Raccourcis", "Une touche, c'est gardé.", "Les raccourcis marchent partout, même en plein écran. Clique sur un raccourci puis appuie sur la nouvelle combinaison.");
        if let Some(k) = self.binding
            && let Some(combo) = ui.input(read_combo)
        {
            let h = &mut self.s.hotkeys;
            *[&mut h.short, &mut h.long, &mut h.marker, &mut h.calibrate][k] = combo;
            self.binding = None;
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.binding = None;
        }
        let binding = self.binding;
        let h = &mut self.s.hotkeys;
        let mut start = None;
        card(ui, |ui| {
            let rows: [(&str, &str, &String); 4] = [
                ("Clip court", "Garde les dernières secondes ci-dessous.", &h.short),
                ("Clip long", "", &h.long),
                ("Marquer le moment", "Ajoute un marqueur : un clip part comme pour un kill.", &h.marker),
                ("Calibrer la détection", "Pendant qu'une bannière de kill est affichée.", &h.calibrate),
            ];
            for (k, (label, hint, combo)) in rows.into_iter().enumerate() {
                row(ui, label, hint, |ui| {
                    let text = if binding == Some(k) { "Appuie sur une combinaison…".to_string() } else { combo.clone() };
                    if pro::secondary(ui, &text).clicked() {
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
        title(ui, "Cloud", "Partage d'un lien.", "Désactivé par défaut. Une fois connecté, Clip envoie tes clips sur clip.ethone.dev après tes parties, jamais pendant.");
        let s = &mut self.s.cloud;
        let mut open_web = false;
        card(ui, |ui| {
            row(ui, "Envoyer mes clips sur le cloud", "", |ui| {
                toggle(ui, &mut s.enabled);
            });
            row(ui, "Clé de ce PC", "Crée-la sur clip.ethone.dev/app, ou clique « Ouvrir dans Clip » sur le site.", |ui| {
                ui.add(egui::TextEdit::singleline(&mut s.key).password(true).hint_text("ec_…").desired_width(260.0));
            });
            row(ui, "Quand envoyer", "", |ui| {
                let mut k = usize::from(s.upload);
                pro::segmented(ui, &mut k, &settings::UPLOAD_MODES);
                s.upload = k as u8;
            });
            row(ui, "Nouveaux clips publics", "Sinon privés : seul toi les vois.", |ui| {
                toggle(ui, &mut s.public_default);
            });
            row(ui, "Serveur", "", |ui| {
                ui.add(egui::TextEdit::singleline(&mut s.server).desired_width(260.0));
            });
            if pro::primary(ui, "Ouvrir Mes clips").clicked() {
                open_web = true;
            }
        });
        if open_web {
            open_url(&format!("{}/app", self.s.cloud.server.trim_end_matches('/')));
        }
    }

    fn general(&mut self, ui: &mut Ui) {
        title(ui, "Général", "Dossier, noms et démarrage.", "");
        let s = &mut self.s;
        let mut pick = false;
        card(ui, |ui| {
            row(ui, "Dossier des clips", &s.output().display().to_string(), |ui| {
                if pro::secondary(ui, "Changer…").clicked() {
                    pick = true;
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
                if pro::secondary(ui, "Redémarrer l'agent").clicked() {
                    ipc::send(&Command::Quit);
                    std::thread::sleep(Duration::from_millis(300));
                    start_agent();
                }
                if pro::ghost(ui, "Arrêter l'agent").clicked() {
                    ipc::send(&Command::Quit);
                }
            });
        });
    }
}

fn buffer_bar(ui: &mut Ui, f: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(4), WELL);
    let mut fill = r;
    fill.set_width(r.width() * f.clamp(0.0, 1.0));
    ui.painter().rect_filled(fill, CornerRadius::same(4), ACCENT);
    ui.painter().rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, LINE), StrokeKind::Inside);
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
