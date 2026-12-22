//! Generative fill: a local image-editing model (FLUX.2 klein 4B, Apache 2.0, run by stable-diffusion.cpp, MIT)
//! repaints the picture from a written instruction ("add a bottle of rum on the table").
//! Everything runs on this PC: nothing is sent online and there is no content filter.

use crate::Pixel;
use crate::doc::Area;
use eframe::egui::{self, RichText};
use image::{GrayImage, Luma, Rgba, RgbaImage, imageops};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::Arc;
use std::time::Instant;
use studio_core::fetch;
use studio_ui::i18n::{tf, tl};
use studio_ui::pro::{self, FAINT, MUTED};

pub struct Part {
    pub file: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub size: u64,
}

pub const PARTS: [Part; 4] = [
    Part {
        file: "engine.zip",
        url: "https://github.com/leejet/stable-diffusion.cpp/releases/download/master-1203-da1c031/sd-master-da1c031-bin-win-vulkan-x64.zip",
        sha256: "01146642e16092308ac55cb1a34bd214ac177c4ec44d40023c605eea8bb4b36f",
        size: 32_527_297,
    },
    Part {
        file: "flux-2-klein-4b-Q8_0.gguf",
        url: "https://huggingface.co/leejet/FLUX.2-klein-4B-GGUF/resolve/main/flux-2-klein-4b-Q8_0.gguf",
        sha256: "0bba6951258ec8f92d51114a8fa13e66828297bfff58a738f52729b3ef66fa28",
        size: 4_300_629_440,
    },
    Part {
        file: "flux2-vae.safetensors",
        url: "https://huggingface.co/Comfy-Org/flux2-klein-4B/resolve/main/split_files/vae/flux2-vae.safetensors",
        sha256: "868fe7b343cc8f3a19dbcfcafbc3d5f888802be3f89bd81b65b3621a066ce8f3",
        size: 336_211_292,
    },
    Part {
        file: "Qwen3-4B-Q4_K_M.gguf",
        url: "https://huggingface.co/unsloth/Qwen3-4B-GGUF/resolve/main/Qwen3-4B-Q4_K_M.gguf",
        sha256: "f6f851777709861056efcdad3af01da38b31223a3ba26e61a4f8bf3a2195813a",
        size: 2_497_281_312,
    },
];

pub fn dir() -> PathBuf {
    studio_core::data_dir().join("ia")
}

fn file(p: &Part) -> PathBuf {
    dir().join(p.file)
}

pub fn total() -> u64 {
    PARTS.iter().map(|p| p.size).sum()
}

/// Bytes still to download.
pub fn missing() -> u64 {
    PARTS.iter().map(|p| p.size.saturating_sub(fetch::have(&file(p)))).sum()
}

fn find_exe(d: &Path, names: &[&str]) -> Option<PathBuf> {
    for e in std::fs::read_dir(d).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(f) = find_exe(&p, names) {
                return Some(f);
            }
        } else if p.file_name().and_then(|n| n.to_str()).is_some_and(|n| names.contains(&n)) {
            return Some(p);
        }
    }
    None
}

fn engine() -> Option<PathBuf> {
    find_exe(&dir().join("engine"), &["sd-cli.exe", "sd.exe"])
}

pub fn ready() -> bool {
    PARTS.iter().all(|p| fetch::fetched(&file(p))) && engine().is_some()
}

