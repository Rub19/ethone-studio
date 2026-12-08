//! Petite notification par-dessus le jeu (« Clip enregistré »), sans jamais prendre le focus.
//! Rien n'est injecté dans le jeu : c'est une fenêtre transparente aux clics, au premier plan.
//! En plein écran exclusif Windows ne l'affiche pas ; le bip reste alors le seul signal.

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const W: i32 = 320;
const H: i32 = 66;

struct Text {
    title: Vec<u16>,
    sub: Vec<u16>,
}

pub fn show(title: &str, sub: &str) {
    if unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN) {
        return;
    }
    let text = Box::new(Text { title: title.encode_utf16().collect(), sub: sub.encode_utf16().collect() });
    std::thread::Builder::new().name("notification".into()).spawn(move || unsafe { run(text) }).ok();
}

unsafe fn run(text: Box<Text>) {
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("EthoneClipToast");
        let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: inst.into(), lpszClassName: class, ..Default::default() };
        RegisterClassW(&wc);

        let mon = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let (x, y) = (mi.rcMonitor.right - W - 28, mi.rcMonitor.top + 28);

        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT;
        let Ok(hwnd) = CreateWindowExW(ex, class, PCWSTR::null(), WS_POPUP, x, y, W, H, None, None, Some(inst.into()), None) else { return };
        let ptr = Box::into_raw(text);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 238, LWA_ALPHA);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(Some(hwnd), 1, 2600, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
        drop(Box::from_raw(ptr));
    }
}

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let full = RECT { left: 0, top: 0, right: W, bottom: H };
                let bg = CreateSolidBrush(rgb(24, 29, 44));
                FillRect(dc, &full, bg);
                let _ = DeleteObject(bg.into());
                let amber = CreateSolidBrush(rgb(255, 178, 63));
                FillRect(dc, &RECT { left: 0, top: 0, right: 5, bottom: H }, amber);
                let _ = DeleteObject(amber.into());
                let t = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Text);
                SetBkMode(dc, TRANSPARENT);
                let font = |size: i32, weight: i32| CreateFontW(size, 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
                let (big, small) = (font(-19, 700), font(-15, 400));
                let old = SelectObject(dc, big.into());
                SetTextColor(dc, rgb(232, 236, 246));
                let mut r = RECT { left: 20, top: 11, right: W - 14, bottom: 36 };
                DrawTextW(dc, &mut t.title.clone(), &mut r, DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
                SelectObject(dc, small.into());
                SetTextColor(dc, rgb(196, 203, 222));
                let mut r = RECT { left: 20, top: 37, right: W - 14, bottom: 58 };
                DrawTextW(dc, &mut t.sub.clone(), &mut r, DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
                SelectObject(dc, old);
                let _ = DeleteObject(big.into());
                let _ = DeleteObject(small.into());
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_TIMER => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
