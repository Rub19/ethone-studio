//! Tout ce qui parle à Windows : icône de la zone de notification, raccourcis globaux,
//! liste des processus, son de confirmation, registre (démarrage, Steam).

use std::sync::mpsc::Sender;
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ, RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW, REG_OPTION_NON_VOLATILE};
use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CreateMutexW, OpenProcess, PROCESS_SET_INFORMATION, SetPriorityClass};
use windows::Win32::UI::Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey};
use windows::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const WM_TRAY: u32 = WM_APP + 1;
const WM_RELOAD: u32 = WM_APP + 2;
const WM_TIP: u32 = WM_APP + 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Short,
    Long,
    Marker,
    Calibrate,
}

#[derive(Debug)]
pub enum UiEvent {
    Key(Key),
    OpenApp,
    ClipNow,
    TogglePause,
    Quit,
}

/// Seule instance de l'agent ? Garde le verrou tant que la valeur vit.
pub struct Single(HANDLE);

impl Single {
    pub fn acquire() -> Option<Self> {
        let h = unsafe { CreateMutexW(None, true, w!("Local\\EthoneClipAgent")) }.ok()?;
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe {
                let _ = CloseHandle(h);
            }
            return None;
        }
        Some(Self(h))
    }
}

impl Drop for Single {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// « Ctrl+Alt+F9 » → modificateurs et touche virtuelle.
pub fn parse_hotkey(s: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut mods = MOD_NOREPEAT;
    let mut vk = None;
    for part in s.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "alt" => mods |= MOD_ALT,
            "shift" | "maj" => mods |= MOD_SHIFT,
            "win" => mods |= MOD_WIN,
            k => vk = Some(vk_of(k)?),
        }
    }
    Some((mods, vk?))
}

fn vk_of(k: &str) -> Option<u32> {
    if let Some(n) = k.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)) {
        return Some(0x70 + n - 1);
    }
    let b = k.as_bytes();
    if b.len() == 1 && (b[0].is_ascii_alphanumeric()) {
        return Some(u32::from(b[0].to_ascii_uppercase()));
    }
    Some(match k {
        "pause" => 0x13,
        "inser" | "insert" => 0x2d,
        "début" | "home" => 0x24,
        "fin" | "end" => 0x23,
        "pgup" | "pageup" => 0x21,
        "pgdn" | "pagedown" => 0x22,
        "printscreen" | "impr" => 0x2c,
        "scrolllock" => 0x91,
        k if k.starts_with("num") => 0x60 + k[3..].parse::<u32>().ok().filter(|n| *n <= 9)?,
        _ => return None,
    })
}

struct WinState {
    tx: Sender<UiEvent>,
    keys: Vec<(Key, String)>,
}

static mut STATE: Option<WinState> = None;

fn state() -> Option<&'static WinState> {
    unsafe { (*std::ptr::addr_of!(STATE)).as_ref() }
}

/// Fenêtre cachée qui reçoit les raccourcis et les clics sur l'icône. Renvoie son handle.
pub fn spawn(tx: Sender<UiEvent>, keys: Vec<(Key, String)>) -> Option<isize> {
    let (htx, hrx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("fenetre".into())
        .spawn(move || unsafe {
            STATE = Some(WinState { tx, keys });
            let inst = GetModuleHandleW(None).unwrap_or_default();
            let class = w!("EthoneClipAgent");
            let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: inst.into(), lpszClassName: class, ..Default::default() };
            RegisterClassW(&wc);
            let Ok(hwnd) = CreateWindowExW(WINDOW_EX_STYLE(0), class, w!("Ethone Clip"), WINDOW_STYLE(0), 0, 0, 0, 0, None, None, Some(inst.into()), None) else {
                let _ = htx.send(None);
                return;
            };
            register_keys(hwnd);
            tray(hwnd, NIM_ADD, "Ethone Clip · en veille");
            let _ = htx.send(Some(hwnd.0 as isize));
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            tray(hwnd, NIM_DELETE, "");
        })
        .ok()?;
    hrx.recv().ok().flatten()
}

unsafe fn register_keys(hwnd: HWND) {
    let Some(st) = state() else { return };
    for (i, (_, combo)) in st.keys.iter().enumerate() {
        unsafe {
            let _ = UnregisterHotKey(Some(hwnd), i as i32 + 1);
        }
        if let Some((m, vk)) = parse_hotkey(combo) {
            unsafe {
                let _ = RegisterHotKey(Some(hwnd), i as i32 + 1, m, vk);
            }
        }
    }
}

/// Nouveaux raccourcis (après un changement de réglages).
pub fn reload_keys(hwnd: isize, keys: Vec<(Key, String)>) {
    unsafe {
        if let Some(st) = (*std::ptr::addr_of_mut!(STATE)).as_mut() {
            st.keys = keys;
        }
        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_RELOAD, WPARAM(0), LPARAM(0));
    }
}

/// Texte de l'infobulle de l'icône.
pub fn set_tip(hwnd: isize, text: &str) {
    TIP_SHARED.lock().map(|mut t| *t = text.to_string()).ok();
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_TIP, WPARAM(0), LPARAM(0));
    }
}

static TIP_SHARED: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