/// Frees the disk space: deletes the models and the engine, and nothing else in `d`.
fn uninstall(d: &Path) -> std::io::Result<()> {
    for p in &PARTS {
        fetch::forget(&d.join(p.file))?;
    }
    for sub in ["engine", "tmp"] {
        match std::fs::remove_dir_all(d.join(sub)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    let _ = std::fs::remove_dir(d);
    Ok(())
}

/// Downloads every missing part, then unpacks the engine.
fn install(cancel: &AtomicBool, done: &AtomicU64) -> Result<(), String> {
    let mut before = 0u64;
    for p in &PARTS {
        fetch::fetch(p.url, &file(p), p.sha256, p.size, cancel, |d, _| done.store(before + d, Ordering::Relaxed))?;
        before += p.size;
    }
    for (zip, sub, found) in [(&PARTS[0], "engine", engine as fn() -> Option<PathBuf>)] {
        if found().is_some() {
            continue;
        }
        let out = dir().join(sub);
        std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        // Windows' own tar.exe: another tar on the PATH (Git's) does not understand C:\ paths
        let tar = std::env::var_os("SystemRoot").map_or(PathBuf::from("tar"), |r| PathBuf::from(r).join("System32").join("tar.exe"));
        let st = std::process::Command::new(tar)
            .arg("-xf")
            .arg(file(zip))
            .arg("-C")
            .arg(&out)
            .creation_flags_no_window()
            .status()
            .map_err(|e| e.to_string())?;
        if !st.success() || found().is_none() {
            return Err("Impossible de décompresser le moteur".into());
        }
    }
    Ok(())
}

trait NoWindow {
    fn creation_flags_no_window(&mut self) -> &mut Self;
}

impl NoWindow for std::process::Command {
    fn creation_flags_no_window(&mut self) -> &mut Self {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            self.creation_flags(0x0800_0000);
        }
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gpu {
    pub name: String,
    pub vendor: u32,
    /// Dedicated video memory, in bytes.
    pub vram: u64,
}

/// The graphics card with the most dedicated memory, as Windows reports it.
#[cfg(windows)]
pub fn gpu() -> Option<Gpu> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    let mut best: Option<Gpu> = None;
    let mut i = 0;
    while let Ok(a) = unsafe { factory.EnumAdapters1(i) } {
        i += 1;
        let Ok(d) = (unsafe { a.GetDesc1() }) else { continue };
        if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        let len = d.Description.iter().position(|c| *c == 0).unwrap_or(d.Description.len());
        let g = Gpu { name: String::from_utf16_lossy(&d.Description[..len]), vendor: d.VendorId, vram: d.DedicatedVideoMemory as u64 };
        if best.as_ref().is_none_or(|b| g.vram > b.vram) {
            best = Some(g);
        }
    }
    best
}

#[cfg(not(windows))]
pub fn gpu() -> Option<Gpu> {
    None
}

/// How hard the model can be pushed on this PC.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    /// Long side of the picture the model works on.
    pub side: u32,
    /// Keep the weights in RAM and stream them to the card (needed below ~24 GB of video memory).
    pub offload: bool,
    /// The card is too small or missing: it will work, but very slowly.
    pub slow: bool,
}

pub fn plan(vram: u64) -> Plan {
    const GB: u64 = 1 << 30;
    match vram {
        v if v >= 10 * GB => Plan { side: 1024, offload: false, slow: false },
        v if v >= 6 * GB => Plan { side: 1024, offload: true, slow: false },
        v if v >= 4 * GB => Plan { side: 768, offload: true, slow: false },
        _ => Plan { side: 512, offload: true, slow: true },
    }
}

pub fn hardware() -> &'static (Option<Gpu>, Plan) {
    static HW: std::sync::OnceLock<(Option<Gpu>, Plan)> = std::sync::OnceLock::new();
    HW.get_or_init(|| {
        let g = gpu();
        let p = plan(g.as_ref().map_or(0, |g| g.vram));
        (g, p)
    })
}

/// Width and height for the model: the long side brought to `max` (small crops are enlarged so the
/// model draws them in detail), both multiples of 16.
pub fn model_size(w: u32, h: u32, max: u32) -> (u32, u32) {
    let k = max as f32 / w.max(h) as f32;
    let r = |v: u32| (((v as f32 * k) / 16.0).round() as u32 * 16).max(256);
    (r(w), r(h))
}

/// Added to every request: the model tends to add a second hand next to the old one.
const GUARD: &str = "Keep everything else exactly the same, same style and framing. Bodies stay anatomically correct: no extra or missing hands, fingers or limbs, and held objects are gripped naturally.";

