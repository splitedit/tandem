// Linux input and windows. On X11 (and for apps running through XWayland) windows come from the
// window manager's standard list (EWMH) and input goes in through the XTest extension (enigo).
// On a Wayland desktop, where apps may not send input to each other, `ydotool` is used when it is
// installed (it types through the kernel's virtual input device); without it, typing and clicks
// only reach XWayland apps. Same functions as the Windows version in input.rs.
use super::WinInfo;
use crate::linux_sys::{self as sys, X};
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Keyboard, Mouse, Settings};
use std::process::Command;
use std::sync::Mutex;

fn sleep_ms(ms: u64) {
    std::thread::sleep(std::time::Duration::from_millis(ms));
}

/// ydotool, on a Wayland desktop where it is installed.
fn ydotool() -> bool {
    use std::sync::OnceLock;
    static Y: OnceLock<bool> = OnceLock::new();
    *Y.get_or_init(|| sys::wayland() && sys::has_program("ydotool"))
}

fn ydo(args: &[&str]) {
    let _ = Command::new("ydotool").args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
}

static ENIGO: Mutex<Option<Enigo>> = Mutex::new(None);

fn with_enigo(f: impl FnOnce(&mut Enigo)) {
    let Ok(mut g) = ENIGO.lock() else { return };
    if g.is_none() {
        match Enigo::new(&Settings::default()) {
            Ok(e) => *g = Some(e),
            Err(e) => {
                crate::live::note(&format!("input: can't send keys or clicks ({e}); on Wayland, install ydotool"));
                return;
            }
        }
    }
    if let Some(e) = g.as_mut() {
        f(e);
    }
}

pub fn cursor_pos() -> Option<(i32, i32)> {
    sys::x().and_then(X::pointer)
}

fn move_to(x: i32, y: i32) {
    if ydotool() {
        ydo(&["mousemove", "--absolute", "-x", &x.to_string(), "-y", &y.to_string()]);
    } else {
        with_enigo(|e| {
            let _ = e.move_mouse(x, y, Coordinate::Abs);
        });
    }
}

/// Nothing to keep shut: no key is sent.
pub fn dummy_key() {}

pub fn type_text(text: &str) {
    if text.is_empty() {
        return;
    }
    if ydotool() {
        ydo(&["type", "--key-delay", "2", "--", text]);
    } else {
        with_enigo(|e| {
            let _ = e.text(text);
        });
    }
}

/// A key name to the enigo key and the Linux key code ydotool uses.
fn key_for(name: &str) -> Option<(enigo::Key, u16)> {
    use enigo::Key as K;
    let n = name.trim().to_ascii_lowercase();
    let k = match n.as_str() {
        "ctrl" | "control" => (K::Control, 29),
        "shift" => (K::Shift, 42),
        "alt" | "option" => (K::Alt, 56),
        "win" | "windows" | "super" | "meta" | "cmd" | "command" => (K::Meta, 125),
        "enter" | "return" => (K::Return, 28),
        "tab" => (K::Tab, 15),
        "esc" | "escape" => (K::Escape, 1),
        "space" => (K::Space, 57),
        "backspace" => (K::Backspace, 14),
        "delete" | "del" => (K::Delete, 111),
        "home" => (K::Home, 102),
        "end" => (K::End, 107),
        "pageup" => (K::PageUp, 104),
        "pagedown" => (K::PageDown, 109),
        "left" => (K::LeftArrow, 105),
        "up" => (K::UpArrow, 103),
        "right" => (K::RightArrow, 106),
        "down" => (K::DownArrow, 108),
        "minus" | "-" => (K::Unicode('-'), 12),
        "equal" | "equals" | "=" | "plus" => (K::Unicode('='), 13),
        "comma" | "," => (K::Unicode(','), 51),
        "period" | "." => (K::Unicode('.'), 52),
        "slash" | "/" => (K::Unicode('/'), 53),
        "backquote" | "`" => (K::Unicode('`'), 41),
        "bracketleft" | "[" => (K::Unicode('['), 26),
        "bracketright" | "]" => (K::Unicode(']'), 27),
        "semicolon" | ";" => (K::Unicode(';'), 39),
        "quote" | "'" => (K::Unicode('\''), 40),
        "backslash" | "\\" => (K::Unicode('\\'), 43),
        "insert" => (K::Insert, 110),
        "printscreen" => (K::PrintScr, 99),
        "volumeup" => (K::VolumeUp, 115),
        "volumedown" => (K::VolumeDown, 114),
        "volumemute" | "mute" => (K::VolumeMute, 113),
        "playpause" => (K::MediaPlayPause, 164),
        "nexttrack" => (K::MediaNextTrack, 163),
        "prevtrack" => (K::MediaPrevTrack, 165),
        _ => {
            if let Some(f) = n.strip_prefix('f').and_then(|d| d.parse::<u16>().ok()) {
                const F: [enigo::Key; 12] = [K::F1, K::F2, K::F3, K::F4, K::F5, K::F6, K::F7, K::F8, K::F9, K::F10, K::F11, K::F12];
                const CODES: [u16; 12] = [59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 87, 88];
                if (1..=12).contains(&f) {
                    return Some((F[(f - 1) as usize], CODES[(f - 1) as usize]));
                }
                return None;
            }
            if n.chars().count() != 1 {
                return None;
            }
            let c = n.chars().next()?;
            const LETTERS: [u16; 26] = [30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45, 21, 44];
            let code = if c.is_ascii_lowercase() {
                LETTERS[(c as u8 - b'a') as usize]
            } else if c.is_ascii_digit() {
                if c == '0' { 11 } else { u16::from(c as u8 - b'0') + 1 }
            } else {
                return None;
            };
            (K::Unicode(c), code)
        }
    };
    Some(k)
}

