// macOS input and windows: Quartz events (CGEvent) for the mouse and keyboard, the Quartz window
// list for windows, and the Accessibility API to bring a window to the front. Same functions as
// the Windows version in input.rs, so the rest of Tandem doesn't need to know which system it is on.
//
// Coordinates are macOS "points" with 0,0 at the top left of the main display, the same numbers
// the screenshots (screen.rs) and the controls list (uia_mac.rs) use.
use super::WinInfo;
use crate::mac_sys::{self as sys, Ax};
use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGMouseButton, EventField, ScrollEventUnit};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use core_graphics::geometry::CGPoint;
use std::sync::Mutex;

const SHIFT: u64 = 0x0002_0000;
const CONTROL: u64 = 0x0004_0000;
const OPTION: u64 = 0x0008_0000;
const COMMAND: u64 = 0x0010_0000;

fn src() -> Option<CGEventSource> {
    CGEventSource::new(CGEventSourceStateID::HIDSystemState).ok()
}

fn sleep_ms(ms: u64) {
    std::thread::sleep(std::time::Duration::from_millis(ms));
}

pub fn cursor_pos() -> Option<(i32, i32)> {
    let e = CGEvent::new(src()?).ok()?;
    let p = e.location();
    Some((p.x.round() as i32, p.y.round() as i32))
}

fn post_mouse(kind: CGEventType, x: i32, y: i32, button: CGMouseButton, clicks: i64) {
    let Some(s) = src() else { return };
    if let Ok(e) = CGEvent::new_mouse_event(s, kind, CGPoint::new(f64::from(x), f64::from(y)), button) {
        if clicks > 0 {
            e.set_integer_value_field(EventField::MOUSE_EVENT_CLICK_STATE, clicks);
        }
        e.post(CGEventTapLocation::HID);
    }
}

fn move_to(x: i32, y: i32) {
    post_mouse(CGEventType::MouseMoved, x, y, CGMouseButton::Left, 0);
}

fn post_key(code: u16, down: bool, flags: u64) {
    let Some(s) = src() else { return };
    if let Ok(e) = CGEvent::new_keyboard_event(s, code, down) {
        e.set_flags(CGEventFlags::from_bits_truncate(flags));
        e.post(CGEventTapLocation::HID);
    }
}

/// Nothing to keep shut on a Mac (holding Command alone does nothing), so no key is sent.
pub fn dummy_key() {}

/// Types text as text (any language, emoji too), a few characters per event, without needing to
/// know the keyboard layout.
pub fn type_text(text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    for chunk in units.chunks(16) {
        let Some(s) = src() else { return };
        if let Ok(down) = CGEvent::new_keyboard_event(s.clone(), 0, true) {
            down.set_string_from_utf16_unchecked(chunk);
            down.post(CGEventTapLocation::HID);
        }
        if let Ok(up) = CGEvent::new_keyboard_event(s, 0, false) {
            up.set_string_from_utf16_unchecked(chunk);
            up.post(CGEventTapLocation::HID);
        }
        sleep_ms(4);
    }
}