/// Runs the model on `src` with the instruction `prompt` and returns an image of the same size.
fn generate(src: &RgbaImage, prompt: &str, seed: u64) -> Result<RgbaImage, String> {
    let exe = engine().ok_or("Moteur IA absent")?;
    let tmp = dir().join("tmp");
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let (w, h) = src.dimensions();
    let plan = hardware().1;
    let (sw, sh) = model_size(w, h, plan.side);
    let input = tmp.join("in.png");
    let output = tmp.join("out.png");
    let _ = std::fs::remove_file(&output);
    imageops::resize(src, sw, sh, imageops::FilterType::Lanczos3).save(&input).map_err(|e| e.to_string())?;
    let mut cmd = std::process::Command::new(&exe);
    if plan.offload {
        cmd.arg("--offload-to-cpu");
    }
    let out = cmd
        .current_dir(exe.parent().unwrap_or(&tmp))
        .arg("--diffusion-model").arg(file(&PARTS[1]))
        .arg("--vae").arg(file(&PARTS[2]))
        .arg("--llm").arg(file(&PARTS[3]))
        .arg("-r").arg(&input)
        .arg("-p").arg(format!("{prompt}. {GUARD}"))
        .args(["--cfg-scale", "1.0", "--steps", "4", "--sampling-method", "euler", "--scheduler", "flux2"])
        .args(["-W", &sw.to_string(), "-H", &sh.to_string(), "--seed", &seed.to_string()])
        .arg("-o").arg(&output)
        .creation_flags_no_window()
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() || !output.exists() {
        let err = String::from_utf8_lossy(&out.stderr);
        let last: Vec<&str> = err.lines().rev().filter(|l| !l.trim().is_empty()).take(3).collect();
        return Err(format!("Le moteur IA a échoué : {}", last.into_iter().rev().collect::<Vec<_>>().join(" · ")));
    }
    let img = image::open(&output).map_err(|e| e.to_string())?.to_rgba8();
    Ok(imageops::resize(&img, w, h, imageops::FilterType::Lanczos3))
}

/// Keeps only the parts the model really changed: everywhere else the result becomes transparent, so the
/// original shows through untouched ("add a joint" only touches the mouth). A request that changes most of
/// the picture (a new style, a new background) is kept whole.
pub fn keep_changes(before: &RgbaImage, mut after: RgbaImage) -> RgbaImage {
    let (w, h) = before.dimensions();
    let (sw, sh) = (w.min(256).max(1), ((h as u64 * w.min(256) as u64 / w.max(1) as u64) as u32).max(1));
    let a = imageops::resize(before, sw, sh, imageops::FilterType::Triangle);
    let b = imageops::resize(&after, sw, sh, imageops::FilterType::Triangle);
    let diff = GrayImage::from_fn(sw, sh, |x, y| {
        let (p, q) = (a.get_pixel(x, y).0, b.get_pixel(x, y).0);
        Luma([(0..3).map(|c| p[c].abs_diff(q[c])).max().unwrap_or(0)])
    });
    let hit = imageops::blur(&diff, 1.5).pixels().map(|p| p.0[0] > 28).collect::<Vec<_>>();
    if hit.iter().filter(|h| **h).count() * 2 > hit.len() {
        return after;
    }
    let small = GrayImage::from_fn(sw, sh, |x, y| Luma([if hit[(y * sw + x) as usize] { 255 } else { 0 }]));
    // grow the changed spots a little so their edges and shadows come along, then feather
    let grown = imageops::blur(&small, 3.0).pixels().map(|p| if p.0[0] > 20 { 255u8 } else { 0 }).collect::<Vec<_>>();
    let grown = GrayImage::from_raw(sw, sh, grown).unwrap_or(small);
    let mask = imageops::blur(&imageops::resize(&grown, w, h, imageops::FilterType::Triangle), 2.0);
    for (x, y, p) in after.enumerate_pixels_mut() {
        p.0[3] = (p.0[3] as u32 * mask.get_pixel(x, y).0[0] as u32 / 255) as u8;
    }
    after
}

/// Variants generated per request; the user keeps the one that looks right.
pub const VARIANTS: u64 = 3;

/// The part of the picture sent to the model: the selection with room around it, or everything.
pub fn region(sel: Option<Area>, w: u32, h: u32) -> (u32, u32, u32, u32) {
    let Some(a) = sel else { return (0, 0, w, h) };
    let (sw, sh) = (a.x1 - a.x0, a.y1 - a.y0);
    let side = (sw.max(sh) as f32 * 1.8).max(512.0) as u32;
    let cx = (a.x0 + a.x1) / 2;
    let cy = (a.y0 + a.y1) / 2;
    let rw = side.min(w).max(sw);
    let rh = side.min(h).max(sh);
    let x0 = cx.saturating_sub(rw / 2).min(w - rw.min(w));
    let y0 = cy.saturating_sub(rh / 2).min(h - rh.min(h));
    (x0, y0, rw.min(w - x0), rh.min(h - y0))
}

