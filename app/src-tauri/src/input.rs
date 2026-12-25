// Low-level input and window helpers. Agents prefer UI Automation (no mouse at all); these are
// the fallbacks: typing into the focused control, shortcuts, and, only when allowed, a real
// click that puts your mouse back where it was.
use std::sync::Mutex;

/// Real input goes to whatever is in front, so agents take turns with it.
pub static INPUT_LOCK: Mutex<()> = Mutex::new(());

/// Fast mouse (Settings): the pointer jumps straight to the target instead of gliding like a hand.
pub static FAST_MOUSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn fast_mouse() -> bool {
    FAST_MOUSE.load(std::sync::atomic::Ordering::Relaxed)
}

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
        EnumWindows, GetAncestor, GetClassNameW, GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindow,
        GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
        IsWindow, IsWindowVisible, SetCursorPos, SetForegroundWindow, ShowWindow, SystemParametersInfoW,
        WindowFromPoint, GA_ROOT, GWL_EXSTYLE, GWL_STYLE, GW_OWNER, SM_CXSCREEN, SM_CYSCREEN, SPI_GETWORKAREA,
        SW_RESTORE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WS_EX_TOPMOST, WS_POPUP,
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
            "minus" | "-" => 0xBD,
            "equal" | "equals" | "=" | "plus" => 0xBB,
            "comma" | "," => 0xBC,
            "period" | "." => 0xBE,
            "slash" | "/" => 0xBF,
            "backquote" | "`" => 0xC0,
            "bracketleft" | "[" => 0xDB,
            "bracketright" | "]" => 0xDD,
            "insert" => 0x2D,
            "printscreen" => 0x2C,
            "volumeup" => 0xAF,
            "volumedown" => 0xAE,
            "volumemute" | "mute" => 0xAD,
            "playpause" => 0xB3,
            "nexttrack" => 0xB0,
            "prevtrack" => 0xB1,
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

    /// How a hand moves, in one place. The first numbers are sensible starting values; they are
    /// replaced with the figures measured from real recordings (Ctrl+Alt+R, see record.rs), so that
    /// Tandem's mouse behaves like a person's: it travels to the target, rests on it, then presses
    /// and holds for a real moment instead of tapping for zero milliseconds.
    mod feel {
        /// Travel to a target: shortest and longest, and how often the pointer is moved on the way.
        pub const GLIDE_MIN_MS: u64 = 110;
        pub const GLIDE_MAX_MS: u64 = 380;
        pub const GLIDE_PER_PX_MS: f64 = 0.30;
        pub const GLIDE_STEP_MS: u64 = 8;
        /// How far a path bows sideways, as a share of its length, and its cap in pixels.
        pub const ARC: f64 = 0.04;
        pub const ARC_MAX_PX: f64 = 16.0;
        /// Rest on the target before pressing, so hover effects and "mouse arrived" events happen.
        pub const HOVER_MS: u64 = 90;
        /// How long the button stays down for a click.
        pub const HOLD_MS: u64 = 65;
        /// Gap between the two clicks of a double click.
        pub const DOUBLE_GAP_MS: u64 = 85;
        /// After letting go, before anything else happens.
        pub const SETTLE_MS: u64 = 90;
        /// Drags: pause after pressing before moving, and after arriving before letting go.
        pub const DRAG_HOLD_MS: u64 = 90;
        pub const DRAG_END_MS: u64 = 70;
        pub const DRAG_STEP_MS: u64 = 10;
    }

    fn sleep_ms(ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }

    /// Slow at the start and end, quick in the middle, like a hand.
    fn ease(t: f64) -> f64 {
        t * t * (3.0 - 2.0 * t)
    }

    /// Moves the pointer to a point along a gentle curve, in small eased steps, so apps see a real
    /// stream of mouse moves arrive instead of the pointer teleporting.
    fn glide_to(x: i32, y: i32) {
        if super::fast_mouse() {
            unsafe {
                let _ = SetCursorPos(x, y);
            }
            return;
        }
        let Some((sx, sy)) = cursor_pos() else {
            unsafe {
                let _ = SetCursorPos(x, y);
            }
            return;
        };
        let (dx, dy) = (f64::from(x - sx), f64::from(y - sy));
        let dist = (dx * dx + dy * dy).sqrt();
        if dist < 3.0 {
            unsafe {
                let _ = SetCursorPos(x, y);
            }
            return;
        }
        let ms = (feel::GLIDE_MIN_MS as f64 + dist * feel::GLIDE_PER_PX_MS)
            .clamp(feel::GLIDE_MIN_MS as f64, feel::GLIDE_MAX_MS as f64);
        let steps = ((ms / feel::GLIDE_STEP_MS as f64) as i32).max(6);
        // A sideways bow, strongest in the middle and zero at both ends, so the pointer still
        // arrives exactly on the target.
        let bow = (dist * feel::ARC).min(feel::ARC_MAX_PX);
        let (nx, ny) = (-dy / dist, dx / dist);
        for i in 1..=steps {
            let t = f64::from(i) / f64::from(steps);
            let e = ease(t);
            let side = bow * (std::f64::consts::PI * t).sin();
            let px = f64::from(sx) + dx * e + nx * side;
            let py = f64::from(sy) + dy * e + ny * side;
            let (px, py) = if i == steps { (f64::from(x), f64::from(y)) } else { (px, py) };
            unsafe {
                let _ = SetCursorPos(px.round() as i32, py.round() as i32);
            }
            sleep_ms(feel::GLIDE_STEP_MS);
        }
    }

    /// A real mouse click (left or right, single or double) at a screen point: the pointer travels
    /// there, rests a moment, presses, holds, lets go. The mouse goes back to where you had it afterwards.
    pub fn click(x: i32, y: i32, right: bool, double: bool) {
        crate::ui::make_way(x, y);
        let back = cursor_pos();
        glide_to(x, y);
        sleep_ms(if super::fast_mouse() { 25 } else { feel::HOVER_MS });
        let (down, up) = if right {
            (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP)
        } else {
            (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP)
        };
        let times = if double { 2 } else { 1 };
        for i in 0..times {
            send(&[mouse_input(down, 0)]);
            sleep_ms(feel::HOLD_MS);
            send(&[mouse_input(up, 0)]);
            if i + 1 < times {
                sleep_ms(feel::DOUBLE_GAP_MS);
            }
        }
        sleep_ms(feel::SETTLE_MS);
        if let Some((bx, by)) = back {
            unsafe {
                let _ = SetCursorPos(bx, by);
            }
        }
    }

    /// Presses the left button at one point, moves to another in small eased steps like a hand, and lets go.
    /// This is how shapes and lines are drawn, sliders moved and things dragged.
    pub fn drag(x1: i32, y1: i32, x2: i32, y2: i32) {
        crate::ui::make_way(x1, y1);
        crate::ui::make_way(x2, y2);
        let back = cursor_pos();
        glide_to(x1, y1);
        sleep_ms(if super::fast_mouse() { 25 } else { feel::HOVER_MS });
        send(&[mouse_input(MOUSEEVENTF_LEFTDOWN, 0)]);
        sleep_ms(feel::DRAG_HOLD_MS);
        let dist = f64::from((x2 - x1).abs().max((y2 - y1).abs()));
        let steps = ((dist / 8.0) as i32).clamp(12, 90);
        for i in 1..=steps {
            let t = ease(f64::from(i) / f64::from(steps));
            let x = x1 + (f64::from(x2 - x1) * t).round() as i32;
            let y = y1 + (f64::from(y2 - y1) * t).round() as i32;
            unsafe {
                let _ = SetCursorPos(x, y);
            }
            sleep_ms(feel::DRAG_STEP_MS);
        }
        sleep_ms(feel::DRAG_END_MS);
        send(&[mouse_input(MOUSEEVENTF_LEFTUP, 0)]);
        sleep_ms(feel::SETTLE_MS);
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
        crate::ui::make_way(x, y);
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

    /// The process a window belongs to (0 when unknown).
    pub fn pid_of(h: isize) -> u32 {
        if h == 0 {
            return 0;
        }
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd(h), Some(&mut pid));
        }
        pid
    }

    /// The program a window belongs to, as its file name in lower case ("explorer.exe"), or "".
    pub fn exe_of(h: isize) -> String {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
        let pid = pid_of(h);
        if pid == 0 {
            return String::new();
        }
        unsafe {
            let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
            let mut buf = [0u16; 520];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
            let _ = CloseHandle(p);
            if !ok {
                return String::new();
            }
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            path.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase()
        }
    }

    /// True for Tandem's own windows (the overlay, the pill, the type box).
    pub fn is_own(h: isize) -> bool {
        h != 0 && pid_of(h) == unsafe { GetCurrentProcessId() }
    }

    /// The top-level window under a screen point (0 when none).
    pub fn window_at(x: i32, y: i32) -> isize {
        unsafe {
            let w = WindowFromPoint(POINT { x, y });
            if w.0.is_null() {
                return 0;
            }
            let root = GetAncestor(w, GA_ROOT);
            if root.0.is_null() { w.0 as isize } else { root.0 as isize }
        }
    }

    /// True when `h` is a dialog (or a dialog of a dialog) that belongs to the window `owner`, like
    /// Notepad's Save as box or its "replace the file?" question.
    pub fn owned_by(h: isize, owner: isize) -> bool {
        if h == 0 || owner == 0 || h == owner {
            return false;
        }
        let mut cur = hwnd(h);
        for _ in 0..6 {
            match unsafe { GetWindow(cur, GW_OWNER) } {
                Ok(o) if !o.0.is_null() => {
                    if o.0 as isize == owner {
                        return true;
                    }
                    cur = o;
                }
                _ => return false,
            }
        }
        false
    }

    /// True for a standard Windows dialog box (Save as, Open, "replace the file?"), as opposed to a
    /// floating tool panel that some apps (video editors) also own.
    pub fn is_dialog(h: isize) -> bool {
        let mut buf = [0u16; 64];
        let n = unsafe { GetClassNameW(hwnd(h), &mut buf) };
        n > 0 && String::from_utf16_lossy(&buf[..n as usize]) == "#32770"
    }

    /// The window's class name, like "#32770" for a standard dialog box.
    pub fn class_of(h: isize) -> String {
        let mut buf = [0u16; 128];
        let n = unsafe { GetClassNameW(hwnd(h), &mut buf) };
        if n > 0 { String::from_utf16_lossy(&buf[..n as usize]) } else { String::new() }
    }

    /// True while the window still exists and is showing (false once a popup was closed).
    pub fn is_shown(h: isize) -> bool {
        h != 0 && unsafe { IsWindow(Some(hwnd(h))).as_bool() && IsWindowVisible(hwnd(h)).as_bool() }
    }

    /// True for a window that pops up over others rather than being an app's main window: a dialog
    /// box, a window that always stays on top (system popups, notifications) or a popup window. It has
    /// a title and covers less than 60% of the screen. The taskbar and the desktop never count.
    pub fn is_popup(h: isize) -> bool {
        if h == 0 {
            return false;
        }
        let class = class_of(h);
        if matches!(
            class.as_str(),
            "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Progman" | "WorkerW" | "NotifyIconOverflowWindow" | "TaskListThumbnailWnd"
        ) {
            return false;
        }
        let Some(i) = info(h) else { return false };
        if i.title.trim().is_empty() || i.w <= 0 || i.h <= 0 {
            return false;
        }
        let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        if i64::from(i.w) * i64::from(i.h) * 10 > i64::from(sw) * i64::from(sh) * 6 {
            return false;
        }
        if class == "#32770" {
            return true;
        }
        let style = unsafe { GetWindowLongPtrW(hwnd(h), GWL_STYLE) } as u32;
        let ex = unsafe { GetWindowLongPtrW(hwnd(h), GWL_EXSTYLE) } as u32;
        ex & WS_EX_TOPMOST.0 != 0 || style & WS_POPUP.0 != 0
    }

    /// Where the usable screen ends at the bottom, above the taskbar (the full screen height when the
    /// taskbar hides itself).
    pub fn work_bottom() -> i32 {
        let mut r = RECT::default();
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some(&mut r as *mut RECT as *mut core::ffi::c_void),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        if ok.is_ok() && r.bottom > 0 {
            r.bottom
        } else {
            unsafe { GetSystemMetrics(SM_CYSCREEN) }
        }
    }

    /// Puts text on the clipboard, so long text can be pasted in one go instead of typed key by key.
    pub fn set_clipboard(text: &str) -> Result<(), String> {
        let cb = uiautomation::clipboards::Clipboard::open().map_err(|e| e.to_string())?;
        cb.set_text(text).map_err(|e| e.to_string())
    }

    /// The text on the clipboard now, so a copy can be checked before it is pasted.
    pub fn get_clipboard() -> Result<String, String> {
        let cb = uiautomation::clipboards::Clipboard::open().map_err(|e| e.to_string())?;
        cb.get_text().map_err(|e| e.to_string())
    }

    /// When `small` is a little window (a notice or popup) and the same program has a minimized
    /// window with the same title, restores that window and returns it: it is the app's main window.
    pub fn minimized_main(small: isize) -> Option<WinInfo> {
        let pid = pid_of(small);
        let title = info(small)?.title;
        if pid == 0 {
            return None;
        }
        let mut hs: Vec<isize> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&mut hs as *mut Vec<isize> as isize));
        }
        let h = hs.into_iter().find(|&h| {
            h != small && pid_of(h) == pid && unsafe { IsIconic(hwnd(h)).as_bool() } && info(h).map_or(false, |i| i.title == title)
        })?;
        unsafe {
            let _ = ShowWindow(hwnd(h), SW_RESTORE);
        }
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            if let Some(i) = info(h) {
                if !unsafe { IsIconic(hwnd(h)).as_bool() } && i.w > 40 && i.h > 40 {
                    return Some(i);
                }
            }
        }
        info(h)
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

