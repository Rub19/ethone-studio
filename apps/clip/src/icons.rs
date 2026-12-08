//! Extraction des vraies icônes Windows (`.exe`) et mise en cache, plus style natif Windows 11 (coins arrondis DWM).

use std::path::{Path, PathBuf};
use windows::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, FindWindowW, GetIconInfo, HICON, ICONINFO, PrivateExtractIconsW};
use windows::core::PCWSTR;

/// Applique les coins arrondis et la bordure sombre Windows 11 sur la fenêtre `Clip`.
pub fn style_window(title: &str) {
    let wide: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let Ok(hwnd) = FindWindowW(None, PCWSTR(wide.as_ptr())) else { return };
        if hwnd.0.is_null() {
            return;
        }
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as *const _, 4);
        let round = DWMWCP_ROUND.0 as i32;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as *const _, 4);
        let border: u32 = 0x0032_2c28; // BGR subtil
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &border as *const _ as *const _, 4);
    }
}

pub fn cache_dir() -> PathBuf {
    crate::settings::dir().join("cache").join("game-icons")
}

pub fn cached_icon_path(key: &str) -> PathBuf {
    let clean: String = key.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    cache_dir().join(format!("{clean}-128.png"))
}

pub fn cached_banner_path(appid: u32) -> PathBuf {
    cache_dir().join(format!("steam_{appid}.jpg"))
}

/// Extrait l'icône 128 px d'un `.exe` et l'enregistre en PNG. Un `.exe` sans icône propre ne donne rien
/// (pas d'icône Windows générique).
pub fn extract_exe_icon(exe: &Path, key: &str) -> Option<PathBuf> {
    let out = cached_icon_path(key);
    if out.is_file() {
        return Some(out);
    }
    let mut name = [0u16; 260];
    let wide: Vec<u16> = exe.as_os_str().to_string_lossy().encode_utf16().collect();
    if !exe.is_file() || wide.len() >= name.len() {
        return None;
    }
    name[..wide.len()].copy_from_slice(&wide);
    unsafe {
        let mut icons = [HICON::default()];
        let n = PrivateExtractIconsW(&name, 0, 128, 128, Some(&mut icons), None, 0);
        if n == 0 || n == u32::MAX || icons[0].0.is_null() {
            return None;
        }
        let rgba = hicon_to_rgba(icons[0]);
        let _ = DestroyIcon(icons[0]);
        let (px, w, h) = rgba?;
        let _ = std::fs::create_dir_all(cache_dir());
        let img = image::RgbaImage::from_raw(w, h, px)?;
        img.save(&out).ok()?;
        Some(out)
    }
}

/// Logo d'un paquet (jeux Xbox / Microsoft Store), recopié dans le cache en PNG.
pub fn copy_logo(logo: &Path, key: &str) -> Option<PathBuf> {
    let out = cached_icon_path(key);
    if out.is_file() {
        return Some(out);
    }
    let img = image::open(logo).ok()?;
    let _ = std::fs::create_dir_all(cache_dir());
    img.thumbnail(256, 256).to_rgba8().save(&out).ok()?;
    Some(out)
}

/// Télécharge et met en cache la vignette Steam (`header.jpg`) si aucune icône locale n'est disponible.
pub fn fetch_steam_banner(appid: u32) -> Option<PathBuf> {
    let out = cached_banner_path(appid);
    if out.is_file() {
        return Some(out);
    }
    let url = format!("https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/{appid}/header.jpg");
    let res = ureq::get(&url).call().ok()?;
    if res.status() != 200 {
        return None;
    }
    let bytes = res.into_body().read_to_vec().ok()?;
    if bytes.len() < 512 {
        return None;
    }
    let _ = std::fs::create_dir_all(cache_dir());
    std::fs::write(&out, &bytes).ok()?;
    Some(out)
}

unsafe fn hicon_to_rgba(hicon: HICON) -> Option<(Vec<u8>, u32, u32)> {
    unsafe {
        let mut info = ICONINFO::default();
        if GetIconInfo(hicon, &mut info).is_err() {
            return None;
        }
        let res = read_color_bitmap(&info);
        if !info.hbmColor.is_invalid() {
            let _ = DeleteObject(info.hbmColor.into());
        }
        if !info.hbmMask.is_invalid() {
            let _ = DeleteObject(info.hbmMask.into());
        }
        res
    }
}

unsafe fn read_color_bitmap(info: &ICONINFO) -> Option<(Vec<u8>, u32, u32)> {
    unsafe {
        if info.hbmColor.is_invalid() {
            return None;
        }
        let mut bmp = BITMAP::default();
        if GetObjectW(info.hbmColor.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bmp as *mut _ as *mut _)) == 0 {
            return None;
        }
        let (w, h) = (bmp.bmWidth.max(1), bmp.bmHeight.max(1));
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let got = GetDIBits(mem, info.hbmColor, 0, h as u32, Some(buf.as_mut_ptr().cast()), &mut bmi, DIB_RGB_COLORS);
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        if got == 0 {
            return None;
        }
        let has_alpha = buf.chunks_exact(4).any(|px| px[3] != 0);
        for px in buf.chunks_exact_mut(4) {
            px.swap(0, 2);
            if !has_alpha {
                px[3] = 255;
            }
        }
        Some((buf, w as u32, h as u32))
    }
}
