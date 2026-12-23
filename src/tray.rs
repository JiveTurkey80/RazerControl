use crate::win_audio;
use eframe::egui;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::thread;
use std::time::Duration;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIcon, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW, PostQuitMessage,
    RegisterClassW, SetForegroundWindow, ShowWindow, TrackPopupMenu, TranslateMessage, HICON,
    HWND_MESSAGE, MF_SEPARATOR, MF_STRING, MSG, SW_HIDE, SW_RESTORE, SW_SHOW, TPM_BOTTOMALIGN,
    TPM_LEFTALIGN, WM_COMMAND, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP, WM_USER, WNDCLASSW,
};
use windows::core::w;

const WM_TRAY_ICON: u32 = WM_USER + 1;
pub const ID_TRAY_SHOW: usize = 1001;
const ID_TRAY_EXIT: usize = 1002;
const ID_TRAY_OUT_LEVIATHAN: usize = 1003;
const ID_TRAY_OUT_KRAKEN: usize = 1004;

static TRAY_CTX: OnceLock<egui::Context> = OnceLock::new();
static TRAY_STARTED: OnceLock<()> = OnceLock::new();
static OPEN_GATE: OnceLock<(Mutex<bool>, Condvar)> = OnceLock::new();
static HIDE_PENDING: AtomicBool = AtomicBool::new(false);

fn open_gate() -> &'static (Mutex<bool>, Condvar) {
    OPEN_GATE.get_or_init(|| (Mutex::new(false), Condvar::new()))
}

pub fn wait_until_open_requested() {
    let (lock, cvar) = open_gate();
    let mut opened = lock.lock().unwrap();
    while !*opened {
        opened = cvar.wait(opened).unwrap();
    }
}

fn build_tray_icon_pixels() -> ([u8; 128], [u8; 32 * 32 * 4]) {
    // 32x32 1-bpp AND mask (0 = use alpha/XOR)
    let and_mask = [0u8; 128];
    let mut bgra = [0u8; 32 * 32 * 4];

    for y in 0..32i32 {
        for x in 0..32i32 {
            let idx = ((y * 32 + x) * 4) as usize;
            let dx = x - 16;
            let dy = y - 16;
            let dist2 = dx * dx + dy * dy;

            // Dark circle with bright Razer green ring & center dot
            let (b, g, r, a) = if dist2 <= 100 {
                if dist2 >= 49 {
                    (44, 214, 68, 255) // Razer green ring
                } else if dist2 <= 16 {
                    (44, 214, 68, 255) // Razer green core
                } else {
                    (24, 26, 28, 255) // Dark inner ring
                }
            } else if dist2 <= 196 {
                (24, 26, 28, 255) // Dark outer badge
            } else {
                (0, 0, 0, 0) // Transparent corner
            };

            bgra[idx] = b;
            bgra[idx + 1] = g;
            bgra[idx + 2] = r;
            bgra[idx + 3] = a;
        }
    }

    (and_mask, bgra)
}

