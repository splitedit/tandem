// Hold the Windows key on its own to talk. A quick tap still opens Start, and Windows-key
// shortcuts (Win+E, Win+D...) still work: listening only starts after the key has been held
// alone for HOLD_MS, and when it was, a dummy key is sent before the release so Start stays shut.
// Esc stops every agent.
use crate::state::Shared;
use std::sync::Arc;
use tauri::AppHandle;

pub const HOLD_MS: u64 = 350;

#[derive(Debug, Clone, Copy)]
pub enum Key {
    /// The Windows key has been held alone long enough: start listening.
    Press,
    /// Released after listening: send what was said.
    Release,
    /// Another key joined in (a Windows shortcut): drop the recording.
    Cancel,
    Escape,
}

pub fn start(app: AppHandle, shared: Arc<Shared>) {
    let (tx, rx) = std::sync::mpsc::channel::<Key>();
    imp::install(tx);
    std::thread::spawn(move || {
        while let Ok(k) = rx.recv() {
            // The Windows key does nothing for Tandem until setup is finished.
            if !crate::hover::ready() {
                continue;
            }
            crate::flow::on_key(&app, &shared, k);
        }
    });
}

#[cfg(windows)]
mod imp {
    use super::{Key, HOLD_MS};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::mpsc::Sender;
    use std::sync::{Mutex, OnceLock};
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_LWIN, VK_RWIN};
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage,
        KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_SYSKEYDOWN,
    };

    static TX: OnceLock<Mutex<Sender<Key>>> = OnceLock::new();
    static WIN_DOWN: AtomicBool = AtomicBool::new(false);
    static OTHER: AtomicBool = AtomicBool::new(false);
    static ACTIVE: AtomicBool = AtomicBool::new(false);
    static DOWN_AT: AtomicU64 = AtomicU64::new(0);
    static EPOCH: OnceLock<std::time::Instant> = OnceLock::new();

    fn now_ms() -> u64 {
        EPOCH
            .get_or_init(std::time::Instant::now)
            .elapsed()
            .as_millis() as u64
    }

    fn send(k: Key) {
        if let Some(m) = TX.get() {
            if let Ok(tx) = m.lock() {
                let _ = tx.send(k);
            }
        }
    }

    unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 && lparam.0 != 0 {
            // SAFETY: for WH_KEYBOARD_LL, lparam points at a KBDLLHOOKSTRUCT for this call.
            let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
            let injected = kb.flags.0 & LLKHF_INJECTED.0 != 0;
            let msg = wparam.0 as u32;
            let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            let vk = kb.vkCode;
            let is_win = vk == u32::from(VK_LWIN.0) || vk == u32::from(VK_RWIN.0);
            if !injected {
                if is_win {
                    if down {
                        if !WIN_DOWN.swap(true, Ordering::SeqCst) {
                            DOWN_AT.store(now_ms(), Ordering::SeqCst);
                            OTHER.store(false, Ordering::SeqCst);
                        }
                    } else {
                        WIN_DOWN.store(false, Ordering::SeqCst);
                        if ACTIVE.swap(false, Ordering::SeqCst) {
                            // Keep Start from opening: a key "between" Win down and up cancels it.
                            crate::input::dummy_key();
                            send(Key::Release);
                        }
                    }
                } else if down {
                    if vk == u32::from(VK_ESCAPE.0) {
                        send(Key::Escape);
                    }
                    if WIN_DOWN.load(Ordering::SeqCst) {
                        OTHER.store(true, Ordering::SeqCst);
                        if ACTIVE.swap(false, Ordering::SeqCst) {
                            send(Key::Cancel);
                        }
                    }
                }
            }
        }
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    pub fn install(tx: Sender<Key>) {
        let _ = TX.set(Mutex::new(tx));
        // Watches for "held alone long enough".
        std::thread::spawn(|| loop {
            std::thread::sleep(std::time::Duration::from_millis(30));
            if WIN_DOWN.load(Ordering::SeqCst)
                && !OTHER.load(Ordering::SeqCst)
                && !ACTIVE.load(Ordering::SeqCst)
                && now_ms().saturating_sub(DOWN_AT.load(Ordering::SeqCst)) >= HOLD_MS
                && crate::hover::hold_to_talk()
                && crate::hover::ready()
            {
                ACTIVE.store(true, Ordering::SeqCst);
                send(Key::Press);
            }
        });
        // The hook needs its own thread with a message loop.
        std::thread::spawn(|| unsafe {
            let module = GetModuleHandleW(None).ok();
            let hinst = module.map(|m| windows::Win32::Foundation::HINSTANCE(m.0));
            if SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), hinst, 0).is_err() {
                eprintln!("Tandem: could not install the keyboard hook");
                return;
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
    }
}

// macOS: hold Command alone. Linux: hold Super alone.
#[cfg(target_os = "macos")]
#[path = "hotkey_mac.rs"]
mod imp;
#[cfg(target_os = "linux")]
#[path = "hotkey_linux.rs"]
mod imp;
