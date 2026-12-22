//! Learn mode ("Teach me"). While it is on, every click you make in an app is noted: the app, the
//! button's name (when Windows knows it), where it sits in the window, and a tiny 8x8 brightness
//! picture of it, so Tandem can tell later whether the same button is still drawn there. Buttons
//! with no name (CapCut, Photoshop) get the name you say: "this is split" names the last click.
//!
//! Afterwards "click split" (or just "split", for a name you gave) clicks it at once, with no AI and
//! no screenshot, after checking the button still looks the same. Agents working in that app are
//! also told where the buttons are. Kept in %APPDATA%\Tandem\apps\<app>.buttons.json, on this PC only.
//! Only clicks are noted, never typing; password boxes, browsers and Tandem's own windows are skipped.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

static TEACHING: AtomicBool = AtomicBool::new(false);

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Button {
    /// The name Windows gives the control; often empty in apps that draw their own buttons.
    #[serde(default)]
    pub name: String,
    /// The name the person gave it ("this is split").
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub role: String,
    /// Distance from the window's left and top edges, and from its right and bottom edges.
    pub dx: i32,
    pub dy: i32,
    pub rdx: i32,
    pub rdy: i32,
    /// The window's size when it was clicked.
    pub ww: i32,
    pub wh: i32,
    /// 8x8 brightness picture around the button.
    #[serde(default)]
    pub sig: Vec<u8>,
    #[serde(default)]
    pub seen: u32,
}

impl Button {
    fn call(&self) -> &str {
        if self.label.is_empty() {
            &self.name
        } else {
            &self.label
        }
    }
}

#[derive(Serialize, Deserialize, Default)]
struct Map {
    app: String,
    buttons: Vec<Button>,
}

/// The app and button of the last click, for "this is split".
static LAST: Mutex<Option<(String, usize)>> = Mutex::new(None);

pub fn active() -> bool {
    TEACHING.load(Ordering::SeqCst)
}

/// Turns learn mode on or off. Returns what to tell the person.
pub fn set(on: bool) -> String {
    let was = TEACHING.swap(on, Ordering::SeqCst);
    if on {
        crate::live::note("learn mode on");
        "Learn mode is on. Use the app as normal and I'll note every button you click. To name one, click it and say \"this is\" and the name. Say \"stop teaching\" when you're done.".into()
    } else {
        if let Ok(mut g) = LAST.lock() {
            *g = None;
        }
        crate::live::note("learn mode off");
        if was {
            "Learn mode is off. I'll use what you showed me.".into()
        } else {
            "Learn mode was already off.".into()
        }
    }
}

