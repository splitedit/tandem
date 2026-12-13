// Low-level input and window helpers. Agents prefer UI Automation (no mouse at all); these are
// the fallbacks: typing into the focused control, shortcuts, and, only when allowed, a real
// click that puts your mouse back where it was.
use std::sync::Mutex;

/// Real input goes to whatever is in front, so agents take turns with it.
pub static INPUT_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug)]
pub struct WinInfo {
    pub hwnd: isize,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[cfg(windows)]
mod imp {
    use super::WinInfo;
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS,
        KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
        MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL,
        MOUSEINPUT, MOUSE_EVENT_FLAGS, VIRTUAL_KEY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetCursorPos, GetForegroundWindow, GetWindowRect, GetWindowTextLengthW,
        GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetCursorPos,
        SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    fn hwnd(h: isize) -> HWND {
        HWND(h as *mut core::ffi::c_void)
    }

    pub fn cursor_pos() -> Option<(i32, i32)> {
        let mut p = POINT::default();
        unsafe { GetCursorPos(&mut p).ok()? };
        Some((p.x, p.y))
    }

    fn key_input(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk),
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn send(inputs: &[INPUT]) {
        if inputs.is_empty() {
            return;
        }
        unsafe {
            SendInput(inputs, std::mem::size_of::<INPUT>() as i32);
        }
    }

    pub fn dummy_key() {
        // 0xFF is an unassigned virtual key: harmless, but it stops Start from opening.
        send(&[
            key_input(0xFF, 0, KEYBD_EVENT_FLAGS(0)),
            key_input(0xFF, 0, KEYEVENTF_KEYUP),
        ]);
    }

