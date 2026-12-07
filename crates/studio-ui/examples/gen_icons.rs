use resvg::{tiny_skia, usvg};

pub const APPS: [(&str, &str, &str); 10] = [
    ("pixel", "#FF4D6D", "#E0184B"),
    ("cut", "#B86BFF", "#8A2BE2"),
    ("vector", "#FFB000", "#F07800"),
    ("motion", "#3DBEF5", "#0A84D6"),
    ("lumen", "#2FD69A", "#0FA36B"),
    ("page", "#FF7A3D", "#E2461B"),
    ("sound", "#8C8CFF", "#4B3BDB"),
    ("folio", "#F2F2F2", "#C8102E"),
    ("studio", "#8B7CFF", "#2E8BFF"),
    ("clip", "#C8FF3D", "#8CD600"),
];

fn glyph(id: &str) -> (String, String) {
    let cut = r#"fill="black""#;
    match id {
        "pixel" => (
            r#"<rect x="15" y="25" width="23" height="23" rx="5" fill="white" fill-opacity="0.55"/>
<rect x="25" y="15" width="24" height="24" rx="5" fill="white"/>"#
                .into(),
            r#"<circle cx="31" cy="21.5" r="2.6" fill="black"/><path d="M27 35 L33 28 L37 32 L40 29 L46 35 Z" fill="black"/>"#.into(),
        ),
        "cut" => (
            r#"<rect x="13" y="17" width="38" height="30" rx="5" fill="white"/>"#.into(),
            format!(
                r#"<rect x="17" y="20.5" width="4.5" height="4" rx="1" {cut}/><rect x="25" y="20.5" width="4.5" height="4" rx="1" {cut}/><rect x="34.5" y="20.5" width="4.5" height="4" rx="1" {cut}/><rect x="42.5" y="20.5" width="4.5" height="4" rx="1" {cut}/>
<rect x="17" y="39.5" width="4.5" height="4" rx="1" {cut}/><rect x="25" y="39.5" width="4.5" height="4" rx="1" {cut}/><rect x="34.5" y="39.5" width="4.5" height="4" rx="1" {cut}/><rect x="42.5" y="39.5" width="4.5" height="4" rx="1" {cut}/>
<rect x="17" y="27.5" width="30" height="9" rx="2" fill="black" fill-opacity="0.35"/>
<path d="M20 52 L44 12" stroke="black" stroke-width="4.5" stroke-linecap="round"/>"#
            ),
        ),
        "vector" => (
            r#"<path d="M32 12 L45 31 Q46.5 33.5 44.8 35.8 L38 46 H26 L19.2 35.8 Q17.5 33.5 19 31 Z" fill="white"/>
<rect x="25" y="48" width="14" height="5" rx="2" fill="white"/>"#
                .into(),
            r#"<path d="M32 18 V33" stroke="black" stroke-width="3" stroke-linecap="round"/><circle cx="32" cy="35" r="3.4" fill="black"/>"#.into(),
        ),
        "motion" => (
            r#"<circle cx="39" cy="32" r="11" fill="white"/>
<path d="M16 25 H25 M12 32 H24 M17 39 H25" stroke="white" stroke-width="4" stroke-linecap="round" stroke-opacity="0.75"/>"#
                .into(),
            String::new(),
        ),
        "lumen" => {
            let mut cuts = String::new();
            for k in 0..6 {
                let a = (k as f32) * std::f32::consts::TAU / 6.0 - 0.35;
                let (x0, y0) = (32.0 + a.cos() * 7.0, 32.0 + a.sin() * 7.0);
                let b = a + 1.25;
                let (x1, y1) = (32.0 + b.cos() * 20.0, 32.0 + b.sin() * 20.0);
                cuts += &format!(r#"<path d="M{x0:.2} {y0:.2} L{x1:.2} {y1:.2}" stroke="black" stroke-width="2.4" stroke-linecap="round"/>"#);
            }
            (r#"<circle cx="32" cy="32" r="18" fill="white"/>"#.into(), cuts)
        }
        "page" => (
            r#"<path d="M19 15 Q19 12 22 12 H37 L46 21 V49 Q46 52 43 52 H22 Q19 52 19 49 Z" fill="white"/>"#.into(),
            r#"<path d="M37 12 V19 Q37 21 39 21 H46" fill="none" stroke="black" stroke-width="2.4"/>
<rect x="24" y="25" width="17" height="9" rx="2" fill="black"/>
<path d="M24 40 H41 M24 46 H35" stroke="black" stroke-width="3" stroke-linecap="round"/>"#
                .into(),
        ),
        "clip" => (
            r#"<path d="M14 23v-6a3 3 0 0 1 3-3h6M41 14h6a3 3 0 0 1 3 3v6M50 41v6a3 3 0 0 1-3 3h-6M23 50h-6a3 3 0 0 1-3-3v-6" fill="none" stroke="white" stroke-width="4.5" stroke-linecap="round" stroke-linejoin="round"/>
<circle cx="32" cy="32" r="8" fill="white"/>"#
                .into(),
            String::new(),
        ),
        "sound" => (
            r#"<path d="M17 28 V36 M24.5 22 V42 M32 15 V49 M39.5 22 V42 M47 28 V36" stroke="white" stroke-width="5" stroke-linecap="round"/>"#.into(),
            String::new(),
        ),
        "folio" => (
            r#"<path d="M18 14 Q18 11 21 11 H38 L47 20 V50 Q47 53 44 53 H21 Q18 53 18 50 Z" fill="white"/>"#.into(),
            r#"<path d="M38 11 V18 Q38 20 40 20 H47" fill="none" stroke="black" stroke-width="2.4"/>
<path d="M24 25 H39 M24 31 H41 M24 37 H34" stroke="black" stroke-width="2.6" stroke-linecap="round"/>
<path d="M23 47 C26 41 29 41 29 45 C29 48 32 42 35 43 C37 44 37 47 41 45" fill="none" stroke="black" stroke-width="2.6" stroke-linecap="round"/>"#
                .into(),
        ),
        _ => (
            r#"<rect x="17" y="17" width="13" height="13" rx="4" fill="white"/>
<rect x="34" y="17" width="13" height="13" rx="4" fill="white" fill-opacity="0.8"/>
<rect x="17" y="34" width="13" height="13" rx="4" fill="white" fill-opacity="0.8"/>
<rect x="34" y="34" width="13" height="13" rx="4" fill="white" fill-opacity="0.6"/>"#
                .into(),
            String::new(),
        ),
    }
}

fn studio_mark() -> String {
    r##"<rect x="14" y="14" width="10" height="36" rx="3" fill="#F3F0EA"/>
<rect x="27" y="14" width="23" height="10" rx="3" fill="#FF4F1F"/>
<rect x="27" y="27" width="16" height="10" rx="3" fill="#FF4F1F"/>
<rect x="27" y="40" width="23" height="10" rx="3" fill="#FF4F1F"/>"##
        .into()
}

pub fn svg(id: &str, top: &str, _bottom: &str) -> String {
    let (shape, cutouts) = glyph(id);
    let (tile, mark) = if id == "studio" {
        ("#121212".to_string(), studio_mark())
    } else {
        (
            top.to_string(),
            format!(
                r##"<mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="64" height="64"><rect width="64" height="64" fill="black"/><g>{shape}</g><g>{cutouts}</g></mask>
<rect width="64" height="64" fill="#121212" mask="url(#m)"/>"##
            ),
        )
    };
    let edge = match id {
        "studio" => r##"<rect x="2.5" y="2.5" width="59" height="59" rx="13.5" fill="none" stroke="#FFFFFF" stroke-opacity="0.16"/>"##,
        "folio" => r##"<rect x="2.5" y="2.5" width="59" height="59" rx="13.5" fill="none" stroke="#000000" stroke-opacity="0.14"/>"##,
        _ => "",
    };
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">
<defs></defs>
<rect x="2" y="2" width="60" height="60" rx="14" fill="{tile}"/>
{edge}
{mark}
</svg>"##
    )
}

fn render(svg: &str, size: u32) -> image::RgbaImage {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).unwrap();
    let mut pix = tiny_skia::Pixmap::new(size, size).unwrap();
    let s = size as f32 / 64.0;
    resvg::render(&tree, tiny_skia::Transform::from_scale(s, s), &mut pix.as_mut());
    let mut img = image::RgbaImage::new(size, size);
    for (d, p) in img.pixels_mut().zip(pix.pixels()) {
        let c = p.demultiply();
        d.0 = [c.red(), c.green(), c.blue(), c.alpha()];
    }
    img
}

fn main() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("icons");
    std::fs::create_dir_all(&dir).unwrap();
    for (id, top, bottom) in APPS {
        let s = svg(id, top, bottom);
        std::fs::write(dir.join(format!("{id}.svg")), &s).unwrap();
        render(&s, 256).save(dir.join(format!("{id}.png"))).unwrap();
        let frames: Vec<image::codecs::ico::IcoFrame> = [16, 24, 32, 48, 64, 128, 256]
            .iter()
            .map(|&n| {
                let img = render(&s, n);
                image::codecs::ico::IcoFrame::as_png(img.as_raw(), n, n, image::ExtendedColorType::Rgba8).unwrap()
            })
            .collect();
        image::codecs::ico::IcoEncoder::new(std::fs::File::create(dir.join(format!("{id}.ico"))).unwrap()).encode_images(&frames).unwrap();
    }
    println!("{} icônes écrites dans {}", APPS.len(), dir.display());
}
