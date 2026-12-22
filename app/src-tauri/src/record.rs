// Mouse recorder. Press Ctrl+Alt+R, use your mouse as you normally would, press it again.
// Saved to %APPDATA%\Tandem\recordings\mouse-<time>.json:
//   every move (with its time), every click, drag and scroll, and for each click or scroll the
//   window and the control under the cursor ("Untitled - Paint", Button "Oval").
// Only the mouse is recorded. Keys are never stored: the keyboard is watched only to notice the
// Ctrl+Alt+R shortcut. Moves made by Tandem itself are ignored, so a recording is you, not it.
use tauri::AppHandle;

pub fn start(app: AppHandle) {
    imp::start(app);
}

#[cfg(windows)]
mod imp {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::mpsc::{channel, Sender};
    use std::sync::{Mutex, OnceLock};
    use tauri::AppHandle;
    use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::HiDpi::GetDpiForSystem;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_MENU};
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetAncestor, GetCursorPos, GetMessageW, GetSystemMetrics,
        GetWindowTextW, SetCursorPos, SetWindowsHookExW, TranslateMessage, WindowFromPoint, GA_ROOT,
        KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, MSLLHOOKSTRUCT, SM_CXSCREEN, SM_CYSCREEN,
        WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
        WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP,
        WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };

    enum Msg {
        Toggle,
        Teach(i32, i32),
        SelfTest,
        TypeBox,
        Ev(Ev),
    }

    struct Ev {
        kind: &'static str,
        button: &'static str,
        x: i32,
        y: i32,
        t: u32,
        delta: i32,
    }

    static TX: OnceLock<Mutex<Sender<Msg>>> = OnceLock::new();
    static RECORDING: AtomicBool = AtomicBool::new(false);
    static LAST_MOVE: AtomicU32 = AtomicU32::new(0);
    // Holding a key makes Windows repeat it about 30 times a second: each repeat must not count as
    // another press, or recording would start and stop over and over.
    static R_HELD: AtomicBool = AtomicBool::new(false);
    static T_HELD: AtomicBool = AtomicBool::new(false);
    static SPACE_HELD: AtomicBool = AtomicBool::new(false);

    fn send(m: Msg) {
        if let Some(t) = TX.get() {
            if let Ok(tx) = t.lock() {
                let _ = tx.send(m);
            }
        }
    }

    unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        // Learn mode (teach.rs): each click of yours, left or right, is noted with what was under it.
        if code >= 0 && lparam.0 != 0 && crate::teach::active() {
            let msg = wparam.0 as u32;
            if msg == WM_LBUTTONDOWN || msg == WM_RBUTTONDOWN {
                // SAFETY: for WH_MOUSE_LL, lparam points at an MSLLHOOKSTRUCT for this call.
                let m = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
                if m.flags & 1 == 0 {
                    send(Msg::Teach(m.pt.x, m.pt.y));
                }
            }
        }
        if code >= 0 && lparam.0 != 0 && RECORDING.load(Ordering::Relaxed) {
            // SAFETY: for WH_MOUSE_LL, lparam points at an MSLLHOOKSTRUCT for this call.
            let m = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
            // Bit 0 of flags: the move was sent by a program (Tandem, a script), not a hand.
            if m.flags & 1 == 0 {
                let (kind, button): (&'static str, &'static str) = match wparam.0 as u32 {
                    WM_MOUSEMOVE => ("move", ""),
                    WM_LBUTTONDOWN => ("down", "left"),
                    WM_LBUTTONUP => ("up", "left"),
                    WM_RBUTTONDOWN => ("down", "right"),
                    WM_RBUTTONUP => ("up", "right"),
                    WM_MBUTTONDOWN => ("down", "middle"),
                    WM_MBUTTONUP => ("up", "middle"),
                    WM_MOUSEWHEEL => ("wheel", ""),
                    WM_MOUSEHWHEEL => ("hwheel", ""),
                    _ => ("", ""),
                };
                let keep = if kind == "move" {
                    // About one move every 4 ms is plenty to follow a hand.
                    let last = LAST_MOVE.load(Ordering::Relaxed);
                    let ok = m.time.wrapping_sub(last) >= 4;
                    if ok {
                        LAST_MOVE.store(m.time, Ordering::Relaxed);
                    }
                    ok
                } else {
                    !kind.is_empty()
                };
                if keep {
                    send(Msg::Ev(Ev {
                        kind,
                        button,
                        x: m.pt.x,
                        y: m.pt.y,
                        t: m.time,
                        delta: i32::from((m.mouseData >> 16) as u16 as i16),
                    }));
                }
            }
        }
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    unsafe extern "system" fn key_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 && lparam.0 != 0 {
            // SAFETY: for WH_KEYBOARD_LL, lparam points at a KBDLLHOOKSTRUCT for this call.
            let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
            let msg = wparam.0 as u32;
            let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            let up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
            // R: record the mouse. T: check that the mouse and screen numbers agree.
            if up && kb.vkCode == 0x52 {
                R_HELD.store(false, Ordering::SeqCst);
            }
            if up && kb.vkCode == 0x54 {
                T_HELD.store(false, Ordering::SeqCst);
            }
            if up && kb.vkCode == 0x20 {
                SPACE_HELD.store(false, Ordering::SeqCst);
            }
            // Ctrl+Alt+Space: open the type box.
            if down && kb.vkCode == 0x20 && kb.flags.0 & LLKHF_INJECTED.0 == 0 {
                let ctrl = unsafe { GetAsyncKeyState(i32::from(VK_CONTROL.0)) } as u16 & 0x8000 != 0;
                let alt = unsafe { GetAsyncKeyState(i32::from(VK_MENU.0)) } as u16 & 0x8000 != 0;
                if ctrl && alt {
                    if !SPACE_HELD.swap(true, Ordering::SeqCst) {
                        send(Msg::TypeBox);
                    }
                    return LRESULT(1);
                }
            }
            if down && (kb.vkCode == 0x52 || kb.vkCode == 0x54) && kb.flags.0 & LLKHF_INJECTED.0 == 0 {
                let ctrl = unsafe { GetAsyncKeyState(i32::from(VK_CONTROL.0)) } as u16 & 0x8000 != 0;
                let alt = unsafe { GetAsyncKeyState(i32::from(VK_MENU.0)) } as u16 & 0x8000 != 0;
                if ctrl && alt {
                    let held = if kb.vkCode == 0x52 { &R_HELD } else { &T_HELD };
                    // Only the first press counts; the repeats while held are swallowed quietly.
                    if !held.swap(true, Ordering::SeqCst) {
                        send(if kb.vkCode == 0x52 { Msg::Toggle } else { Msg::SelfTest });
                    }
                    // Keep the shortcut from reaching the app in front.
                    return LRESULT(1);
                }
            }
        }
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    /// The window and the control under a point, for the clicks and scrolls.
    fn describe(auto: Option<&uiautomation::UIAutomation>, x: i32, y: i32) -> (String, String, String) {
        let window = unsafe {
            let h = WindowFromPoint(POINT { x, y });
            let root = GetAncestor(h, GA_ROOT);
            let mut buf = [0u16; 200];
            let n = GetWindowTextW(if root.0.is_null() { h } else { root }, &mut buf);
            String::from_utf16_lossy(&buf[..n.max(0) as usize])
        };
        let (mut name, mut role) = (String::new(), String::new());
        if let Some(a) = auto {
            if let Ok(el) = a.element_from_point(uiautomation::types::Point::new(x, y)) {
                name = el.get_name().unwrap_or_default().chars().take(80).collect();
                role = el.get_localized_control_type().unwrap_or_default();
            }
        }
        (window, name, role)
    }

    /// Moves the pointer to nine spots, reads back where it really is, and compares the screen size
    /// Windows reports with the one the screenshot tool sees. A wrong answer here means clicks
    /// would land off target (the display zoom is not being counted properly).
    fn self_test(app: &AppHandle) {
        let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        let dpi = unsafe { GetDpiForSystem() };
        let mut back = POINT::default();
        let had_back = unsafe { GetCursorPos(&mut back) }.is_ok();
        let mut worst = 0;
        for fy in [0.1_f64, 0.5, 0.9] {
            for fx in [0.1_f64, 0.5, 0.9] {
                let (x, y) = ((f64::from(sw) * fx) as i32, (f64::from(sh) * fy) as i32);
                unsafe {
                    let _ = SetCursorPos(x, y);
                }
                std::thread::sleep(std::time::Duration::from_millis(30));
                let mut p = POINT::default();
                if unsafe { GetCursorPos(&mut p) }.is_ok() {
                    worst = worst.max((p.x - x).abs()).max((p.y - y).abs());
                }
            }
        }
        if had_back {
            unsafe {
                let _ = SetCursorPos(back.x, back.y);
            }
        }
        let shown = crate::screen::main_display();
        let mismatch = shown.map_or(false, |(w, h, _)| w as i32 != sw || h as i32 != sh);
        let zoom = dpi * 100 / 96;
        crate::live::note(&format!(
            "mouse self-test: screen {sw}x{sh} by Windows, {} by the screenshot tool, zoom {zoom}%, largest pointer error {worst} px{}",
            shown.map_or("unknown".to_string(), |(w, h, f)| format!("{w}x{h} (scale {f:.2})")),
            if mismatch { ", SIZES DISAGREE" } else { "" }
        ));
        if worst <= 1 && !mismatch {
            crate::ui::pill(
                app,
                "done",
                &format!("Mouse self-test passed: 0 px off. Screen {sw}x{sh}, zoom {zoom}%."),
                0,
            );
        } else {
            crate::ui::pill(
                app,
                "error",
                &format!("Mouse self-test: off by {worst} px, or the screen sizes disagree. See the log."),
                0,
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(3500));
        crate::ui::pill(app, "idle", "", 0);
    }

    fn save(events: &[serde_json::Value], first_t: u32) -> Result<std::path::PathBuf, String> {
        let dir = std::env::var_os("APPDATA")
            .map(|d| std::path::PathBuf::from(d).join("Tandem").join("recordings"))
            .ok_or("no APPDATA folder")?;
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let count = |k: &str| events.iter().filter(|e| e["kind"] == k).count();
        let last_t = events.last().and_then(|e| e["t"].as_u64()).unwrap_or(0);
        let doc = serde_json::json!({
            "recorded_at": secs,
            "screen": unsafe { [GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)] },
            "first_tick": first_t,
            "summary": {
                "milliseconds": last_t,
                "moves": count("move"),
                "mouse_downs": count("down"),
                "wheel_notches": count("wheel") + count("hwheel"),
            },
            "events": events,
        });
        let path = dir.join(format!("mouse-{secs}.json"));
        std::fs::write(&path, serde_json::to_vec(&doc).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        Ok(path)
    }

    pub fn start(app: AppHandle) {
        let (tx, rx) = channel::<Msg>();
        let _ = TX.set(Mutex::new(tx));
        // Collects the events, looks up what was under the cursor, and writes the file.
        std::thread::spawn(move || {
            let auto = uiautomation::UIAutomation::new().ok();
            let mut events: Vec<serde_json::Value> = Vec::new();
            let mut first: Option<u32> = None;
            while let Ok(m) = rx.recv() {
                match m {
                    Msg::SelfTest => self_test(&app),
                    Msg::Teach(x, y) => {
                        let (mut name, mut role, mut rect, mut password) = (String::new(), String::new(), None, false);
                        if let Some(a) = auto.as_ref() {
                            if let Ok(el) = a.element_from_point(uiautomation::types::Point::new(x, y)) {
                                name = el.get_name().unwrap_or_default();
                                role = el.get_localized_control_type().unwrap_or_default();
                                password = el.is_password().unwrap_or(false);
                                rect = el.get_bounding_rectangle().ok().map(|r| (r.get_left(), r.get_top(), r.get_right(), r.get_bottom()));
                            }
                        }
                        crate::teach::saw_click(x, y, &name, &role, rect, password);
                    }
                    Msg::TypeBox => crate::ui::show_typebox(&app),
                    Msg::Toggle => {
                        if !RECORDING.load(Ordering::SeqCst) {
                            events.clear();
                            first = None;
                            RECORDING.store(true, Ordering::SeqCst);
                            crate::ui::pill(
                                &app,
                                "agents",
                                "Recording your mouse. Press Ctrl+Alt+R to stop.",
                                1,
                            );
                            crate::live::note("mouse recording started");
                        } else {
                            RECORDING.store(false, Ordering::SeqCst);
                            // Anything the hook already queued is still saved.
                            while let Ok(Msg::Ev(e)) = rx.try_recv() {
                                push(&mut events, &mut first, auto.as_ref(), e);
                            }
                            match save(&events, first.unwrap_or(0)) {
                                Ok(p) => {
                                    crate::live::note(&format!(
                                        "mouse recording saved: {} ({} events)",
                                        p.display(),
                                        events.len()
                                    ));
                                    crate::ui::pill(&app, "done", "Saved your mouse recording.", 0);
                                }
                                Err(e) => {
                                    crate::live::note(&format!("mouse recording failed: {e}"));
                                    crate::ui::pill(&app, "error", "Could not save the recording.", 0);
                                }
                            }
                            std::thread::sleep(std::time::Duration::from_millis(1800));
                            crate::ui::pill(&app, "idle", "", 0);
                        }
                    }
                    Msg::Ev(e) => {
                        if RECORDING.load(Ordering::SeqCst) {
                            push(&mut events, &mut first, auto.as_ref(), e);
                        }
                    }
                }
            }
        });
        // The hooks need a thread with a message loop.
        std::thread::spawn(|| unsafe {
            let module = GetModuleHandleW(None).ok();
            let hinst = module.map(|m| windows::Win32::Foundation::HINSTANCE(m.0));
            if SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), hinst, 0).is_err()
                || SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_hook), hinst, 0).is_err()
            {
                crate::live::note("mouse recorder: could not install the mouse and keyboard hooks");
                return;
            }
            crate::live::note("mouse recorder ready: Ctrl+Alt+R records the mouse, Ctrl+Alt+T checks the mouse, Ctrl+Alt+Space opens the type box");
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
    }

    fn push(
        events: &mut Vec<serde_json::Value>,
        first: &mut Option<u32>,
        auto: Option<&uiautomation::UIAutomation>,
        e: Ev,
    ) {
        let t0 = *first.get_or_insert(e.t);
        let mut v = serde_json::json!({
            "t": e.t.wrapping_sub(t0),
            "kind": e.kind,
            "x": e.x,
            "y": e.y,
        });
        if !e.button.is_empty() {
            v["button"] = e.button.into();
        }
        if e.kind == "wheel" || e.kind == "hwheel" {
            v["delta"] = e.delta.into();
        }
        // What was under the cursor, for the moments that matter (not every tiny move).
        if e.kind != "move" {
            let (window, name, role) = describe(auto, e.x, e.y);
            v["window"] = window.into();
            v["control"] = name.into();
            v["role"] = role.into();
        }
        events.push(v);
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn start(_app: tauri::AppHandle) {}
}
