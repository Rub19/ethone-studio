//! Tout ce qui parle à Windows : icône de la zone de notification, raccourcis globaux,
//! liste des processus, son de confirmation, registre (démarrage, Steam).

use std::sync::mpsc::Sender;
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ, RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW, REG_OPTION_NON_VOLATILE};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::System::Threading::{CreateMutexW, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey};
use windows::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, PWSTR, w};

const WM_TRAY: u32 = WM_APP + 1;
const WM_RELOAD: u32 = WM_APP + 2;
const WM_TIP: u32 = WM_APP + 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Short,
    Long,
    Marker,
    Calibrate,
    Screenshot,
    MicMute,
}

#[derive(Debug)]
pub enum UiEvent {
    Key(Key),
    OpenApp,
    ClipNow,
    MarkNow,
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
                5 => send(UiEvent::MarkNow),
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
        let _ = AppendMenuW(m, MF_STRING, 5, w!("Marquer le moment"));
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcInfo {
    pub pid: u32,
    pub parent_pid: u32,
    pub exe: String,
}

fn eq_wide_ascii_ci(wide: &[u16], ascii: &str) -> bool {
    let bytes = ascii.as_bytes();
    if wide.len() != bytes.len() {
        return false;
    }
    wide.iter().zip(bytes).all(|(&w, &b)| {
        u16::try_from(w).ok().and_then(|c| u8::try_from(c).ok()).is_some_and(|a| a.eq_ignore_ascii_case(&b))
    })
}

/// Processus correspondant à l'un des noms `exes` (zéro allocation pour les autres processus).
pub fn processes_matching(exes: &[&str]) -> Vec<ProcInfo> {
    let mut out = Vec::new();
    if exes.is_empty() {
        return out;
    }
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        if Process32FirstW(snap, &mut e).is_ok() {
            loop {
                let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                let slice = &e.szExeFile[..len];
                if exes.iter().any(|x| eq_wide_ascii_ci(slice, x)) {
                    out.push(ProcInfo {
                        pid: e.th32ProcessID,
                        parent_pid: e.th32ParentProcessID,
                        exe: String::from_utf16_lossy(slice),
                    });
                }
                if Process32NextW(snap, &mut e).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// Renvoie l'indice du premier exécutable de `exes` actuellement lancé (sans aucune allocation).
pub fn first_running_index(exes: &[&str]) -> Option<usize> {
    if exes.is_empty() {
        return None;
    }
    let mut best: Option<usize> = None;
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return None };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        if Process32FirstW(snap, &mut e).is_ok() {
            loop {
                let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                let slice = &e.szExeFile[..len];
                let limit = best.unwrap_or(exes.len());
                if let Some(idx) = exes[..limit].iter().position(|x| eq_wide_ascii_ci(slice, x)) {
                    best = Some(idx);
                    if idx == 0 {
                        break;
                    }
                }
                if Process32NextW(snap, &mut e).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    best
}

/// Choisit le PID racine parmi les processus correspondant à `exes` (pour capturer tout l'arbre).
pub fn pick_root_pid(procs: &[ProcInfo], exes: &[&str]) -> Option<u32> {
    let matching: Vec<&ProcInfo> = procs.iter().filter(|p| exes.iter().any(|x| x.eq_ignore_ascii_case(&p.exe))).collect();
    if matching.is_empty() {
        return None;
    }
    matching.iter().find(|p| !matching.iter().any(|other| other.pid == p.parent_pid)).or(matching.first()).map(|p| p.pid)
}

pub fn root_pid_for_exes(exes: &[&str]) -> Option<u32> {
    let procs = processes_matching(exes);
    pick_root_pid(&procs, exes)
}

/// Le programme au premier plan s'il couvre tout son écran (plein écran ou fenêtré sans bordure) :
/// nom de l'exécutable et chemin complet.
pub fn fullscreen_foreground() -> Option<(String, String)> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() || hwnd == GetShellWindow() || hwnd == GetDesktopWindow() {
            return None;
        }
        let mut r = windows::Win32::Foundation::RECT::default();
        GetWindowRect(hwnd, &mut r).ok()?;
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
            return None;
        }
        let m = mi.rcMonitor;
        if r.left > m.left || r.top > m.top || r.right < m.right || r.bottom < m.bottom {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        exe_of_pid(pid)
    }
}

/// Nom de l'exécutable et chemin complet d'un processus.
fn exe_of_pid(pid: u32) -> Option<(String, String)> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        if !ok {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        let exe = path.rsplit('\\').next()?.to_string();
        Some((exe, path))
    }
}

/// Programmes qui ont une vraie fenêtre ouverte (titre, taille raisonnable), pour en clipper un.
pub fn open_window_exes() -> Vec<String> {
    unsafe extern "system" fn cb(hwnd: HWND, lp: LPARAM) -> BOOL {
        let pids = unsafe { &mut *(lp.0 as *mut Vec<u32>) };
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || GetWindowTextLengthW(hwnd) == 0 || GetWindowLongW(hwnd, GWL_EXSTYLE) & WS_EX_TOOLWINDOW.0 as i32 != 0 {
                return true.into();
            }
            let mut r = windows::Win32::Foundation::RECT::default();
            if GetWindowRect(hwnd, &mut r).is_err() || r.right - r.left < 300 || r.bottom - r.top < 200 {
                return true.into();
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid != 0 && !pids.contains(&pid) {
                pids.push(pid);
            }
        }
        true.into()
    }
    let mut pids: Vec<u32> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut pids as *mut _ as isize));
    }
    let me = std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()));
    let mut out: Vec<String> = pids
        .into_iter()
        .filter_map(|pid| exe_of_pid(pid).map(|(e, _)| e))
        .filter(|e| {
            let low = e.to_ascii_lowercase();
            Some(&low) != me.as_ref() && !matches!(low.as_str(), "explorer.exe" | "applicationframehost.exe" | "textinputhost.exe" | "systemsettings.exe" | "shellexperiencehost.exe")
        })
        .collect();
    out.sort_by_key(|e| e.to_ascii_lowercase());
    out.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    out
}

