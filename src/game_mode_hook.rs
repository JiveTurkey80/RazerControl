use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use std::thread;
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_F4, VK_MENU, VK_TAB};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, PostThreadMessageW, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, MSG, WH_KEYBOARD_LL,
    WM_KEYDOWN, WM_QUIT, WM_SYSKEYDOWN,
};

static BLOCK_ALT_TAB: AtomicBool = AtomicBool::new(false);
static BLOCK_ALT_F4: AtomicBool = AtomicBool::new(false);
static HOOK_THREAD_ID: AtomicU32 = AtomicU32::new(0);
static HOOK_LOCK: Mutex<()> = Mutex::new(());

unsafe extern "system" fn ll_keyboard_proc(
    n_code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if n_code >= 0 {
        let msg = wparam.0 as u32;
        if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
            let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
            let alt_down = (kb.flags.0 & LLKHF_ALTDOWN.0) != 0
                || (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0;

            if alt_down {
                if kb.vkCode == VK_TAB.0 as u32 && BLOCK_ALT_TAB.load(Ordering::Relaxed) {
                    return LRESULT(1);
                }
                if kb.vkCode == VK_F4.0 as u32 && BLOCK_ALT_F4.load(Ordering::Relaxed) {
                    return LRESULT(1);
                }
            }
        }
    }
    CallNextHookEx(None, n_code, wparam, lparam)
}

pub fn sync_hook(game_mode: bool, disable_alt_tab: bool, disable_alt_f4: bool) {
    let active_alt_tab = game_mode && disable_alt_tab;
    let active_alt_f4 = game_mode && disable_alt_f4;

    BLOCK_ALT_TAB.store(active_alt_tab, Ordering::Relaxed);
    BLOCK_ALT_F4.store(active_alt_f4, Ordering::Relaxed);

    let should_run = active_alt_tab || active_alt_f4;
    let Ok(_guard) = HOOK_LOCK.lock() else {
        return;
    };

    let current_tid = HOOK_THREAD_ID.load(Ordering::Relaxed);

    if should_run && current_tid == 0 {
        thread::spawn(|| unsafe {
            let tid = GetCurrentThreadId();
            HOOK_THREAD_ID.store(tid, Ordering::Relaxed);

            if let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), None, 0) {
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let _ = UnhookWindowsHookEx(hook);
            }

            HOOK_THREAD_ID.store(0, Ordering::Relaxed);
        });
    } else if !should_run && current_tid != 0 {
        unsafe {
            let _ = PostThreadMessageW(current_tid, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}