/// Presses a shortcut such as "ctrl+s" or "enter".
pub fn press_keys(combo: &str) -> Result<(), String> {
    let keys: Vec<(enigo::Key, u16)> = combo.split('+').map(|k| key_for(k).ok_or(format!("unknown key: {k}"))).collect::<Result<_, _>>()?;
    if ydotool() {
        let mut args: Vec<String> = vec!["key".into()];
        args.extend(keys.iter().map(|(_, c)| format!("{c}:1")));
        args.extend(keys.iter().rev().map(|(_, c)| format!("{c}:0")));
        ydo(&args.iter().map(String::as_str).collect::<Vec<_>>());
        return Ok(());
    }
    with_enigo(|e| {
        for (k, _) in &keys {
            let _ = e.key(*k, Direction::Press);
            sleep_ms(8);
        }
        for (k, _) in keys.iter().rev() {
            let _ = e.key(*k, Direction::Release);
            sleep_ms(8);
        }
    });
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
    let start = if super::fast_mouse() || ydotool() { None } else { cursor_pos() };
    let Some((sx, sy)) = start else {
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

fn button(right: bool, dir: Direction) {
    if ydotool() {
        let code = match (right, dir) {
            (false, Direction::Press) => "0x40",
            (false, _) => "0x80",
            (true, Direction::Press) => "0x41",
            (true, _) => "0x81",
        };
        ydo(&["click", code]);
    } else {
        with_enigo(|e| {
            let _ = e.button(if right { Button::Right } else { Button::Left }, dir);
        });
    }
}

pub fn click(x: i32, y: i32, right: bool, double: bool) {
    crate::ui::make_way(x, y);
    let back = cursor_pos();
    glide_to(x, y);
    sleep_ms(if super::fast_mouse() { 25 } else { feel::HOVER_MS });
    let times = if double { 2 } else { 1 };
    for i in 0..times {
        button(right, Direction::Press);
        sleep_ms(feel::HOLD_MS);
        button(right, Direction::Release);
        if i + 1 < times {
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
    button(false, Direction::Press);
    sleep_ms(feel::DRAG_HOLD_MS);
    let dist = f64::from((x2 - x1).abs().max((y2 - y1).abs()));
    let steps = ((dist / 8.0) as i32).clamp(12, 90);
    for i in 1..=steps {
        let t = ease(f64::from(i) / f64::from(steps));
        move_to(x1 + (f64::from(x2 - x1) * t).round() as i32, y1 + (f64::from(y2 - y1) * t).round() as i32);
        sleep_ms(feel::DRAG_STEP_MS);
    }
    sleep_ms(feel::DRAG_END_MS);
    button(false, Direction::Release);
    sleep_ms(feel::SETTLE_MS);
    if let Some((bx, by)) = back {
        move_to(bx, by);
    }
}

pub fn scroll_at(x: i32, y: i32, down: i32, right: i32) {
    crate::ui::make_way(x, y);
    let back = cursor_pos();
    move_to(x, y);
    sleep_ms(20);
    for _ in 0..down.abs() {
        if ydotool() {
            ydo(&["mousemove", "--wheel", "-x", "0", "-y", if down > 0 { "-1" } else { "1" }]);
        } else {
            with_enigo(|e| {
                let _ = e.scroll(down.signum(), Axis::Vertical);
            });
        }
        sleep_ms(28);
    }
    for _ in 0..right.abs() {
        if ydotool() {
            ydo(&["mousemove", "--wheel", "-x", if right > 0 { "1" } else { "-1" }, "-y", "0"]);
        } else {
            with_enigo(|e| {
                let _ = e.scroll(right.signum(), Axis::Horizontal);
            });
        }
        sleep_ms(28);
    }
    sleep_ms(180);
    if let Some((bx, by)) = back {
        move_to(bx, by);
    }
}

pub fn foreground() -> isize {
    sys::x().map(|x| x.active() as isize).unwrap_or(0)
}

pub fn bring_to_front(h: isize) -> bool {
    let Some(x) = sys::x() else { return false };
    x.activate(h as u32);
    for _ in 0..10 {
        if foreground() == h {
            return true;
        }
        sleep_ms(50);
    }
    foreground() == h
}

pub fn info(h: isize) -> Option<WinInfo> {
    let x = sys::x()?;
    let (wx, wy, ww, wh) = x.rect(h as u32)?;
    Some(WinInfo { hwnd: h, title: x.title(h as u32), x: wx, y: wy, w: ww, h: wh })
}

/// Visible, titled app windows, front to back, not counting Tandem's own.
pub fn windows() -> Vec<WinInfo> {
    let Some(x) = sys::x() else { return Vec::new() };
    let me = std::process::id();
    x.clients()
        .into_iter()
        .filter(|w| x.viewable(*w) && !x.has_state(*w, "_NET_WM_STATE_HIDDEN") && x.pid(*w) != me)
        .filter_map(|w| info(w as isize))
        .filter(|i| !i.title.trim().is_empty() && i.w > 40 && i.h > 40)
        .collect()
}

pub fn pid_of(h: isize) -> u32 {
    if h == 0 {
        return 0;
    }
    sys::x().map(|x| x.pid(h as u32)).unwrap_or(0)
}

/// The program a window belongs to, as its file name in lower case ("firefox"), or "".
pub fn exe_of(h: isize) -> String {
    let pid = pid_of(h);
    if pid == 0 {
        return String::new();
    }
    std::fs::read_link(format!("/proc/{pid}/exe"))
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()))
        .or_else(|| std::fs::read_to_string(format!("/proc/{pid}/comm")).ok().map(|s| s.trim().to_lowercase()))
        .unwrap_or_default()
}

pub fn is_own(h: isize) -> bool {
    h != 0 && pid_of(h) == std::process::id()
}

pub fn window_at(px: i32, py: i32) -> isize {
    let Some(x) = sys::x() else { return 0 };
    x.clients()
        .into_iter()
        .filter(|w| x.viewable(*w))
        .find(|w| x.rect(*w).map(|(wx, wy, ww, wh)| px >= wx && py >= wy && px < wx + ww && py < wy + wh).unwrap_or(false))
        .map(|w| w as isize)
        .unwrap_or(0)
}

/// True when `h` is a dialog that belongs to `owner` (its "transient for" chain leads there).
pub fn owned_by(h: isize, owner: isize) -> bool {
    if h == 0 || owner == 0 || h == owner {
        return false;
    }
    let Some(x) = sys::x() else { return false };
    let mut cur = h as u32;
    for _ in 0..6 {
        let o = x.transient_for(cur);
        if o == 0 {
            return false;
        }
        if o as isize == owner {
            return true;
        }
        cur = o;
    }
    false
}

pub fn is_dialog(h: isize) -> bool {
    sys::x().map(|x| x.is_type(h as u32, "_NET_WM_WINDOW_TYPE_DIALOG")).unwrap_or(false)
}

pub fn class_of(h: isize) -> String {
    sys::x().map(|x| x.class(h as u32)).unwrap_or_default()
}

pub fn is_shown(h: isize) -> bool {
    h != 0 && sys::x().map(|x| x.viewable(h as u32)).unwrap_or(false)
}

pub fn is_popup(h: isize) -> bool {
    let Some(x) = sys::x() else { return false };
    let Some(i) = info(h) else { return false };
    if i.title.trim().is_empty() || i.w <= 0 || i.h <= 0 {
        return false;
    }
    if i64::from(i.w) * i64::from(i.h) * 10 > i64::from(x.width) * i64::from(x.height) * 6 {
        return false;
    }
    is_dialog(h) || x.has_state(h as u32, "_NET_WM_STATE_ABOVE") || x.is_type(h as u32, "_NET_WM_WINDOW_TYPE_NOTIFICATION")
}

pub fn work_bottom() -> i32 {
    sys::x().map(X::work_bottom).unwrap_or(i32::MAX)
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