/// A key name to (macOS virtual key code, modifier flag it stands for).
fn key_for(name: &str) -> Option<(u16, u64)> {
    let n = name.trim().to_ascii_lowercase();
    let code: u16 = match n.as_str() {
        // Windows shortcuts use Ctrl where Mac apps use Command, so Ctrl+S saves on a Mac too.
        "ctrl" | "control" | "cmd" | "command" | "meta" | "win" | "windows" | "super" => return Some((0x37, COMMAND)),
        "realctrl" | "macctrl" => return Some((0x3B, CONTROL)),
        "shift" => return Some((0x38, SHIFT)),
        "alt" | "option" | "opt" => return Some((0x3A, OPTION)),
        "enter" | "return" => 0x24,
        "tab" => 0x30,
        "esc" | "escape" => 0x35,
        "space" => 0x31,
        "backspace" => 0x33,
        "delete" | "del" => 0x75,
        "home" => 0x73,
        "end" => 0x77,
        "pageup" => 0x74,
        "pagedown" => 0x79,
        "left" => 0x7B,
        "right" => 0x7C,
        "down" => 0x7D,
        "up" => 0x7E,
        "minus" | "-" => 0x1B,
        "equal" | "equals" | "=" | "plus" => 0x18,
        "comma" | "," => 0x2B,
        "period" | "." => 0x2F,
        "slash" | "/" => 0x2C,
        "backquote" | "`" => 0x32,
        "bracketleft" | "[" => 0x21,
        "bracketright" | "]" => 0x1E,
        "semicolon" | ";" => 0x29,
        "quote" | "'" => 0x27,
        "backslash" | "\\" => 0x2A,
        "insert" | "help" => 0x72,
        "volumeup" => 0x48,
        "volumedown" => 0x49,
        "volumemute" | "mute" => 0x4A,
        "f1" => 0x7A,
        "f2" => 0x78,
        "f3" => 0x63,
        "f4" => 0x76,
        "f5" => 0x60,
        "f6" => 0x61,
        "f7" => 0x62,
        "f8" => 0x64,
        "f9" => 0x65,
        "f10" => 0x6D,
        "f11" => 0x67,
        "f12" => 0x6F,
        _ => {
            let c = n.chars().next()?;
            if n.chars().count() != 1 {
                return None;
            }
            const LETTERS: [u16; 26] = [
                0x00, 0x0B, 0x08, 0x02, 0x0E, 0x03, 0x05, 0x04, 0x22, 0x26, 0x28, 0x25, 0x2E, 0x2D, 0x1F, 0x23, 0x0C, 0x0F,
                0x01, 0x11, 0x20, 0x09, 0x0D, 0x07, 0x10, 0x06,
            ];
            const DIGITS: [u16; 10] = [0x1D, 0x12, 0x13, 0x14, 0x15, 0x17, 0x16, 0x1A, 0x1C, 0x19];
            if c.is_ascii_lowercase() {
                LETTERS[(c as u8 - b'a') as usize]
            } else if c.is_ascii_digit() {
                DIGITS[(c as u8 - b'0') as usize]
            } else {
                return None;
            }
        }
    };
    Some((code, 0))
}

/// Presses a shortcut such as "ctrl+s" (Command+S on a Mac) or "enter".
pub fn press_keys(combo: &str) -> Result<(), String> {
    // "ctrl+tab" switches tabs with the real Control key on a Mac too.
    let low = combo.to_ascii_lowercase();
    let real_ctrl = low.contains("tab") && (low.contains("ctrl") || low.contains("control"));
    let keys: Vec<(u16, u64)> = combo
        .split('+')
        .map(|k| {
            let k = if real_ctrl && matches!(k.trim().to_ascii_lowercase().as_str(), "ctrl" | "control") { "realctrl" } else { k };
            key_for(k).ok_or(format!("unknown key: {k}"))
        })
        .collect::<Result<_, _>>()?;
    let mut flags = 0u64;
    for (code, f) in &keys {
        flags |= *f;
        post_key(*code, true, flags);
        sleep_ms(8);
    }
    for (code, f) in keys.iter().rev() {
        post_key(*code, false, flags);
        flags &= !*f;
        sleep_ms(8);
    }
    Ok(())
}

pub fn click_at(x: i32, y: i32) {
    click(x, y, false, false);
}

mod feel {
    pub const GLIDE_MIN_MS: u64 = 110;
    pub const GLIDE_MAX_MS: u64 = 380;
    pub const GLIDE_PER_PX_MS: f64 = 0.30;
    pub const GLIDE_STEP_MS: u64 = 8;
    pub const ARC: f64 = 0.04;
    pub const ARC_MAX_PX: f64 = 16.0;
    pub const HOVER_MS: u64 = 90;
    pub const HOLD_MS: u64 = 65;
    pub const DOUBLE_GAP_MS: u64 = 85;
    pub const SETTLE_MS: u64 = 90;
    pub const DRAG_HOLD_MS: u64 = 90;
    pub const DRAG_END_MS: u64 = 70;
    pub const DRAG_STEP_MS: u64 = 10;
}

