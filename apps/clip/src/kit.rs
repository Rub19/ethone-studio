//! L'identité visuelle de Clip : une régie de replay. Encre bleu nuit, ambre « replay » pour l'action,
//! rouge « tally » réservé à l'enregistrement. Les autres apps de la suite gardent leur style.

use eframe::egui::{self, Color32, CornerRadius, FontId, Rect, Response, Sense, Shadow, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use studio_ui::pro::semibold;

#[derive(Clone, Copy)]
pub struct Palette {
    /// Fond de la régie.
    pub bg: Color32,
    /// Console : barre latérale et barre de titre.
    pub console: Color32,
    /// Panneaux posés sur la régie.
    pub panel: Color32,
    /// Panneau survolé, champ, piste.
    pub raised: Color32,
    pub line: Color32,
    pub text: Color32,
    pub soft: Color32,
    pub muted: Color32,
    pub faint: Color32,
    /// L'action principale, la tête de lecture, les marqueurs.
    pub amber: Color32,
    /// Texte posé sur l'accent.
    pub on_amber: Color32,
    /// Rouge tally : on enregistre.
    pub tally: Color32,
    pub ready: Color32,
    pub dark: bool,
}

const fn c(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// Dans l'ordre de `settings::THEMES` : Régie (bleu nuit et ambre replay), Néon (violet de salle
/// d'arcade, accent cyan), Clair (papier bleuté, ambre plus soutenu pour rester lisible).
pub const PALETTES: [Palette; 3] = [
    Palette { bg: c(16, 20, 32), console: c(11, 14, 24), panel: c(24, 29, 44), raised: c(33, 40, 58), line: c(42, 50, 70), text: c(232, 236, 246), soft: c(196, 203, 222), muted: c(138, 147, 171), faint: c(92, 101, 128), amber: c(255, 178, 63), on_amber: c(36, 22, 0), tally: c(255, 75, 75), ready: c(76, 212, 154), dark: true },
    Palette { bg: c(19, 13, 33), console: c(12, 8, 23), panel: c(29, 21, 49), raised: c(42, 31, 68), line: c(60, 45, 94), text: c(241, 236, 255), soft: c(210, 201, 238), muted: c(152, 141, 192), faint: c(104, 94, 142), amber: c(0, 224, 255), on_amber: c(0, 30, 38), tally: c(255, 64, 120), ready: c(90, 240, 170), dark: true },
    Palette { bg: c(237, 240, 246), console: c(225, 230, 239), panel: c(255, 255, 255), raised: c(229, 233, 241), line: c(208, 214, 226), text: c(20, 26, 38), soft: c(46, 54, 70), muted: c(92, 102, 122), faint: c(136, 145, 164), amber: c(204, 118, 0), on_amber: c(255, 255, 255), tally: c(214, 48, 48), ready: c(22, 150, 100), dark: false },
];

static THEME: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn set_theme(i: u8) {
    THEME.store(usize::from(i).min(PALETTES.len() - 1), std::sync::atomic::Ordering::Relaxed);
}

pub fn palette() -> &'static Palette {
    &PALETTES[THEME.load(std::sync::atomic::Ordering::Relaxed)]
}

macro_rules! colors {
    ($($name:ident => $field:ident),* $(,)?) => {
        $(#[allow(non_snake_case)] pub fn $name() -> Color32 { palette().$field })*
    };
}

colors!(BG => bg, CONSOLE => console, PANEL => panel, RAISED => raised, LINE => line, TEXT => text, SOFT => soft, MUTED => muted, FAINT => faint, AMBER => amber, ON_AMBER => on_amber, TALLY => tally, READY => ready);

/// Applique le thème de Clip aux widgets egui (curseurs, listes, champs).
pub fn apply(ctx: &egui::Context) {
    let dark = palette().dark;
    ctx.all_styles_mut(|s| {
        let v = &mut s.visuals;
        v.dark_mode = dark;
        v.panel_fill = BG();
        v.window_fill = PANEL();
        v.window_stroke = Stroke::new(1.0, LINE());
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(8);
        v.popup_shadow = Shadow { offset: [0, 10], blur: 30, spread: 0, color: Color32::from_black_alpha(if dark { 150 } else { 50 }) };
        v.extreme_bg_color = CONSOLE();
        v.faint_bg_color = RAISED();
        v.selection.bg_fill = AMBER();
        v.selection.stroke = Stroke::new(1.0, AMBER());
        v.hyperlink_color = AMBER();
        v.text_cursor.stroke.color = AMBER();
        v.slider_trailing_fill = true;
        for (w, fill) in [(&mut v.widgets.inactive, RAISED()), (&mut v.widgets.hovered, RAISED().lerp_to_gamma(TEXT(), 0.08)), (&mut v.widgets.active, RAISED().lerp_to_gamma(TEXT(), 0.14))] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.corner_radius = CornerRadius::same(7);
            w.bg_stroke = Stroke::NONE;
            w.fg_stroke.color = TEXT();
        }
        v.widgets.noninteractive.bg_fill = PANEL();
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE());
        v.widgets.noninteractive.fg_stroke.color = SOFT();
        v.widgets.open.bg_fill = RAISED();
        v.widgets.open.weak_bg_fill = RAISED();
    });
}