fn restore_window() {
    // Wake the main thread if eframe hasn't been created yet (--minimized startup).
    {
        let (lock, cvar) = open_gate();
        if let Ok(mut opened) = lock.lock() {
            *opened = true;
            cvar.notify_all();
        }
    }

    // IMPORTANT: Make the HWND visible via Win32 FIRST before calling ctx.request_repaint().
    // In eframe 0.29.1, calling request_redraw on an invisible HWND leaves winit stuck in
    // ControlFlow::Poll because Windows never sends WM_PAINT to hidden windows.
    unsafe {
        if let Ok(app_hwnd) = FindWindowW(None, w!("Razer Functional Control (No RGB)")) {
            if !app_hwnd.0.is_null() {
                let _ = ShowWindow(app_hwnd, SW_SHOW);
                let _ = ShowWindow(app_hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(app_hwnd);
            }
        }
    }
    if let Some(ctx) = TRAY_CTX.get() {
        ctx.request_repaint();
    }
}

/// Hides the window via Win32 after the current egui frame settles into ControlFlow::Wait,
/// avoiding eframe 0.29.1's invisible-window ControlFlow::Poll 100% single-core spin.
pub fn hide_window_to_tray() {
    if HIDE_PENDING.swap(true, Ordering::SeqCst) {
        return;
    }
    thread::spawn(|| {
        thread::sleep(Duration::from_millis(80));
        unsafe {
            if let Ok(app_hwnd) = FindWindowW(None, w!("Razer Functional Control (No RGB)")) {
                if !app_hwnd.0.is_null() {
                    let _ = ShowWindow(app_hwnd, SW_HIDE);
                }
            }
        }
        HIDE_PENDING.store(false, Ordering::SeqCst);
    });
}

fn exit_app(hwnd: HWND) {
    remove_tray_icon(hwnd);
    if let Some(ctx) = TRAY_CTX.get() {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        ctx.request_repaint();
    }
    unsafe {
        PostQuitMessage(0);
    }
    std::process::exit(0);
}

fn remove_tray_icon(hwnd: HWND) {
    unsafe {
        let mut nid = NOTIFYICONDATAW::default();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_TRAY_ICON {
        let event = (lparam.0 as u32) & 0xFFFF;
        if event == WM_LBUTTONUP || event == WM_LBUTTONDBLCLK {
            restore_window();
            return LRESULT(0);
        } else if event == WM_RBUTTONUP {
            if let Ok(menu) = CreatePopupMenu() {
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    ID_TRAY_SHOW,
                    w!("Open Razer Functional Control"),
                );
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    ID_TRAY_OUT_LEVIATHAN,
                    w!("Output: Leviathan V2 X"),
                );
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    ID_TRAY_OUT_KRAKEN,
                    w!("Output: Kraken Ultimate"),
                );
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
                let _ = AppendMenuW(menu, MF_STRING, ID_TRAY_EXIT, w!("Exit"));

                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = SetForegroundWindow(hwnd);
                let _ = TrackPopupMenu(
                    menu,
                    TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                    pt.x,
                    pt.y,
                    0,
                    hwnd,
                    None,
                );
                let _ = DestroyMenu(menu);
            }
            return LRESULT(0);
        }
    } else if msg == WM_COMMAND {
        let cmd_id = wparam.0 & 0xFFFF;
        if cmd_id == ID_TRAY_SHOW {
            restore_window();
            return LRESULT(0);
        } else if cmd_id == ID_TRAY_OUT_LEVIATHAN {
            let _ = win_audio::set_default_playback_device("Leviathan V2 X");
            return LRESULT(0);
        } else if cmd_id == ID_TRAY_OUT_KRAKEN {
            let _ = win_audio::set_default_playback_device("Kraken Ultimate");
            return LRESULT(0);
        } else if cmd_id == ID_TRAY_EXIT {
            exit_app(hwnd);
            return LRESULT(0);
        }
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}

pub fn attach_egui_ctx(ctx: &egui::Context) {
    let _ = TRAY_CTX.set(ctx.clone());
}

pub fn init_tray() {
    if TRAY_STARTED.set(()).is_err() {
        return;
    }

    thread::spawn(|| unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class_name = w!("RazerFuncCtrlTrayClass");

        let wc = WNDCLASSW {
            lpfnWndProc: Some(tray_wnd_proc),
            hInstance: hinstance,
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            Default::default(),
            class_name,
            w!("RazerFuncCtrlTray"),
            Default::default(),
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            None,
            hinstance,
            None,
        )
        .unwrap_or_default();

        if hwnd.0.is_null() {
            return;
        }

        let (and_mask, bgra) = build_tray_icon_pixels();
        let hicon: HICON = CreateIcon(
            hinstance,
            32,
            32,
            1,
            32,
            and_mask.as_ptr(),
            bgra.as_ptr(),
        )
        .unwrap_or_default();

        let mut nid = NOTIFYICONDATAW::default();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY_ICON;
        nid.hIcon = hicon;

        let tip: Vec<u16> = "Razer Functional Control"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let copy_len = tip.len().min(nid.szTip.len());
        nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);

        let _ = Shell_NotifyIconW(NIM_ADD, &nid);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        remove_tray_icon(hwnd);
        if !hicon.0.is_null() {
            let _ = DestroyIcon(hicon);
        }
    });
}
