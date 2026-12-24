use crate::config::{self, EqPreset};
use crate::win_audio::{self, AudioFlow};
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
    DestroyMenu, DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW, IsWindowVisible,
    PostQuitMessage, RegisterClassW, SetForegroundWindow, ShowWindow, TrackPopupMenu,
    TranslateMessage, HICON, HMENU, HWND_MESSAGE, MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING,
    MSG, SW_HIDE, SW_RESTORE, SW_SHOW, TPM_BOTTOMALIGN, TPM_LEFTALIGN, WM_COMMAND,
    WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP, WM_USER, WNDCLASSW,
};
use windows::core::w;

const WM_TRAY_ICON: u32 = WM_USER + 1;
pub const ID_TRAY_SHOW: usize = 1001;
const ID_TRAY_EXIT: usize = 1002;
const ID_TRAY_MUTE: usize = 1003;
const ID_TRAY_REFRESH: usize = 1004;
const ID_TRAY_EQ_FLAT: usize = 1010;
const ID_TRAY_EQ_GAME: usize = 1011;
const ID_TRAY_EQ_MOVIE: usize = 1012;
const ID_TRAY_EQ_MUSIC: usize = 1013;
const ID_TRAY_EQ_CUSTOM: usize = 1014;
const ID_TRAY_OUTPUT_BASE: usize = 1200;
const ID_TRAY_CUSTOM_BASE: usize = 1300;

#[derive(Clone)]
pub enum TrayCommand {
    RefreshDevices,
    SetEq(EqPreset),
    LoadCustom(String),
}

static TRAY_COMMANDS: OnceLock<Mutex<Vec<TrayCommand>>> = OnceLock::new();
static TRAY_OUTPUTS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
static TRAY_CUSTOMS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();

fn tray_commands() -> &'static Mutex<Vec<TrayCommand>> {
    TRAY_COMMANDS.get_or_init(|| Mutex::new(Vec::new()))
}

fn tray_outputs() -> &'static Mutex<Vec<String>> {
    TRAY_OUTPUTS.get_or_init(|| Mutex::new(Vec::new()))
}

fn tray_customs() -> &'static Mutex<Vec<String>> {
    TRAY_CUSTOMS.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn take_commands() -> Vec<TrayCommand> {
    tray_commands()
        .lock()
        .map(|mut cmds| std::mem::take(&mut *cmds))
        .unwrap_or_default()
}

fn main_window_hidden() -> bool {
    unsafe {
        match FindWindowW(None, w!("RazerControl")) {
            Ok(hwnd) if !hwnd.0.is_null() => !IsWindowVisible(hwnd).as_bool(),
            _ => true,
        }
    }
}

fn apply_hidden_tray_command(command: &TrayCommand) {
    match command {
        TrayCommand::SetEq(preset) => crate::apply_tray_eq(*preset),
        TrayCommand::LoadCustom(name) => crate::apply_tray_custom(name),
        TrayCommand::RefreshDevices => {}
    }
}

fn queue_command(command: TrayCommand) {
    // Hidden windows do not run the egui frame loop, so equalizer choices would
    // otherwise wait until the window is opened again.
    if main_window_hidden() {
        apply_hidden_tray_command(&command);
    }
    if let Ok(mut cmds) = tray_commands().lock() {
        cmds.push(command);
    }
    if let Some(ctx) = TRAY_CTX.get() {
        ctx.request_repaint();
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Win32 menus stay light unless the process opts in. Follow the Light, Dark,
/// or System choice in Settings, including when that differs from Windows.
fn apply_menu_theme(hwnd: HWND) {
    let dark = crate::theme::Theme::current().dark;
    unsafe {
        use windows::core::PCSTR;
        use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};

        let Ok(module) = LoadLibraryA(PCSTR(b"uxtheme.dll\0".as_ptr())) else {
            return;
        };
        if let Some(set_mode) = GetProcAddress(module, PCSTR(135usize as *const u8)) {
            let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set_mode);
            // 2 = ForceDark, 3 = ForceLight.
            set_mode(if dark { 2 } else { 3 });
        }
        if let Some(allow_window) = GetProcAddress(module, PCSTR(133usize as *const u8)) {
            let allow_window: unsafe extern "system" fn(HWND, i32) -> i32 =
                std::mem::transmute(allow_window);
            allow_window(hwnd, if dark { 1 } else { 0 });
        }
        if let Some(refresh) = GetProcAddress(module, PCSTR(104usize as *const u8)) {
            let refresh: unsafe extern "system" fn() = std::mem::transmute(refresh);
            refresh();
        }
        if let Some(flush) = GetProcAddress(module, PCSTR(136usize as *const u8)) {
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            flush();
        }
    }
}