fn ease(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

fn glide_to(x: i32, y: i32) {
    let Some((sx, sy)) = cursor_pos().filter(|_| !super::fast_mouse()) else {
        move_to(x, y);
        return;
    };
    let (dx, dy) = (f64::from(x - sx), f64::from(y - sy));
    let dist = (dx * dx + dy * dy).sqrt();
    if dist < 3.0 {
        move_to(x, y);
        return;
    }
    let ms = (feel::GLIDE_MIN_MS as f64 + dist * feel::GLIDE_PER_PX_MS).clamp(feel::GLIDE_MIN_MS as f64, feel::GLIDE_MAX_MS as f64);
    let steps = ((ms / feel::GLIDE_STEP_MS as f64) as i32).max(6);
    let bow = (dist * feel::ARC).min(feel::ARC_MAX_PX);
    let (nx, ny) = (-dy / dist, dx / dist);
    for i in 1..=steps {
        let t = f64::from(i) / f64::from(steps);
        let e = ease(t);
        let side = bow * (std::f64::consts::PI * t).sin();
        let (px, py) = if i == steps { (f64::from(x), f64::from(y)) } else { (f64::from(sx) + dx * e + nx * side, f64::from(sy) + dy * e + ny * side) };
        move_to(px.round() as i32, py.round() as i32);
        sleep_ms(feel::GLIDE_STEP_MS);
    }
}

/// A real click at a screen point; the pointer goes back where it was afterwards.
pub fn click(x: i32, y: i32, right: bool, double: bool) {
    crate::ui::make_way(x, y);
    let back = cursor_pos();
    glide_to(x, y);
    sleep_ms(if super::fast_mouse() { 25 } else { feel::HOVER_MS });
    let (down, up, button) = if right {
        (CGEventType::RightMouseDown, CGEventType::RightMouseUp, CGMouseButton::Right)
    } else {
        (CGEventType::LeftMouseDown, CGEventType::LeftMouseUp, CGMouseButton::Left)
    };
    let times = if double { 2 } else { 1 };
    for i in 1..=times {
        post_mouse(down, x, y, button, i);
        sleep_ms(feel::HOLD_MS);
        post_mouse(up, x, y, button, i);
        if i < times {
            sleep_ms(feel::DOUBLE_GAP_MS);
        }
    }
    sleep_ms(feel::SETTLE_MS);
    if let Some((bx, by)) = back {
        move_to(bx, by);
    }
}

pub fn drag(x1: i32, y1: i32, x2: i32, y2: i32) {
    crate::ui::make_way(x1, y1);
    crate::ui::make_way(x2, y2);
    let back = cursor_pos();
    glide_to(x1, y1);
    sleep_ms(if super::fast_mouse() { 25 } else { feel::HOVER_MS });
    post_mouse(CGEventType::LeftMouseDown, x1, y1, CGMouseButton::Left, 1);
    sleep_ms(feel::DRAG_HOLD_MS);
    let dist = f64::from((x2 - x1).abs().max((y2 - y1).abs()));
    let steps = ((dist / 8.0) as i32).clamp(12, 90);
    for i in 1..=steps {
        let t = ease(f64::from(i) / f64::from(steps));
        let x = x1 + (f64::from(x2 - x1) * t).round() as i32;
        let y = y1 + (f64::from(y2 - y1) * t).round() as i32;
        post_mouse(CGEventType::LeftMouseDragged, x, y, CGMouseButton::Left, 0);
        sleep_ms(feel::DRAG_STEP_MS);
    }
    sleep_ms(feel::DRAG_END_MS);
    post_mouse(CGEventType::LeftMouseUp, x2, y2, CGMouseButton::Left, 1);
    sleep_ms(feel::SETTLE_MS);
    if let Some((bx, by)) = back {
        move_to(bx, by);
    }
}

/// Turns the wheel over a point: `down` lines down (negative: up), `right` lines right.
pub fn scroll_at(x: i32, y: i32, down: i32, right: i32) {
    crate::ui::make_way(x, y);
    let back = cursor_pos();
    move_to(x, y);
    sleep_ms(20);
    let notches = down.abs().max(right.abs());
    for i in 0..notches {
        let v = if i < down.abs() { -down.signum() * 3 } else { 0 };
        let h = if i < right.abs() { -right.signum() * 3 } else { 0 };
        if let Some(s) = src() {
            if let Ok(e) = CGEvent::new_scroll_event(s, ScrollEventUnit::LINE, 2, v, h, 0) {
                e.post(CGEventTapLocation::HID);
            }
        }
        sleep_ms(28);
    }
    sleep_ms(180);
    if let Some((bx, by)) = back {
        move_to(bx, by);
    }
}

fn own_pid() -> i32 {
    std::process::id() as i32
}

/// Normal app windows (layer 0), front to back.
fn app_windows() -> Vec<sys::CgWin> {
    sys::window_list().into_iter().filter(|w| w.layer == 0 && w.w > 0 && w.h > 0).collect()
}

/// The window in front: the front-most window of the app that has the keyboard.
pub fn foreground() -> isize {
    let list = app_windows();
    if let Some(pid) = sys::front_pid() {
        if let Some(w) = list.iter().find(|w| w.pid == pid) {
            return w.id as isize;
        }
    }
    list.iter().find(|w| w.pid != own_pid()).or(list.first()).map(|w| w.id as isize).unwrap_or(0)
}

/// Brings a window to the front through the Accessibility API and waits until it is there.
pub fn bring_to_front(h: isize) -> bool {
    let Some(w) = sys::window_list().into_iter().find(|w| w.id as isize == h) else {
        return false;
    };
    if let Some(app) = Ax::app(w.pid) {
        let _ = app.set_bool("AXFrontmost", true);
        if let Some(win) = sys::ax_window(w.pid, w.id) {
            let _ = win.set_bool("AXMinimized", false);
            let _ = win.perform("AXRaise");
            let _ = win.set_bool("AXMain", true);
        }
    } else {
        // No Accessibility permission yet: ask the system to open the app instead.
        let _ = std::process::Command::new("osascript")
            .args(["-e", &format!("tell application \"System Events\" to set frontmost of (first process whose unix id is {}) to true", w.pid)])
            .status();
    }
    for _ in 0..10 {
        if foreground() == h {
            return true;
        }
        sleep_ms(50);
    }
    foreground() == h
}

fn title_of(w: &sys::CgWin) -> String {
    if !w.title.trim().is_empty() {
        return w.title.clone();
    }
    // Window titles need Screen Recording permission; Accessibility can read them too.
    if let Some(t) = sys::ax_window(w.pid, w.id).and_then(|a| a.string("AXTitle")).filter(|t| !t.trim().is_empty()) {
        return t;
    }
    w.owner.clone()
}

fn to_info(w: &sys::CgWin) -> WinInfo {
    WinInfo { hwnd: w.id as isize, title: title_of(w), x: w.x, y: w.y, w: w.w, h: w.h }
}

pub fn info(h: isize) -> Option<WinInfo> {
    sys::window_list().into_iter().find(|w| w.id as isize == h).map(|w| to_info(&w))
}

/// Visible, titled app windows, front to back, not counting Tandem's own.
pub fn windows() -> Vec<WinInfo> {
    app_windows()
        .into_iter()
        .filter(|w| w.pid != own_pid() && w.w > 40 && w.h > 40)
        .map(|w| to_info(&w))
        .filter(|i| !i.title.trim().is_empty())
        .collect()
}

pub fn pid_of(h: isize) -> u32 {
    if h == 0 {
        return 0;
    }
    sys::window_list().into_iter().find(|w| w.id as isize == h).map(|w| w.pid.max(0) as u32).unwrap_or(0)
}

/// The app a window belongs to, in lower case ("safari", "google chrome"), or "".
pub fn exe_of(h: isize) -> String {
    sys::window_list().into_iter().find(|w| w.id as isize == h).map(|w| w.owner.to_lowercase()).unwrap_or_default()
}

pub fn is_own(h: isize) -> bool {
    h != 0 && pid_of(h) == std::process::id()
}

/// The front-most window under a screen point (0 when none).
pub fn window_at(x: i32, y: i32) -> isize {
    sys::window_list()
        .into_iter()
        .filter(|w| w.layer < 20)
        .find(|w| x >= w.x && y >= w.y && x < w.x + w.w && y < w.y + w.h)
        .map(|w| w.id as isize)
        .unwrap_or(0)
}

/// A dialog or sheet of the same app as `owner`.
pub fn owned_by(h: isize, owner: isize) -> bool {
    if h == 0 || owner == 0 || h == owner {
        return false;
    }
    let list = sys::window_list();
    let (Some(a), Some(b)) = (list.iter().find(|w| w.id as isize == h), list.iter().find(|w| w.id as isize == owner)) else {
        return false;
    };
    a.pid == b.pid && is_dialog(h)
}

/// The window's accessibility subrole ("AXStandardWindow", "AXDialog"...), the closest thing a
/// Mac has to a window class.
pub fn class_of(h: isize) -> String {
    let Some(w) = sys::window_list().into_iter().find(|w| w.id as isize == h) else { return String::new() };
    sys::ax_window(w.pid, w.id).and_then(|a| a.string("AXSubrole").or_else(|| a.string("AXRole"))).unwrap_or_default()
}

pub fn is_dialog(h: isize) -> bool {
    matches!(class_of(h).as_str(), "AXDialog" | "AXSystemDialog" | "AXFloatingWindow" | "AXSheet")
}

pub fn is_shown(h: isize) -> bool {
    h != 0 && sys::window_list().iter().any(|w| w.id as isize == h)
}

/// A dialog, a floating panel or a system popup, as opposed to an app's main window.
pub fn is_popup(h: isize) -> bool {
    let Some(w) = sys::window_list().into_iter().find(|w| w.id as isize == h) else { return false };
    if w.layer >= 20 || w.w <= 0 || w.h <= 0 || title_of(&w).trim().is_empty() {
        return false;
    }
    let (sw, sh) = main_size();
    if i64::from(w.w) * i64::from(w.h) * 10 > i64::from(sw) * i64::from(sh) * 6 {
        return false;
    }
    w.layer > 0 || is_dialog(h)
}

fn main_size() -> (i32, i32) {
    xcap::Monitor::all()
        .ok()
        .and_then(|ms| {
            let m = ms.iter().find(|m| m.is_primary().unwrap_or(false)).or(ms.first())?.clone();
            Some((m.width().ok()? as i32, m.height().ok()? as i32))
        })
        .unwrap_or((1440, 900))
}

/// Where the usable screen ends at the bottom, above the Dock when it sits there.
pub fn work_bottom() -> i32 {
    let (_, h) = main_size();
    let dock = sys::window_list()
        .into_iter()
        .filter(|w| w.owner == "Dock" && w.layer == 20 && w.w > w.h && w.y > h / 2)
        .map(|w| w.y)
        .min();
    dock.unwrap_or(h)
}

static CLIP: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);

fn with_clip<T>(f: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>) -> Result<T, String> {
    let mut g = CLIP.lock().map_err(|_| "clipboard busy".to_string())?;
    if g.is_none() {
        *g = Some(arboard::Clipboard::new().map_err(|e| e.to_string())?);
    }
    f(g.as_mut().ok_or("no clipboard")?).map_err(|e| e.to_string())
}

pub fn set_clipboard(text: &str) -> Result<(), String> {
    with_clip(|c| c.set_text(text.to_string()))
}

pub fn get_clipboard() -> Result<String, String> {
    with_clip(|c| c.get_text())
}