fn button(ui: &mut Ui, label: &str, icon: Option<&dyn Fn(&egui::Painter, Rect, Color32)>, fill: Color32, ink: Color32, h: f32) -> Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), semibold(12.5), ink);
    let icon_w = if icon.is_some() { 20.0 } else { 0.0 };
    let pad = if label.is_empty() { 7.0 } else { 13.0 };
    let w = (galley.size().x + icon_w + pad * 2.0).max(h);
    let (r, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let base = if resp.is_pointer_button_down_on() {
        fill.lerp_to_gamma(Color32::BLACK, 0.15)
    } else if resp.hovered() {
        fill.lerp_to_gamma(Color32::WHITE, 0.1)
    } else {
        fill
    };
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(8), base);
    if resp.has_focus() {
        p.rect_stroke(r.expand(2.0), CornerRadius::same(10), Stroke::new(1.5, AMBER()), StrokeKind::Outside);
    }
    let mut x = r.left() + pad;
    if let Some(paint) = icon {
        let ir = Rect::from_center_size(pos2(x + 7.0, r.center().y), Vec2::splat(15.0));
        paint(p, ir, ink);
        x += icon_w;
    }
    if !label.is_empty() {
        p.galley(pos2(x, r.center().y - galley.size().y / 2.0), galley, ink);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn primary(ui: &mut Ui, label: &str) -> Response {
    button(ui, label, None, AMBER(), ON_AMBER(), 30.0)
}

pub fn primary_icon(ui: &mut Ui, label: &str, paint: impl Fn(&egui::Painter, Rect, Color32)) -> Response {
    button(ui, label, Some(&paint), AMBER(), ON_AMBER(), 30.0)
}

pub fn secondary(ui: &mut Ui, label: &str) -> Response {
    button(ui, label, None, RAISED(), TEXT(), 30.0)
}

pub fn secondary_icon(ui: &mut Ui, label: &str, paint: impl Fn(&egui::Painter, Rect, Color32)) -> Response {
    button(ui, label, Some(&paint), RAISED(), TEXT(), 30.0)
}

/// Gros bouton d'action (la barre latérale, l'accueil).
pub fn big(ui: &mut Ui, label: &str, width: f32, paint: impl Fn(&egui::Painter, Rect, Color32), on: bool) -> Response {
    let (fill, ink) = if on { (AMBER(), ON_AMBER()) } else { (RAISED(), FAINT()) };
    let (r, resp) = ui.allocate_exact_size(vec2(width, 42.0), if on { Sense::click() } else { Sense::hover() });
    let base = if on && resp.hovered() { fill.lerp_to_gamma(Color32::WHITE, 0.1) } else { fill };
    ui.painter().rect_filled(r, CornerRadius::same(10), base);
    let g = ui.painter().layout_no_wrap(label.to_string(), semibold(13.5), ink);
    let total = g.size().x + 24.0;
    let x0 = r.center().x - total / 2.0;
    paint(ui.painter(), Rect::from_center_size(pos2(x0 + 8.0, r.center().y), Vec2::splat(17.0)), ink);
    ui.painter().galley(pos2(x0 + 24.0, r.center().y - g.size().y / 2.0), g, ink);
    if on { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp }
}

pub fn ghost(ui: &mut Ui, label: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(12.5), SOFT());
    let (r, resp) = ui.allocate_exact_size(vec2(galley.size().x + 18.0, 26.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(7), Color32::from_white_alpha(10));
    }
    ui.painter().galley(r.center() - galley.size() / 2.0, galley, if resp.hovered() { AMBER() } else { SOFT() });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Étiquette d'info (jeu, durée, taille).
pub fn chip(ui: &mut Ui, label: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(11.5), SOFT());
    let (r, resp) = ui.allocate_exact_size(vec2(galley.size().x + 16.0, 22.0), Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(6), RAISED());
    ui.painter().galley(r.center() - galley.size() / 2.0, galley, SOFT());
    resp
}

pub fn pill(ui: &mut Ui, label: &str, fill: Color32, ink: Color32) -> Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), semibold(11.5), ink);
    let (r, resp) = ui.allocate_exact_size(vec2(galley.size().x + 16.0, 22.0), Sense::click());
    ui.painter().rect_filled(r, CornerRadius::same(11), fill);
    ui.painter().galley(r.center() - galley.size() / 2.0, galley, ink);
    resp
}