unsafe fn tray(hwnd: HWND, op: windows::Win32::UI::Shell::NOTIFY_ICON_MESSAGE, tip: &str) {
    let mut nid = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP, uCallbackMessage: WM_TRAY, ..Default::default() };
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        // L'icône de l'exécutable (ressource 1, posée par winresource).
        nid.hIcon = LoadIconW(Some(inst.into()), PCWSTR(1 as _)).or_else(|_| LoadIconW(None, IDI_APPLICATION)).unwrap_or_default();
    }
    let t: Vec<u16> = tip.encode_utf16().take(127).collect();
    nid.szTip[..t.len()].copy_from_slice(&t);
    unsafe {
        let _ = Shell_NotifyIconW(op, &nid);
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let send = |e: UiEvent| {
        if let Some(st) = state() {
            let _ = st.tx.send(e);
        }
    };
    match msg {
        WM_HOTKEY => {
            if let Some(st) = state()
                && let Some((k, _)) = st.keys.get(wp.0.wrapping_sub(1))
            {
                send(UiEvent::Key(*k));
            }
            LRESULT(0)
        }
        WM_RELOAD => {
            unsafe { register_keys(hwnd) };
            LRESULT(0)
        }
        WM_TIP => {
            let tip = TIP_SHARED.lock().map(|t| t.clone()).unwrap_or_default();
            unsafe { tray(hwnd, NIM_MODIFY, &tip) };
            LRESULT(0)
        }
        WM_TRAY => {
            match lp.0 as u32 {
                WM_LBUTTONDBLCLK | WM_LBUTTONUP => send(UiEvent::OpenApp),
                WM_RBUTTONUP | WM_CONTEXTMENU => unsafe { menu(hwnd) },
                _ => {}
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            match wp.0 & 0xffff {
                1 => send(UiEvent::OpenApp),
                2 => send(UiEvent::ClipNow),
                3 => send(UiEvent::TogglePause),
                4 => send(UiEvent::Quit),
                _ => {}
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

unsafe fn menu(hwnd: HWND) {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(m, MF_STRING, 1, w!("Ouvrir Ethone Clip"));
        let _ = AppendMenuW(m, MF_STRING, 2, w!("Clipper les 30 dernières secondes"));
        let _ = AppendMenuW(m, MF_STRING, 3, w!("Pause / reprendre"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(m, MF_STRING, 4, w!("Quitter"));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(m, TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, Some(0), hwnd, None);
        let _ = DestroyMenu(m);
    }
}

/// Noms des exécutables en cours (« cs2.exe »…).
pub fn running_exes() -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        if Process32FirstW(snap, &mut e).is_ok() {
            loop {
                let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                out.push(String::from_utf16_lossy(&e.szExeFile[..len]));
                if Process32NextW(snap, &mut e).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// Le jeu passe avant l'enregistreur.
pub fn lower_priority(child: &std::process::Child) {
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SET_INFORMATION, false, child.id()) {
            let _ = SetPriorityClass(h, BELOW_NORMAL_PRIORITY_CLASS);
            let _ = CloseHandle(h);
        }
    }
}

/// Petit « bip » de confirmation, généré une fois (deux notes courtes, 80 ms).
pub fn beep() {
    static SOUND: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let wav = SOUND.get_or_init(|| {
        let rate = 44_100u32;
        let mut s = Vec::new();
        for (f, ms) in [(880.0f32, 45u32), (1320.0, 55)] {
            let n = rate * ms / 1000;
            for i in 0..n {
                let t = i as f32 / rate as f32;
                let env = (1.0 - i as f32 / n as f32).powi(2);
                s.push(((t * f * std::f32::consts::TAU).sin() * env * 0.25 * 32767.0) as i16);
            }
        }
        crate::ring::wav(&s, rate, 1)
    });
    unsafe {
        let _ = PlaySoundW(PCWSTR(wav.as_ptr() as *const u16), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
}

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

/// Lancer l'agent à l'ouverture de session.
pub fn set_autostart(on: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    unsafe {
        if on {
            let value = format!("\"{}\" --agent", exe.display());
            let _ = set_string(HKEY_CURRENT_USER, RUN_KEY, w!("EthoneClip"), &value);
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("EthoneClip"));
        }
    }
}

/// Liens ethone-clip://… (depuis clip.ethone.dev) ouverts par clip.exe.
pub fn register_protocol() {
    let Ok(exe) = std::env::current_exe() else { return };
    unsafe {
        let _ = set_string(HKEY_CURRENT_USER, w!("Software\\Classes\\ethone-clip"), PCWSTR::null(), "URL:Ethone Clip");
        let _ = set_string(HKEY_CURRENT_USER, w!("Software\\Classes\\ethone-clip"), w!("URL Protocol"), "");
        let _ = set_string(HKEY_CURRENT_USER, w!("Software\\Classes\\ethone-clip\\shell\\open\\command"), PCWSTR::null(), &format!("\"{}\" --link \"%1\"", exe.display()));
    }
}

unsafe fn set_string(root: HKEY, path: PCWSTR, name: PCWSTR, value: &str) -> windows::core::Result<()> {
    let mut key = HKEY::default();
    unsafe {
        RegCreateKeyExW(root, path, None, None, REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut key, None).ok()?;
        let wide: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
        let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
        let r = RegSetValueExW(key, name, None, REG_SZ, Some(bytes)).ok();
        let _ = RegCloseKey(key);
        r
    }
}

/// Dossier d'installation de Steam (pour CS2 et Dota 2).
pub fn steam_path() -> Option<std::path::PathBuf> {
    unsafe {
        let mut key = HKEY::default();
        RegOpenKeyExW(HKEY_CURRENT_USER, w!("Software\\Valve\\Steam"), None, KEY_READ, &mut key).ok().ok()?;
        let mut buf = [0u16; 512];
        let mut len = (buf.len() * 2) as u32;
        let r = RegGetValueW(key, PCWSTR::null(), w!("SteamPath"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut len));
        let _ = RegCloseKey(key);
        r.ok().ok()?;
        let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
        Some(std::path::PathBuf::from(String::from_utf16_lossy(&buf[..n]).replace('/', "\\")))
    }
}

/// Ouvre l'interface de Clip.
pub fn open_app() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).spawn();
    }
}