fn norm(s: &str) -> String {
    s.to_lowercase()
        .replace('\u{2019}', "'")
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '\'' { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn strip_lead(n: &str) -> String {
    let mut n = n.to_string();
    for lead in ["hey remy ", "remy ", "hey tandem ", "tandem ", "please ", "okay ", "ok "] {
        if let Some(r) = n.strip_prefix(lead) {
            n = r.to_string();
        }
    }
    n.trim_end_matches(" please").trim().to_string()
}

/// "teach me", "start teaching", "learn this app"; "stop teaching", "I'm done teaching".
pub fn command(text: &str) -> Option<String> {
    let n = strip_lead(&norm(text));
    let on = [
        "teach me", "start teaching", "learn mode on", "turn on learn mode", "start learn mode", "learn this app",
        "watch me", "watch what i do", "i'll teach you", "let me teach you", "let me show you", "start learning",
    ];
    let off = [
        "stop teaching", "done teaching", "i'm done teaching", "im done teaching", "learn mode off", "turn off learn mode",
        "stop learn mode", "stop learning", "stop watching", "that's all", "finished teaching",
    ];
    if on.contains(&n.as_str()) {
        return Some(set(true));
    }
    if off.contains(&n.as_str()) && (active() || n.contains("teach") || n.contains("learn")) {
        return Some(set(false));
    }
    None
}

fn dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Tandem").join("apps"))
}

fn file(key: &str) -> Option<PathBuf> {
    let safe: String = key.chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
    if safe.trim_matches('-').is_empty() {
        return None;
    }
    dir().map(|d| d.join(format!("{safe}.buttons.json")))
}

fn load(key: &str) -> Map {
    file(key)
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_else(|| Map { app: key.to_string(), buttons: Vec::new() })
}

fn save(map: &Map) {
    let Some(p) = file(&map.app) else { return };
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(t) = serde_json::to_vec_pretty(map) {
        let _ = std::fs::write(p, t);
    }
}

/// A click while learn mode is on (from the mouse hook in record.rs). `rect` is the control's box
/// when Windows knows it.
pub fn saw_click(x: i32, y: i32, name: &str, role: &str, rect: Option<(i32, i32, i32, i32)>, password: bool) {
    if !active() || password {
        return;
    }
    let h = crate::input::window_at(x, y);
    if h == 0 || crate::input::is_own(h) {
        return;
    }
    let Some(win) = crate::input::info(h) else { return };
    if crate::input::is_browser_title(&win.title) || win.w < 50 || win.h < 50 {
        return;
    }
    let key = crate::learn::app_key(&win.title);
    if key.is_empty() {
        return;
    }
    // The control's middle when it is a real button-sized box; otherwise the exact spot clicked.
    let (px, py) = match rect {
        Some((l, t, r, b)) if r > l && b > t && (r - l) < win.w / 3 && (b - t) < win.h / 4 && x >= l && x <= r && y >= t && y <= b => {
            ((l + r) / 2, (t + b) / 2)
        }
        _ => (x, y),
    };
    let sig = crate::screen::patch_at(px, py).unwrap_or_default();
    let name: String = name.trim().chars().take(60).collect();
    let b = Button {
        name: name.clone(),
        label: String::new(),
        role: role.to_string(),
        dx: px - win.x,
        dy: py - win.y,
        rdx: win.x + win.w - px,
        rdy: win.y + win.h - py,
        ww: win.w,
        wh: win.h,
        sig,
        seen: 1,
    };
    let mut map = load(&key);
    let same = map.buttons.iter().position(|o| {
        if !name.is_empty() && !o.name.is_empty() {
            o.name == name && o.role == b.role
        } else {
            (o.dx - b.dx).abs() <= 6 && (o.dy - b.dy).abs() <= 6 && (o.ww - b.ww).abs() <= 8
        }
    });
    let idx = match same {
        Some(i) => {
            let o = &mut map.buttons[i];
            let label = std::mem::take(&mut o.label);
            let seen = o.seen + 1;
            *o = Button { label, seen, ..b };
            i
        }
        None => {
            map.buttons.push(b);
            map.buttons.len() - 1
        }
    };
    if map.buttons.len() > 400 {
        map.buttons.sort_by(|a, b| b.seen.cmp(&a.seen));
        map.buttons.truncate(400);
    }
    save(&map);
    if let Ok(mut g) = LAST.lock() {
        *g = Some((key.clone(), idx.min(map.buttons.len().saturating_sub(1))));
    }
    crate::live::note(&format!(
        "learn mode: {key}: {} at {},{} in a {}x{} window",
        if name.is_empty() { "a button with no name".to_string() } else { format!("\"{name}\"") },
        px - win.x,
        py - win.y,
        win.w,
        win.h
    ));
}

/// "this is split", "call it export", "that's the trim button": names the button clicked last.
pub fn label_command(text: &str) -> Option<String> {
    if !active() {
        return None;
    }
    let n = strip_lead(&norm(text));
    let rest = ["this is the ", "this is ", "that's the ", "that's ", "that is the ", "that is ", "call it ", "name it ", "label it ", "this button is ", "that button is "]
        .iter()
        .find_map(|p| n.strip_prefix(p))?;
    let label = rest.trim().trim_end_matches(" button").trim().to_string();
    if label.is_empty() || label.split_whitespace().count() > 5 {
        return None;
    }
    let (key, idx) = LAST.lock().ok().and_then(|g| g.clone())?;
    let mut map = load(&key);
    // The same name on another button moves to this one.
    for b in map.buttons.iter_mut() {
        if b.label == label {
            b.label.clear();
        }
    }
    let b = map.buttons.get_mut(idx)?;
    b.label = label.clone();
    save(&map);
    crate::live::note(&format!("learn mode: {key}: named a button \"{label}\""));
    Some(format!("Got it: that's \"{label}\"."))
}

fn sig_close(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() || a.is_empty() {
        return a.is_empty();
    }
    let diff: u32 = a.iter().zip(b).map(|(x, y)| u32::from(x.abs_diff(*y))).sum();
    diff / a.len() as u32 <= 30
}

/// Where a taught button is now in this window, if it still looks the same.
fn point_in(win: &crate::input::WinInfo, b: &Button) -> Option<(i32, i32)> {
    let resized = (win.w - b.ww).abs() > 4 || (win.h - b.wh).abs() > 4;
    // Buttons in the right or bottom half usually stay put relative to that edge when a window is resized.
    let x = if resized && b.dx > b.ww / 2 { win.x + win.w - b.rdx } else { win.x + b.dx };
    let y = if resized && b.dy > b.wh / 2 { win.y + win.h - b.rdy } else { win.y + b.dy };
    if x < win.x || y < win.y || x > win.x + win.w || y > win.y + win.h {
        return None;
    }
    if !b.sig.is_empty() {
        let now = crate::screen::patch_at(x, y)?;
        if !sig_close(&b.sig, &now) {
            return None;
        }
    }
    Some((x, y))
}

/// The taught button called `want` in this window: by the name the person gave it first, then by
/// its Windows name.
fn find(win: &crate::input::WinInfo, want: &str, labels_only: bool) -> Option<(Button, (i32, i32))> {
    let key = crate::learn::app_key(&win.title);
    if key.is_empty() {
        return None;
    }
    let map = load(&key);
    let want = norm(want);
    let mut found: Vec<&Button> = map.buttons.iter().filter(|b| norm(&b.label) == want).collect();
    if found.is_empty() && !labels_only {
        found = map.buttons.iter().filter(|b| !b.name.is_empty() && norm(&b.name) == want).collect();
    }
    found.sort_by(|a, b| b.seen.cmp(&a.seen));
    found.into_iter().find_map(|b| point_in(win, b).map(|p| (b.clone(), p)))
}

/// "click split", "press the export button", or just a name the person gave a button ("split"):
/// clicked straight away in the app in front when it was taught and still looks the same.
pub fn click_command(fg: isize, text: &str) -> Option<String> {
    if fg == 0 || crate::input::is_own(fg) {
        return None;
    }
    let win = crate::input::info(fg)?;
    if crate::input::is_browser_title(&win.title) {
        return None;
    }
    let n = strip_lead(&norm(text));
    let (want, labels_only) = match ["click on the ", "click the ", "click on ", "click ", "press the ", "tap the ", "tap on ", "tap ", "hit the "]
        .iter()
        .find_map(|p| n.strip_prefix(p))
    {
        Some(r) => (r.trim_end_matches(" button").trim().to_string(), false),
        None if n.split_whitespace().count() <= 3 => (n.clone(), true),
        None => return None,
    };
    if want.is_empty() {
        return None;
    }
    let (b, (x, y)) = find(&win, &want, labels_only)?;
    let _g = crate::input::INPUT_LOCK.lock();
    crate::input::bring_to_front(fg);
    std::thread::sleep(std::time::Duration::from_millis(100));
    if crate::input::window_at(x, y) != fg {
        return None;
    }
    crate::input::click(x, y, false, false);
    crate::live::note(&format!("learn mode: clicked taught button \"{}\" at {x},{y}", b.call()));
    Some(format!("Clicked {}.", b.call()))
}

/// For agents: the buttons the person showed Tandem in this app, with where they are now in the
/// screenshot's numbers, so an app that draws its own buttons (CapCut) is clicked by what was taught.
pub fn notes_for(win: &crate::input::WinInfo) -> Option<String> {
    let key = crate::learn::app_key(&win.title);
    if key.is_empty() {
        return None;
    }
    let map = load(&key);
    let mut lines = Vec::new();
    let mut list: Vec<&Button> = map.buttons.iter().filter(|b| !b.call().is_empty()).collect();
    list.sort_by(|a, b| b.seen.cmp(&a.seen));
    for b in list.into_iter().take(40) {
        let resized = (win.w - b.ww).abs() > 4 || (win.h - b.wh).abs() > 4;
        let x = if resized && b.dx > b.ww / 2 { win.x + win.w - b.rdx } else { win.x + b.dx };
        let y = if resized && b.dy > b.wh / 2 { win.y + win.h - b.rdy } else { win.y + b.dy };
        let (scale, ox, oy) = crate::screen::view_at((x, y));
        let (vx, vy) = (((f64::from(x - ox)) / scale).round() as i32, ((f64::from(y - oy)) / scale).round() as i32);
        lines.push(format!("\"{}\" at {vx},{vy}", b.call()));
    }
    if lines.is_empty() {
        return None;
    }
    Some(format!(
        "(Buttons the person showed Tandem in this app, with x,y in the screenshot's numbers. Click these by x,y when you need them; check the screenshot if the window looks different.)\n{}",
        lines.join("; ")
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn words() {
        assert!(super::command("teach me").is_some());
        assert!(super::active());
        assert!(super::command("stop teaching").is_some());
        assert!(!super::active());
        assert!(super::command("open notepad").is_none());
        assert!(super::sig_close(&[10, 20, 30], &[12, 22, 25]));
        assert!(!super::sig_close(&[10, 20, 30], &[200, 220, 250]));
    }
}