// macOS: Quartz events and windows (input_mac.rs). Linux: X11 / XTest, or ydotool on Wayland (input_linux.rs).
#[cfg(target_os = "macos")]
#[path = "input_mac.rs"]
mod imp;
#[cfg(target_os = "linux")]
#[path = "input_linux.rs"]
mod imp;

pub use imp::*;

/// Finds an open window whose title contains `hint` (any letter case).
pub fn find_window(hint: &str) -> Option<WinInfo> {
    let best = pick_window(windows(), hint)?;
    // Some apps (CapCut) show small notices and popups with the app's own name as their title. When
    // only such a small one is showing, the real main window may be minimized: bring that back.
    #[cfg(windows)]
    if is_small(&best) {
        if let Some(main) = imp::minimized_main(best.hwnd) {
            return Some(main);
        }
    }
    Some(best)
}

/// A window too small to be an app's main window: a notice, a toast or a small popup.
pub fn is_small(w: &WinInfo) -> bool {
    w.w < 360 || w.h < 260
}

/// The best window for `hint` among `wins` (front to back). Best match wins: exact title, then
/// "... - App", then starts-with, then contains. A browser tab that merely mentions the app name is
/// pushed to the back, so asking for "Notepad" never picks the browser window that happens to have
/// "notepad" in its title. Among windows that match equally well, the app's main window beats its
/// small popups and notices: CapCut shows little windows titled "CapCut" in front of the editor,
/// and picking one of those made every real click look "outside the window". Ties keep front-to-back
/// order.
pub fn pick_window(wins: Vec<WinInfo>, hint: &str) -> Option<WinInfo> {
    let h = hint.trim().to_lowercase();
    if h.is_empty() {
        return None;
    }
    const BROWSERS: [&str; 6] = ["chrome", "edge", "firefox", "brave", "opera", "vivaldi"];
    let wants_browser = h.contains("browser") || BROWSERS.iter().any(|b| h.contains(*b));
    // (browser penalty, how well the title matches, window)
    let ranked: Vec<(i32, i32, WinInfo)> = wins
        .into_iter()
        .filter(|w| w.title.to_lowercase().contains(&h))
        .map(|w| {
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
            (if is_browser && !wants_browser { 1 } else { 0 }, rank, w)
        })
        .collect();
    let area = |w: &WinInfo| i64::from(w.w.max(0)) * i64::from(w.h.max(0));
    let biggest = ranked.iter().filter(|(b, _, _)| *b == 0).map(|(_, _, w)| area(w)).max().unwrap_or(0);
    ranked
        .into_iter()
        .min_by_key(|(browser, rank, w)| {
            // Small, or under a quarter of the biggest match: a popup or notice, not the main window.
            let minor = is_small(w) || area(w) * 4 < biggest;
            (*browser, if minor { 1 } else { 0 }, *rank)
        })
        .map(|(_, _, w)| w)
}