    pub fn type_text(text: &str) {
        let mut v = Vec::new();
        for unit in text.encode_utf16() {
            v.push(key_input(0, unit, KEYEVENTF_UNICODE));
            v.push(key_input(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
        }
        send(&v);
    }

    fn vk_for(name: &str) -> Option<u16> {
        let n = name.trim().to_ascii_lowercase();
        let vk = match n.as_str() {
            "ctrl" | "control" => 0x11,
            "shift" => 0x10,
            "alt" => 0x12,
            "win" | "windows" => 0x5B,
            "enter" | "return" => 0x0D,
            "tab" => 0x09,
            "esc" | "escape" => 0x1B,
            "space" => 0x20,
            "backspace" => 0x08,
            "delete" | "del" => 0x2E,
            "home" => 0x24,
            "end" => 0x23,
            "pageup" => 0x21,
            "pagedown" => 0x22,
            "left" => 0x25,
            "up" => 0x26,
            "right" => 0x27,
            "down" => 0x28,
            _ => {
                let b = n.as_bytes();
                if b.len() == 1 && (b[0].is_ascii_alphanumeric()) {
                    u16::from(b[0].to_ascii_uppercase())
                } else if let Some(f) = n.strip_prefix('f').and_then(|d| d.parse::<u16>().ok()) {
                    if (1..=12).contains(&f) {
                        0x6F + f
                    } else {
                        return None;
                    }
                } else {
                    return None;
                }
            }
        };
        Some(vk)
    }

    /// Presses a shortcut such as "ctrl+s" or "enter".
    pub fn press_keys(combo: &str) -> Result<(), String> {
        let keys: Vec<u16> = combo
            .split('+')
            .map(|k| vk_for(k).ok_or(format!("unknown key: {k}")))
            .collect::<Result<_, _>>()?;
        let mut v = Vec::new();
        for k in &keys {
            v.push(key_input(*k, 0, KEYBD_EVENT_FLAGS(0)));
        }
        for k in keys.iter().rev() {
            v.push(key_input(*k, 0, KEYEVENTF_KEYUP));
        }
        send(&v);
        Ok(())
    }

    fn mouse_input(flags: MOUSE_EVENT_FLAGS, data: i32) -> INPUT {
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: data as _,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    pub fn click_at(x: i32, y: i32) {
        click(x, y, false, false);
    }

    /// A real mouse click (left or right, single or double) at a screen point. The mouse goes
    /// back to where you had it afterwards.
    pub fn click(x: i32, y: i32, right: bool, double: bool) {
        let back = cursor_pos();
        unsafe {
            let _ = SetCursorPos(x, y);
        }
        // Give hover effects, and the "mouse arrived" events some apps wait for, a moment.
        std::thread::sleep(std::time::Duration::from_millis(70));
        let (down, up) = if right {
            (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP)
        } else {
            (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP)
        };
        let times = if double { 2 } else { 1 };
        for i in 0..times {
            send(&[mouse_input(down, 0), mouse_input(up, 0)]);
            if i + 1 < times {
                std::thread::sleep(std::time::Duration::from_millis(70));
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(60));
        if let Some((bx, by)) = back {
            unsafe {
                let _ = SetCursorPos(bx, by);
            }
        }
    }

    /// Presses the left button at one point, moves to another in small steps like a hand, and lets go.
    /// This is how shapes and lines are drawn, sliders moved and things dragged.
    pub fn drag(x1: i32, y1: i32, x2: i32, y2: i32) {
        let back = cursor_pos();
        unsafe {
            let _ = SetCursorPos(x1, y1);
        }
        std::thread::sleep(std::time::Duration::from_millis(80));
        send(&[mouse_input(MOUSEEVENTF_LEFTDOWN, 0)]);
        std::thread::sleep(std::time::Duration::from_millis(60));
        let dist = f64::from((x2 - x1).abs().max((y2 - y1).abs()));
        let steps = ((dist / 12.0) as i32).clamp(8, 60);
        for i in 1..=steps {
            let t = f64::from(i) / f64::from(steps);
            let x = x1 + (f64::from(x2 - x1) * t).round() as i32;
            let y = y1 + (f64::from(y2 - y1) * t).round() as i32;
            unsafe {
                let _ = SetCursorPos(x, y);
            }
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
        std::thread::sleep(std::time::Duration::from_millis(60));
        send(&[mouse_input(MOUSEEVENTF_LEFTUP, 0)]);
        std::thread::sleep(std::time::Duration::from_millis(80));
        if let Some((bx, by)) = back {
            unsafe {
                let _ = SetCursorPos(bx, by);
            }
        }
    }

    /// Turns the mouse wheel over a screen point: `down` notches down (negative: up) and
    /// `right` notches right (negative: left).
    /// Turns the wheel like a hand would: small eased steps instead of jumping a whole notch at a time.
    fn wheel_smooth(flag: MOUSE_EVENT_FLAGS, notches: i32) {
        if notches == 0 {
            return;
        }
        // Whole notches only: many apps ignore the small partial ones, so nothing scrolled.
        // Browsers animate each notch themselves, so it still looks smooth.
        let one = if notches > 0 { 120 } else { -120 };
        for _ in 0..notches.abs() {
            send(&[mouse_input(flag, one)]);
            std::thread::sleep(std::time::Duration::from_millis(28));
        }
    }

    pub fn scroll_at(x: i32, y: i32, down: i32, right: i32) {
        let back = cursor_pos();
        unsafe {
            let _ = SetCursorPos(x, y);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        // Positive wheel data scrolls up, so "down" is negative.
        wheel_smooth(MOUSEEVENTF_WHEEL, -down);
        wheel_smooth(MOUSEEVENTF_HWHEEL, right);
        // Windows delivers the wheel to whatever is under the mouse when it gets round to it, so
        // moving the mouse back at once sent the scroll to the wrong place.
        std::thread::sleep(std::time::Duration::from_millis(180));
        if let Some((bx, by)) = back {
            unsafe {
                let _ = SetCursorPos(bx, by);
            }
        }
    }

    pub fn foreground() -> isize {
        unsafe { GetForegroundWindow().0 as isize }
    }

    /// Brings a window to the front and waits until Windows really did it.
    /// Returns false when focus could not be taken, so callers never type into another app.
    pub fn bring_to_front(h: isize) -> bool {
        unsafe {
            if IsIconic(hwnd(h)).as_bool() {
                let _ = ShowWindow(hwnd(h), SW_RESTORE);
            }
            // Windows only lets the process that got the last input steal focus. A harmless
            // key tap from us counts as that input, so SetForegroundWindow is allowed.
            dummy_key();
            let _ = SetForegroundWindow(hwnd(h));
        }
        for _ in 0..10 {
            if foreground() == h {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        foreground() == h
    }

    pub fn info(h: isize) -> Option<WinInfo> {
        unsafe {
            let w = hwnd(h);
            let len = GetWindowTextLengthW(w);
            let mut buf = vec![0u16; (len.max(0) as usize) + 1];
            let n = GetWindowTextW(w, &mut buf);
            let title = String::from_utf16_lossy(buf.get(..n.max(0) as usize).unwrap_or(&[]));
            let mut r = RECT::default();
            GetWindowRect(w, &mut r).ok()?;
            Some(WinInfo {
                hwnd: h,
                title,
                x: r.left,
                y: r.top,
                w: r.right - r.left,
                h: r.bottom - r.top,
            })
        }
    }

    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: lp is the &mut Vec<isize> passed to EnumWindows below, alive for the call.
        let out = unsafe { &mut *(lp.0 as *mut Vec<isize>) };
        unsafe {
            if IsWindowVisible(h).as_bool() && GetWindowTextLengthW(h) > 0 {
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, Some(&mut pid));
                if pid != GetCurrentProcessId() {
                    out.push(h.0 as isize);
                }
            }
        }
        BOOL(1)
    }

    /// Visible, titled top-level windows, front to back, not counting Tandem's own.
    pub fn windows() -> Vec<WinInfo> {
        let mut hs: Vec<isize> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&mut hs as *mut Vec<isize> as isize));
        }
        hs.into_iter()
            .filter_map(info)
            .filter(|w| w.w > 40 && w.h > 40)
            .collect()
    }
}

#[cfg(not(windows))]
mod imp {
    use super::WinInfo;
    pub fn cursor_pos() -> Option<(i32, i32)> {
        None
    }
    pub fn dummy_key() {}
    pub fn type_text(_t: &str) {}
    pub fn press_keys(_c: &str) -> Result<(), String> {
        Err("Windows only".into())
    }
    pub fn click_at(_x: i32, _y: i32) {}
    pub fn click(_x: i32, _y: i32, _right: bool, _double: bool) {}
    pub fn drag(_x1: i32, _y1: i32, _x2: i32, _y2: i32) {}
    pub fn scroll_at(_x: i32, _y: i32, _down: i32, _right: i32) {}
    pub fn foreground() -> isize {
        0
    }
    pub fn bring_to_front(_h: isize) -> bool {
        true
    }
    pub fn info(_h: isize) -> Option<WinInfo> {
        None
    }
    pub fn windows() -> Vec<WinInfo> {
        Vec::new()
    }
}

pub use imp::*;

/// Finds an open window whose title contains `hint` (any letter case).
pub fn find_window(hint: &str) -> Option<WinInfo> {
    let h = hint.trim().to_lowercase();
    if h.is_empty() {
        return None;
    }
    const BROWSERS: [&str; 6] = ["chrome", "edge", "firefox", "brave", "opera", "vivaldi"];
    let wants_browser = h.contains("browser") || BROWSERS.iter().any(|b| h.contains(*b));
    // Best match wins: exact title, then "... - App", then starts-with, then contains.
    // A browser tab that merely mentions the app name is pushed to the back, so asking for
    // "Notepad" never picks the browser window that happens to have "notepad" in its title.
    // Ties keep front-to-back order.
    windows()
        .into_iter()
        .filter(|w| w.title.to_lowercase().contains(&h))
        .min_by_key(|w| {
            let t = w.title.to_lowercase();
            let rank: i32 = if t == h {
                0
            } else if t.ends_with(&format!(" - {h}")) {
                1
            } else if t.starts_with(&h) {
                2
            } else {
                3
            };
            let last = t.rsplit(" - ").next().unwrap_or("");
            let is_browser = BROWSERS.iter().any(|b| last.contains(*b));
            rank + if is_browser && !wants_browser { 10 } else { 0 }
        })
}

/// Browsers and the apps built on them (extensions, Electron) ignore most UI Automation
/// presses, so a real mouse click is the way that actually works there.
pub fn is_browser_title(title: &str) -> bool {
    let t = title.to_lowercase();
    ["chrome", "edge", "firefox", "brave", "opera", "vivaldi"]
        .iter()
        .any(|b| t.contains(*b))
}