/// Un exécutable installé par une boutique de jeux (et pas son lanceur ni son outil de plantage).
pub fn is_game_path(path: &str) -> bool {
    let p = path.to_ascii_lowercase().replace('/', "\\");
    let exe = p.rsplit('\\').next().unwrap_or_default();
    const STORES: [&str; 10] = [
        "\\steamapps\\common\\",
        "\\epic games\\",
        "\\riot games\\",
        "\\xboxgames\\",
        "\\gog galaxy\\games\\",
        "\\ubisoft game launcher\\games\\",
        "\\ea games\\",
        "\\electronic arts\\",
        "\\rockstar games\\",
        "\\battle.net\\",
    ];
    const TOOLS: [&str; 8] = ["launcher", "crash", "riotclient", "battle.net", "steamwebhelper", "unins", "setup", "wallpaper"];
    STORES.iter().any(|k| p.contains(k)) && !TOOLS.iter().any(|t| exe.contains(t))
}

#[cfg(test)]
mod game_path_tests {
    #[test]
    fn store_paths() {
        use super::is_game_path as g;
        assert!(g(r"D:\SteamLibrary\steamapps\common\ELDEN RING\Game\eldenring.exe"));
        assert!(g(r"C:\XboxGames\Forza\Content\forza.exe"));
        assert!(!g(r"C:\Riot Games\Riot Client\RiotClientServices.exe"));
        assert!(!g(r"C:\Program Files\Mozilla Firefox\firefox.exe"));
        assert!(!g(r"D:\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe"));
    }
}

/// Trouve la fenêtre principale visible associée à l'un des exécutables `exes`.
pub fn find_window_for_exes(exes: &[&str]) -> Option<isize> {
    let procs = processes_matching(exes);
    if procs.is_empty() {
        return None;
    }
    let pids: Vec<u32> = procs.iter().map(|p| p.pid).collect();
    struct Search<'a> {
        pids: &'a [u32],
        best: Option<(i64, isize)>,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lp: LPARAM) -> BOOL {
        let s = unsafe { &mut *(lp.0 as *mut Search<'_>) };
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() {
                return true.into();
            }
            let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE);
            if ex_style & WS_EX_TOOLWINDOW.0 as i32 != 0 {
                return true.into();
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if !s.pids.contains(&pid) {
                return true.into();
            }
            let mut r = windows::Win32::Foundation::RECT::default();
            if GetWindowRect(hwnd, &mut r).is_err() {
                return true.into();
            }
            let (w, h) = ((r.right - r.left) as i64, (r.bottom - r.top) as i64);
            if w < 200 || h < 150 {
                return true.into();
            }
            let title_bonus = if GetWindowTextLengthW(hwnd) > 0 { 10_000_000 } else { 0 };
            let score = w * h + title_bonus;
            if s.best.is_none_or(|(best_score, _)| score > best_score) {
                s.best = Some((score, hwnd.0 as isize));
            }
        }
        true.into()
    }
    let mut state = Search { pids: &pids, best: None };
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut state as *mut _ as isize));
    }
    state.best.map(|(_, h)| h)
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

/// Ramène au premier plan l'interface de Clip déjà ouverte, s'il y en a une.
pub fn focus_existing_ui() -> bool {
    let Some(exe) = std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())) else { return false };
    let Some(h) = find_window_for_exes(&[exe.as_str()]) else { return false };
    let hwnd = HWND(h as *mut _);
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
    true
}

/// Ouvre l'interface de Clip.
pub fn open_app() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_root_process_of_matching_exe_tree() {
        let procs = vec![
            ProcInfo { pid: 10, parent_pid: 1, exe: "explorer.exe".into() },
            ProcInfo { pid: 200, parent_pid: 100, exe: "Discord.exe".into() },
            ProcInfo { pid: 100, parent_pid: 10, exe: "Discord.exe".into() },
            ProcInfo { pid: 300, parent_pid: 200, exe: "Discord.exe".into() },
        ];
        assert_eq!(pick_root_pid(&procs, &["discord.exe"]), Some(100));
        assert_eq!(pick_root_pid(&procs, &["cs2.exe"]), None);
    }
}