#[derive(Clone)]
pub struct Out {
    img: RgbaImage,
    x: u32,
    y: u32,
    prompt: String,
}

pub struct State {
    pub open: bool,
    pub prompt: String,
    seed: u64,
    job: Option<Receiver<Result<Option<Out>, String>>>,
    installing: bool,
    /// The user clicked "delete the model" and has not confirmed yet.
    removing: bool,
    started: Option<Instant>,
    step: Arc<AtomicU64>,
    variants: Vec<(Out, egui::TextureHandle)>,
    done: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    error: String,
}

impl Default for State {
    fn default() -> Self {
        Self { open: false, prompt: String::new(), seed: 1, job: None, installing: false, removing: false, started: None, step: Arc::new(AtomicU64::new(0)), variants: Vec::new(), done: Arc::new(AtomicU64::new(0)), cancel: Arc::new(AtomicBool::new(false)), error: String::new() }
    }
}

fn gb(b: u64) -> String {
    format!("{:.1}", b as f64 / 1e9)
}

impl Pixel {
    pub fn gen_open(&mut self) {
        self.genai.open = true;
        self.genai.removing = false;
    }

    fn gen_install(&mut self, ctx: &egui::Context) {
        let (tx, rx) = channel();
        self.genai.cancel.store(false, Ordering::Relaxed);
        let (cancel, done) = (self.genai.cancel.clone(), self.genai.done.clone());
        done.store(total() - missing(), Ordering::Relaxed);
        self.genai.installing = true;
        self.genai.error.clear();
        self.genai.job = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = install(&cancel, &done).map(|_| None);
            let _ = tx.send(r);
            ctx.request_repaint();
        });
    }

    fn gen_run(&mut self, ctx: &egui::Context) {
        let (w, h) = (self.doc.width(), self.doc.height());
        let (x, y, rw, rh) = region(self.doc.selection, w, h);
        let src = imageops::crop_imm(&self.composite, x, y, rw, rh).to_image();
        let prompt = self.genai.prompt.trim().to_string();
        let seed = self.genai.seed;
        let step = self.genai.step.clone();
        let (tx, rx) = channel();
        self.genai.error.clear();
        self.genai.variants.clear();
        self.genai.started = Some(Instant::now());
        self.genai.job = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            for i in 0..VARIANTS {
                step.store(i + 1, Ordering::Relaxed);
                let r = generate(&src, &prompt, seed.wrapping_add(i)).map(|img| Some(Out { img: keep_changes(&src, img), x, y, prompt: prompt.clone() }));
                let failed = r.is_err();
                let _ = tx.send(r);
                ctx.request_repaint();
                if failed {
                    break;
                }
            }
        });
    }

    /// The selection as a soft-edged grey mask over the whole picture (white = selected).
    fn sel_mask(&self) -> Option<GrayImage> {
        let a = self.doc.selection?;
        let (w, h) = (self.doc.width(), self.doc.height());
        let m = GrayImage::from_fn(w, h, |px, py| {
            let inside = px >= a.x0 && px < a.x1 && py >= a.y0 && py < a.y1;
            Luma([match &self.doc.mask {
                Some(m) => m.get((py * w + px) as usize).copied().unwrap_or(0),
                None => if inside { 255 } else { 0 },
            }])
        });
        Some(imageops::blur(&m, 3.0))
    }

    /// Puts the generated picture on a new layer, limited to the selection when there is one.
    fn gen_place(&mut self, out: Out) {
        let (w, h) = (self.doc.width(), self.doc.height());
        let mut layer = RgbaImage::new(w, h);
        let mask = self.sel_mask();
        for (dx, dy, p) in out.img.enumerate_pixels() {
            let (px, py) = (out.x + dx, out.y + dy);
            if px >= w || py >= h {
                continue;
            }
            let a = (mask.as_ref().map_or(255, |m| m.get_pixel(px, py).0[0]) as u32 * p.0[3] as u32 / 255) as u8;
            if a > 0 {
                layer.put_pixel(px, py, Rgba([p.0[0], p.0[1], p.0[2], a]));
            }
        }
        let name: String = tf("IA : {}", &[&out.prompt]).chars().take(40).collect();
        self.doc.next_label = Some(tl("Remplissage génératif").to_string());
        self.doc.add_layer(Some(name), Some(layer));
        self.genai.seed = self.genai.seed.wrapping_add(VARIANTS);
    }

    pub fn gen_poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.genai.job else { return };
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
        loop {
            match rx.try_recv() {
                Ok(Ok(Some(out))) => {
                    let (w, h) = out.img.dimensions();
                    let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], out.img.as_raw());
                    let tex = ctx.load_texture("genfill-variant", img, egui::TextureOptions::LINEAR);
                    self.genai.variants.push((out, tex));
                }
                Ok(Ok(None)) => {}
                Ok(Err(e)) => self.genai.error = e,
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
            }
        }
        self.genai.job = None;
        self.genai.installing = false;
        self.genai.started = None;
    }

    pub fn gen_window(&mut self, ctx: &egui::Context) {
        if !self.genai.open {
            return;
        }
        let mut close = false;
        let mut action = 0u8;
        let mut pick = None;
        let busy = self.genai.job.is_some();
        let ready = !busy && ready();
        let keep = pro::sheet(ctx, "genfill", 440.0, |ui| {
            ui.label(RichText::new(tl("Remplissage génératif")).strong().size(15.0));
            let (g, p) = hardware();
            let card = match g {
                Some(g) => tf("Carte graphique : {} · {} Go de mémoire vidéo · images traitées jusqu'à {} px", &[&g.name, &gb(g.vram), &p.side]),
                None => tl("Aucune carte graphique détectée : le modèle tournera sur le processeur.").to_string(),
            };
            ui.label(RichText::new(card).size(11.5).color(FAINT));
            if p.slow {
                ui.label(RichText::new(tl("Carte un peu juste : la génération sera lente (plusieurs minutes) et en plus petite taille.")).size(11.5).color(egui::Color32::from_rgb(255, 180, 80)));
            }
            ui.add_space(4.0);
            if self.genai.installing || (!busy && !ready) {
                ui.label(RichText::new(tl("Un modèle d'IA de retouche tourne sur ce PC : rien n'est envoyé en ligne et aucun filtre ne bloque ta demande. Il faut d'abord le télécharger une fois.")).size(12.0).color(MUTED));
                ui.label(RichText::new(tl("Fonction en option : Pixel marche très bien sans. Le modèle se supprime ici quand tu veux.")).size(12.0).color(MUTED));
                ui.add_space(6.0);
                let left = missing();
                ui.label(RichText::new(tf("À télécharger : {} Go (déjà là : {} Go). Place libre conseillée : 10 Go.", &[&gb(left), &gb(total() - left)])).size(12.0));
                if self.genai.installing {
                    let d = self.genai.done.load(Ordering::Relaxed);
                    ui.add(egui::ProgressBar::new(d as f32 / total() as f32).text(tf("{} / {} Go", &[&gb(d), &gb(total())])));
                    if ui.button(tl("Interrompre (reprend plus tard)")).clicked() {
                        self.genai.cancel.store(true, Ordering::Relaxed);
                    }
                } else if pro::primary(ui, tl("Télécharger le modèle")).clicked() {
                    action = 1;
                }
            } else {
                ui.label(RichText::new(tl("Décris la retouche, par exemple « ajoute une bouteille de rhum sur la table » ou « mets des billets de dollar dans sa main ». Avec une sélection, seule la zone choisie change.")).size(12.0).color(MUTED));
                ui.add_space(6.0);
                let r = ui.add(egui::TextEdit::multiline(&mut self.genai.prompt).hint_text(tl("Ce que l'IA doit faire…")).desired_rows(3).desired_width(f32::INFINITY));
                if self.genai.prompt.is_empty() {
                    r.request_focus();
                }
                ui.label(RichText::new(if self.doc.selection.is_some() { tl("Zone : la sélection (et un peu autour pour le contexte)") } else { tl("Zone : toute l'image") }).size(11.5).color(FAINT));
                ui.add_space(6.0);
                if !self.genai.variants.is_empty() {
                    ui.label(RichText::new(tl("Choisis la variante la plus réussie (regarde bien les mains) : elle est ajoutée en nouveau calque.")).size(12.0));
                    ui.horizontal_wrapped(|ui| {
                        for (i, (_, tex)) in self.genai.variants.iter().enumerate() {
                            let size = tex.size_vec2() * (120.0 / tex.size_vec2().y.max(1.0));
                            if ui.add(egui::Button::image(egui::Image::new(egui::load::SizedTexture::new(tex.id(), size)))).on_hover_text(tf("Variante {}", &[&(i + 1)])).clicked() {
                                pick = Some(i);
                            }
                        }
                    });
                    ui.add_space(4.0);
                }
                if let Some(t) = self.genai.started {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new());
                        ui.label(RichText::new(tf("Variante {} sur {} · {} s", &[&self.genai.step.load(Ordering::Relaxed), &VARIANTS, &t.elapsed().as_secs()])).size(12.0).color(MUTED));
                    });
                } else {
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!self.genai.prompt.trim().is_empty(), egui::Button::new(tl("Générer"))).clicked() {
                            action = 2;
                        }
                        ui.label(RichText::new(tl("3 variantes à chaque fois ; relance pour en avoir d'autres.")).size(11.0).color(FAINT));
                    });
                }
            }
            if !self.genai.error.is_empty() {
                ui.add_space(4.0);
                ui.label(RichText::new(&self.genai.error).size(12.0).color(egui::Color32::from_rgb(255, 110, 90)));
            }
            ui.add_space(8.0);
            let here = if busy { 0 } else { total() - missing() };
            if here > 0 {
                if self.genai.removing {
                    ui.label(RichText::new(tf("Supprimer {} Go de ce PC ? Tu pourras retélécharger le modèle plus tard.", &[&gb(here)])).size(12.0));
                    ui.horizontal(|ui| {
                        if ui.button(tl("Supprimer")).clicked() {
                            action = 3;
                        }
                        if ui.button(tl("Annuler")).clicked() {
                            self.genai.removing = false;
                        }
                    });
                } else if ui.button(tf("Supprimer le modèle ({} Go)…", &[&gb(here)])).clicked() {
                    self.genai.removing = true;
                }
                ui.add_space(4.0);
            }
            if ui.button(tl("Fermer")).clicked() {
                close = true;
            }
        });
        if let Some(i) = pick {
            let out = self.genai.variants[i].0.clone();
            self.genai.variants.clear();
            self.gen_place(out);
        }
        match action {
            1 => self.gen_install(ctx),
            2 => self.gen_run(ctx),
            3 => {
                self.genai.removing = false;
                self.genai.error = uninstall(&dir()).err().map_or(String::new(), |e| tf("Impossible de supprimer le modèle : {}", &[&e]));
            }
            _ => {}
        }
        if close || !keep {
            self.genai.open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_sizes_are_multiples_of_16_within_the_limit() {
        assert_eq!(model_size(2000, 1333, 1024), (1024, 688));
        assert_eq!(model_size(400, 300, 1024), (1024, 768));
        let (w, h) = model_size(4000, 100, 1024);
        assert!(w <= 1024 && w % 16 == 0 && h % 16 == 0 && h >= 256);
    }

    #[test]
    fn region_keeps_context_around_the_selection_and_stays_inside() {
        let a = Area { x0: 900, y0: 600, x1: 1000, y1: 700 };
        let (x, y, w, h) = region(Some(a), 2000, 1333);
        assert!(x <= 900 && y <= 600 && x + w >= 1000 && y + h >= 700);
        assert!(w >= 512 && x + w <= 2000 && y + h <= 1333);
        assert_eq!(region(None, 2000, 1333), (0, 0, 2000, 1333));
        let edge = Area { x0: 1950, y0: 1300, x1: 2000, y1: 1333 };
        let (x, y, w, h) = region(Some(edge), 2000, 1333);
        assert!(x + w <= 2000 && y + h <= 1333 && x <= 1950 && y <= 1300);
    }

    /// GEN_INSTALL=1 downloads everything; GEN_PHOTO, GEN_PROMPT and GEN_OUT run one edit.
    #[test]
    #[ignore]
    fn real_install_and_edit() {
        if std::env::var("GEN_INSTALL").is_ok() {
            let (cancel, done) = (AtomicBool::new(false), AtomicU64::new(0));
            install(&cancel, &done).unwrap();
            assert!(ready());
        }
        if let (Ok(photo), Ok(prompt), Ok(out)) = (std::env::var("GEN_PHOTO"), std::env::var("GEN_PROMPT"), std::env::var("GEN_OUT")) {
            let img = image::open(photo).unwrap().to_rgba8();
            let t = Instant::now();
            let seed = std::env::var("GEN_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(7);
            let res = generate(&img, &prompt, seed).unwrap();
            eprintln!("GENERATED in {:.0} s", t.elapsed().as_secs_f32());
            assert_eq!(res.dimensions(), img.dimensions());
            let res = if std::env::var("GEN_KEEP").is_ok() {
                let mut base = img.clone();
                imageops::overlay(&mut base, &keep_changes(&img, res), 0, 0);
                base
            } else {
                res
            };
            res.save(out).unwrap();
        }
    }

    #[test]
    fn only_the_changed_spot_is_kept() {
        let before = RgbaImage::from_pixel(400, 300, Rgba([200, 120, 90, 255]));
        let mut after = before.clone();
        for y in 100..140 {
            for x in 200..260 {
                after.put_pixel(x, y, Rgba([20, 160, 40, 255]));
            }
        }
        after.put_pixel(10, 10, Rgba([201, 121, 91, 255]));
        let kept = keep_changes(&before, after);
        assert_eq!(kept.get_pixel(230, 120).0[3], 255);
        assert_eq!(kept.get_pixel(10, 10).0[3], 0);
        assert_eq!(kept.get_pixel(50, 250).0[3], 0);
        let restyled = RgbaImage::from_pixel(400, 300, Rgba([10, 10, 10, 255]));
        assert_eq!(keep_changes(&before, restyled).get_pixel(10, 10).0[3], 255);
    }

    #[test]
    fn uninstall_removes_the_model_and_nothing_else() {
        let d = std::env::temp_dir().join(format!("pixel-genfill-{}", std::process::id()));
        std::fs::create_dir_all(d.join("engine").join("bin")).unwrap();
        std::fs::write(d.join("engine").join("bin").join("sd-cli.exe"), b"x").unwrap();
        for p in &PARTS {
            std::fs::write(d.join(p.file), b"x").unwrap();
            std::fs::write(d.join(format!("{}.ok", p.file)), b"x").unwrap();
        }
        std::fs::write(d.join(format!("{}.part", PARTS[1].file)), b"x").unwrap();
        std::fs::write(d.join("perso.txt"), b"x").unwrap();
        uninstall(&d).unwrap();
        let left: Vec<_> = std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, ["perso.txt"]);
        std::fs::remove_file(d.join("perso.txt")).unwrap();
        uninstall(&d).unwrap();
        assert!(!d.exists());
        uninstall(&d).unwrap();
    }

    #[test]
    fn the_download_list_is_complete() {
        assert_eq!(PARTS.len(), 4);
        assert!(PARTS.iter().all(|p| p.sha256.len() == 64 && p.url.starts_with("https://")));
        assert!(total() > 7_000_000_000 && total() < 8_000_000_000);
    }
}

#[cfg(test)]
mod hw_tests {
    use super::*;

    #[test]
    fn plans_follow_video_memory() {
        const GB: u64 = 1 << 30;
        assert_eq!(plan(16 * GB), Plan { side: 1024, offload: false, slow: false });
        assert_eq!(plan(8 * GB), Plan { side: 1024, offload: true, slow: false });
        assert_eq!(plan(4 * GB), Plan { side: 768, offload: true, slow: false });
        assert!(plan(2 * GB).slow && plan(0).slow);
    }

    #[test]
    #[cfg(windows)]
    fn this_pc_has_a_graphics_card() {
        let g = gpu().expect("no graphics card found");
        eprintln!("GPU {} vendor {:#x} {} MB", g.name, g.vendor, g.vram >> 20);
        assert!(!g.name.is_empty());
    }
}