#[cfg(test)]
mod pick_tests {
    use super::*;

    fn w(hwnd: isize, title: &str, x: i32, y: i32, wd: i32, ht: i32) -> WinInfo {
        WinInfo { hwnd, title: title.into(), x, y, w: wd, h: ht }
    }

    #[test]
    fn main_window_beats_small_popup_with_same_title() {
        // Front to back: CapCut's notice first, then the editor.
        let wins = vec![w(1, "CapCut", 1063, 578, 143, 69), w(2, "CapCut", 0, 0, 1920, 1040)];
        assert_eq!(pick_window(wins, "CapCut").unwrap().hwnd, 2);
        let wins = vec![w(1, "CapCut", 931, 491, 262, 139), w(3, "Chrome", 0, 0, 1920, 1040), w(2, "CapCut", 0, 0, 1600, 900)];
        assert_eq!(pick_window(wins, "capcut").unwrap().hwnd, 2);
    }

    #[test]
    fn front_window_wins_between_two_real_windows() {
        let wins = vec![w(1, "a.txt - Notepad", 0, 0, 800, 600), w(2, "b.txt - Notepad", 0, 0, 900, 700)];
        assert_eq!(pick_window(wins, "notepad").unwrap().hwnd, 1);
    }

    #[test]
    fn browser_tab_mentioning_app_goes_last() {
        let wins = vec![w(1, "Notepad tips - Google Chrome", 0, 0, 1900, 1000), w(2, "Untitled - Notepad", 0, 0, 800, 600)];
        assert_eq!(pick_window(wins, "notepad").unwrap().hwnd, 2);
    }