fn output_label(friendly: &str) -> String {
    let lower = friendly.to_ascii_lowercase();
    if lower.contains("leviathan v2 x") {
        "Leviathan V2 X".to_string()
    } else if lower.contains("kraken ultimate") {
        "Kraken Ultimate".to_string()
    } else if lower.contains("base station v2") {
        "Base Station V2".to_string()
    } else if let Some(inner) = friendly
        .strip_prefix("Speakers (")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        inner.to_string()
    } else {
        friendly.to_string()
    }
}

fn output_rank(friendly: &str) -> u8 {
    let lower = friendly.to_ascii_lowercase();
    if lower.contains("leviathan v2 x") {
        0
    } else if lower.contains("kraken ultimate") {
        1
    } else if lower.contains("base station v2") {
        2
    } else {
        3
    }
}

unsafe fn append_item(menu: HMENU, flags: windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS, id: usize, text: &str, keep: &mut Vec<Vec<u16>>) {
    let wide_text = wide(text);
    let _ = AppendMenuW(
        menu,
        flags,
        id,
        windows::core::PCWSTR(wide_text.as_ptr()),
    );
    keep.push(wide_text);
}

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
    // 32x32 1-bpp AND mask (0 = use the 32-bit alpha channel)
    let and_mask = [0u8; 128];
    let mut bgra = [0u8; 32 * 32 * 4];
    let image = image::load_from_memory(include_bytes!("../assets/icon.png"))
        .expect("Could not read assets/icon.png")
        .into_rgba8();
    let resized = image::imageops::resize(&image, 32, 32, image::imageops::FilterType::Lanczos3);
    for (x, y, pixel) in resized.enumerate_pixels() {
        let idx = ((y * 32 + x) * 4) as usize;
        bgra[idx] = pixel[2];
        bgra[idx + 1] = pixel[1];
        bgra[idx + 2] = pixel[0];
        bgra[idx + 3] = pixel[3];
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
        if let Ok(app_hwnd) = FindWindowW(None, w!("RazerControl")) {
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
            if let Ok(app_hwnd) = FindWindowW(None, w!("RazerControl")) {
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
                let mut keep = Vec::new();
                append_item(menu, MF_STRING, ID_TRAY_SHOW, "Open RazerControl", &mut keep);
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);

                let mut outputs = win_audio::list_render_endpoints().unwrap_or_default();
                outputs.sort_by(|a, b| {
                    output_rank(a)
                        .cmp(&output_rank(b))
                        .then_with(|| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()))
                });
                let current = win_audio::get_default_playback_name().unwrap_or_default();
                if let Ok(mut slot) = tray_outputs().lock() {
                    *slot = outputs.clone();
                }
                for (i, friendly) in outputs.iter().enumerate() {
                    let checked = if friendly.eq_ignore_ascii_case(&current) {
                        MF_CHECKED
                    } else {
                        Default::default()
                    };
                    append_item(
                        menu,
                        MF_STRING | checked,
                        ID_TRAY_OUTPUT_BASE + i,
                        &format!("Output: {}", output_label(friendly)),
                        &mut keep,
                    );
                }

                let leviathan = win_audio::get_endpoint_state("Leviathan V2 X", AudioFlow::Render)
                    .unwrap_or_default();
                if leviathan.found {
                    let mute_label = if leviathan.muted {
                        "Unmute Leviathan V2 X"
                    } else {
                        "Mute Leviathan V2 X"
                    };
                    append_item(menu, MF_STRING, ID_TRAY_MUTE, mute_label, &mut keep);
                }

                if leviathan.found {
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
                    if let Ok(eq_menu) = CreatePopupMenu() {
                        let cfg = config::load_config();
                        let eq_items = [
                            (ID_TRAY_EQ_FLAT, EqPreset::Flat, "Flat"),
                            (ID_TRAY_EQ_GAME, EqPreset::Game, "Game"),
                            (ID_TRAY_EQ_MOVIE, EqPreset::Movie, "Movie"),
                            (ID_TRAY_EQ_MUSIC, EqPreset::Music, "Music"),
                            (ID_TRAY_EQ_CUSTOM, EqPreset::Custom, "Custom"),
                        ];
                        for (id, preset, label) in eq_items {
                            let checked = if cfg.eq_preset == preset {
                                MF_CHECKED
                            } else {
                                Default::default()
                            };
                            append_item(eq_menu, MF_STRING | checked, id, label, &mut keep);
                        }
                        if !cfg.eq_custom_presets.is_empty() {
                            let _ = AppendMenuW(eq_menu, MF_SEPARATOR, 0, None);
                            let names: Vec<String> = cfg
                                .eq_custom_presets
                                .iter()
                                .map(|preset| preset.name.clone())
                                .collect();
                            if let Ok(mut slot) = tray_customs().lock() {
                                *slot = names.clone();
                            }
                            let selected = if cfg.eq_preset == EqPreset::Custom {
                                cfg.eq_custom_presets
                                    .iter()
                                    .position(|preset| preset.bands == cfg.custom_eq_db)
                            } else {
                                None
                            };
                            for (i, name) in names.iter().enumerate() {
                                let checked = if selected == Some(i) {
                                    MF_CHECKED
                                } else {
                                    Default::default()
                                };
                                append_item(
                                    eq_menu,
                                    MF_STRING | checked,
                                    ID_TRAY_CUSTOM_BASE + i,
                                    name,
                                    &mut keep,
                                );
                            }
                        }
                        let eq_label = wide("Equalizer");
                        let _ = AppendMenuW(
                            menu,
                            MF_POPUP,
                            eq_menu.0 as usize,
                            windows::core::PCWSTR(eq_label.as_ptr()),
                        );
                        keep.push(eq_label);
                    }
                }

                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
                append_item(menu, MF_STRING, ID_TRAY_REFRESH, "Refresh Devices", &mut keep);
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
                append_item(menu, MF_STRING, ID_TRAY_EXIT, "Exit", &mut keep);

                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = SetForegroundWindow(hwnd);
                apply_menu_theme(hwnd);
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
        } else if (ID_TRAY_OUTPUT_BASE..ID_TRAY_CUSTOM_BASE).contains(&cmd_id) {
            let index = cmd_id - ID_TRAY_OUTPUT_BASE;
            let name = tray_outputs()
                .lock()
                .ok()
                .and_then(|outputs| outputs.get(index).cloned());
            if let Some(name) = name {
                let _ = win_audio::set_default_playback_device(&name);
            }
            return LRESULT(0);
        } else if cmd_id == ID_TRAY_MUTE {
            if let Ok(state) = win_audio::get_endpoint_state("Leviathan V2 X", AudioFlow::Render) {
                if state.found {
                    let _ = win_audio::set_endpoint_mute(
                        "Leviathan V2 X",
                        AudioFlow::Render,
                        !state.muted,
                    );
                }
            }
            return LRESULT(0);
        } else if cmd_id == ID_TRAY_REFRESH {
            queue_command(TrayCommand::RefreshDevices);
            return LRESULT(0);
        } else if cmd_id == ID_TRAY_EQ_FLAT {
            queue_command(TrayCommand::SetEq(EqPreset::Flat));
            return LRESULT(0);
        } else if cmd_id == ID_TRAY_EQ_GAME {
            queue_command(TrayCommand::SetEq(EqPreset::Game));
            return LRESULT(0);
        } else if cmd_id == ID_TRAY_EQ_MOVIE {
            queue_command(TrayCommand::SetEq(EqPreset::Movie));
            return LRESULT(0);
        } else if cmd_id == ID_TRAY_EQ_MUSIC {
            queue_command(TrayCommand::SetEq(EqPreset::Music));
            return LRESULT(0);
        } else if cmd_id == ID_TRAY_EQ_CUSTOM {
            queue_command(TrayCommand::SetEq(EqPreset::Custom));
            return LRESULT(0);
        } else if cmd_id >= ID_TRAY_CUSTOM_BASE {
            let index = cmd_id - ID_TRAY_CUSTOM_BASE;
            let name = tray_customs()
                .lock()
                .ok()
                .and_then(|names| names.get(index).cloned());
            if let Some(name) = name {
                queue_command(TrayCommand::LoadCustom(name));
            }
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

        let tip: Vec<u16> = "RazerControl"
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