pub fn icon_button(ui: &mut Ui, size: f32, on: bool, tip: &str, paint: impl FnOnce(&egui::Painter, Rect, Color32)) -> Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    if on {
        ui.painter().rect_filled(r, CornerRadius::same(7), AMBER().gamma_multiply(0.18));
    } else if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(7), Color32::from_white_alpha(10));
    }
    paint(ui.painter(), r.shrink(size * 0.26), if on { AMBER() } else if resp.hovered() { TEXT() } else { MUTED() });
    resp.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn kbd(ui: &mut Ui, key: &str) {
    let galley = ui.painter().layout_no_wrap(key.to_string(), FontId::monospace(11.0), SOFT());
    let (r, _) = ui.allocate_exact_size(vec2(galley.size().x + 12.0, 20.0), Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(5), CONSOLE());
    ui.painter().rect_stroke(r, CornerRadius::same(5), Stroke::new(1.0, LINE()), StrokeKind::Inside);
    ui.painter().galley(r.center() - galley.size() / 2.0, galley, SOFT());
}

pub fn segmented(ui: &mut Ui, value: &mut usize, items: &[&str]) -> bool {
    let font = FontId::proportional(12.0);
    let widths: Vec<f32> = items.iter().map(|t| ui.painter().layout_no_wrap((*t).to_string(), font.clone(), TEXT()).size().x + 22.0).collect();
    let total: f32 = widths.iter().sum::<f32>() + 6.0;
    let (outer, outer_resp) = ui.allocate_exact_size(vec2(total, 30.0), Sense::hover());
    ui.painter().rect_filled(outer, CornerRadius::same(9), CONSOLE());
    let mut x = outer.left() + 3.0;
    let mut changed = false;
    for (k, (label, w)) in items.iter().zip(&widths).enumerate() {
        let r = Rect::from_min_size(pos2(x, outer.top() + 3.0), vec2(*w, 24.0));
        let resp = ui.interact(r, outer_resp.id.with(k), Sense::click());
        let on = *value == k;
        if on {
            ui.painter().rect_filled(r, CornerRadius::same(7), RAISED());
        }
        let ink = if on { TEXT() } else if resp.hovered() { SOFT() } else { MUTED() };
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, *label, font.clone(), ink);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !on {
            *value = k;
            changed = true;
        }
        x += w;
    }
    changed
}

/// Bande de replay : ce qui est gardé en mémoire, graduée toutes les 10 s, « maintenant » à droite.
/// `filled` va de 0 à 1.
pub fn tape(ui: &mut Ui, width: f32, total_secs: f32, filled: f32, live: bool) -> Rect {
    let (r, _) = ui.allocate_exact_size(vec2(width, 64.0), Sense::hover());
    let p = ui.painter();
    let band = Rect::from_min_max(pos2(r.left(), r.top() + 18.0), pos2(r.right(), r.bottom() - 6.0));
    p.rect_filled(band, CornerRadius::same(8), CONSOLE());
    let f = filled.clamp(0.0, 1.0);
    if f > 0.0 {
        let fr = Rect::from_min_max(pos2(band.right() - band.width() * f, band.top()), band.max);
        let col = if live { AMBER() } else { FAINT() };
        p.rect_filled(fr, CornerRadius::same(8), col.gamma_multiply(0.16));
        // Perforations de la bande, comme une pellicule.
        let mut x = fr.left() + 6.0;
        while x < fr.right() - 4.0 {
            for y in [band.top() + 5.0, band.bottom() - 5.0] {
                p.rect_filled(Rect::from_center_size(pos2(x, y), vec2(5.0, 3.0)), CornerRadius::same(1), col.gamma_multiply(0.45));
            }
            x += 12.0;
        }
    }
    // Graduations : une toutes les 10 s, plus marquée toutes les 30 s.
    let total = total_secs.max(10.0);
    let mut s = 0.0;
    while s <= total + 0.1 {
        let x = band.right() - band.width() * (s / total);
        let major = (s as u32) % 30 == 0;
        p.line_segment([pos2(x, band.top() - if major { 7.0 } else { 4.0 }), pos2(x, band.top() - 1.0)], Stroke::new(1.0, if major { MUTED() } else { LINE() }));
        if major && s > 0.0 && x > band.left() + 20.0 {
            p.text(pos2(x, r.top() + 1.0), egui::Align2::CENTER_TOP, format!("−{}s", s as u32), FontId::monospace(10.0), FAINT());
        }
        s += 10.0;
    }
    // « Maintenant » : la tête de lecture, côté droit.
    let now_x = band.right() - 1.0;
    let col = if live { TALLY() } else { FAINT() };
    p.line_segment([pos2(now_x, band.top() - 6.0), pos2(now_x, band.bottom() + 3.0)], Stroke::new(2.0, col));
    p.circle_filled(pos2(now_x, band.top() - 7.0), 3.5, col);
    band
}