    #[test]
    fn main_window_with_longer_title_beats_small_exact_one() {
        let wins = vec![w(1, "CapCut", 1063, 578, 143, 69), w(2, "CapCut - My project", 0, 0, 1920, 1040)];
        assert_eq!(pick_window(wins, "CapCut").unwrap().hwnd, 2);
    }

    #[test]
    fn dialog_beats_big_browser_tab_that_mentions_it() {
        let wins = vec![w(1, "How to Save As - Google Chrome", 0, 0, 1920, 1040), w(2, "Save As", 300, 200, 700, 500)];
        assert_eq!(pick_window(wins, "save as").unwrap().hwnd, 2);
    }

    #[test]
    fn only_a_small_window_is_still_found() {
        let wins = vec![w(1, "CapCut", 1063, 578, 143, 69)];
        assert_eq!(pick_window(wins, "CapCut").unwrap().hwnd, 1);
    }
}

/// Browsers and the apps built on them (extensions, Electron) ignore most UI Automation
/// presses, so a real mouse click is the way that actually works there.
pub fn is_browser_title(title: &str) -> bool {
    let t = title.to_lowercase();
    ["chrome", "edge", "firefox", "brave", "opera", "vivaldi"]
        .iter()
        .any(|b| t.contains(*b))
}

/// The app's own dialog that is open over `win` (Save as, a "replace?" question), front-most first.
/// None when the app has no dialog open.
pub fn dialog_of(win: isize) -> Option<WinInfo> {
    let front = foreground();
    if owned_by(front, win) && is_dialog(front) {
        if let Some(i) = info(front) {
            return Some(i);
        }
    }
    windows().into_iter().find(|w| owned_by(w.hwnd, win) && is_dialog(w.hwnd))
}

/// Can the agent working in `win` click at this point? Yes on its own window, its dialogs and
/// popups (same program), and Tandem's own see-through overlay. No on any other app, such as a chat
/// window that happens to be behind: clicking there only pulled focus away and sent the agent in
/// circles. Returns the other window's title when the answer is no.
pub fn click_blocked(win: isize, x: i32, y: i32) -> Option<String> {
    let at = window_at(x, y);
    if at == 0 || at == win || is_own(at) || owned_by(at, win) {
        return None;
    }
    let (a, b) = (pid_of(at), pid_of(win));
    if a != 0 && a == b {
        return None;
    }
    let title = info(at).map(|i| i.title).unwrap_or_default();
    // The same app in another window of its own (Settings and other Store apps draw their content
    // in a separate window with the same title): that is the app, not something in the way.
    let mine = info(win).map(|i| i.title).unwrap_or_default();
    if !title.trim().is_empty() && title.trim().eq_ignore_ascii_case(mine.trim()) {
        return None;
    }
    Some(if title.trim().is_empty() { "another app (or the desktop or taskbar)".to_string() } else { format!("\"{}\"", title.chars().take(60).collect::<String>()) })
}
