//! Phase 5: learning a new app. The first time an agent works in an app, Tandem reads what the app
//! offers before the first step: every menu in its menu bar (opened and closed again through UI
//! Automation, never chosen), its ribbon tabs, and the buttons that show a shortcut. Nothing is
//! clicked, saved or deleted. In the background it also asks the server's how-to lookup for the
//! app's keyboard shortcuts from help pages on the web.
//!
//! What it learns is shared with every Tandem PC through Supabase (table tandem_app_knowledge, one row
//! per app, app version and Windows language), so an app only has to be learned once, by whoever opens
//! it first. Before reading the menus itself, Tandem asks for that row. A copy is kept in
//! %APPDATA%\Tandem\apps\<app>.txt (plain text, safe to edit or delete), so it also works offline,
//! and it is given to every agent that works in that app afterwards. Shortcuts for safe commands
//! ("Find", "New tab", "Zoom in") also become spoken shortcuts in macros.json, so saying the
//! command's name with that app in front presses the keys at once, with no AI.
use crate::input::{self, WinInfo};
use crate::state::Shared;
use std::path::PathBuf;
use std::sync::Arc;

/// How long the first-visit reading may take.
const BUDGET_MS: u128 = 6000;

/// The app part of a window title, as a file name: "Untitled - Notepad" -> "notepad".
pub fn app_key(title: &str) -> String {
    let parts: Vec<&str> = title.split(" - ").map(str::trim).filter(|p| !p.is_empty()).collect();
    let pick = parts
        .iter()
        .rev()
        .find(|p| !p.contains('\\') && !p.contains('/') && !p.rsplit('.').next().is_some_and(|e| e.len() <= 5 && e != **p))
        .or(parts.first())
        .copied()
        .unwrap_or("");
    pick.to_lowercase()
        .split_whitespace()
        .filter(|w| !w.chars().all(|c| c.is_ascii_digit()) && !w.ends_with('*'))
        .take(3)
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

fn dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Tandem").join("apps"))
}

fn file(key: &str) -> Option<PathBuf> {
    if key.is_empty() {
        return None;
    }
    dir().map(|d| d.join(format!("{key}.txt")))
}

/// What Tandem already knows about the app in this window, as text for the agent.
pub fn notes(win: &WinInfo) -> Option<String> {
    let t = std::fs::read_to_string(file(&app_key(&win.title))?).ok()?;
    let t = t.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.chars().take(4000).collect())
    }
}

/// The first time an agent works in this app: reads its menus and shortcuts (a few seconds), saves
/// them, and starts the web lookup in the background. Returns the notes for this run. Later visits
/// return the saved notes at once.
pub fn first_visit(shared: &Arc<Shared>, win: &WinInfo) -> Option<String> {
    if !shared.cfg.learn_apps || input::is_own(win.hwnd) {
        return None;
    }
    let key = app_key(&win.title);
    let path = file(&key)?;
    if path.exists() {
        return notes(win);
    }
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let (version, lang) = (app_version(win.hwnd), ui_lang());
    // 1. Learned already on some PC: taken from Supabase, nothing on screen is touched.
    if let Some(k) = crate::brain::app_knowledge(&shared.cfg, &key, &version, &lang) {
        let strs = |f: &str| -> Vec<String> {
            k.get(f).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
        };
        let items = strs("items");
        let help = strs("help");
        if !items.is_empty() || !help.is_empty() {
            let other = k.get("same_version").and_then(|v| v.as_bool()) == Some(false);
            let mut text = format!(
                "WHAT {} OFFERS (learned by Tandem{}):\n",
                key.to_uppercase(),
                if other { ", from another version of the app" } else { "" }
            );
            for l in &items {
                text.push_str(&format!("- {l}\n"));
            }
            if !help.is_empty() {
                text.push_str("\nFROM HELP PAGES ON THE WEB:\n");
                for h in &help {
                    text.push_str(&format!("- {h}\n"));
                }
            }
            let _ = std::fs::write(&path, &text);
            let cuts: Vec<(String, String)> = k
                .get("shortcuts")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|s| Some((s.get("say")?.as_str()?.to_string(), s.get("keys")?.as_str()?.to_string())))
                        .filter(|(say, keys)| macro_of(&format!("x > {say} ({keys})")).is_some())
                        .collect()
                })
                .unwrap_or_default();
            let added = crate::macros::add_learned(&key.replace('-', " "), &cuts);
            crate::live::note(&format!("{key}: already learned on another PC, {} items, {added} spoken shortcuts", items.len()));
            crate::metrics::write("learn", serde_json::json!({ "app": key, "from": "shared", "items": items.len() }));
            return Some(text);
        }
    }
    // 2. Nobody has learned it yet: read its menus here, then share them.
    let lines = {
        let _g = input::INPUT_LOCK.lock();
        input::bring_to_front(win.hwnd);
        std::thread::sleep(std::time::Duration::from_millis(150));
        match crate::uia::Uia::new() {
            Ok(u) => u.explore_app(win.hwnd, BUDGET_MS),
            Err(_) => Vec::new(),
        }
    };
    let mut text = format!("WHAT {} OFFERS (read from its menus on a first visit):\n", key.to_uppercase());
    if lines.is_empty() {
        text.push_str("(no menu bar or shortcuts could be read)\n");
    } else {
        for l in &lines {
            text.push_str("- ");
            text.push_str(l);
            text.push('\n');
        }
    }
    let _ = std::fs::write(&path, &text);
    let found: Vec<(String, String)> = lines.iter().filter_map(|l| macro_of(l)).collect();
    let added = crate::macros::add_learned(&key.replace('-', " "), &found);
    if !lines.is_empty() {
        crate::brain::log(
            &shared.cfg,
            "app_put",
            serde_json::json!({
                "app": key, "version": version, "lang": lang, "items": lines,
                "shortcuts": found.iter().map(|(s, k)| serde_json::json!({ "say": s, "keys": k })).collect::<Vec<_>>(),
            }),
            10,
        );
    }
    crate::live::note(&format!(
        "learned {key} on a first visit: {} menu items and shortcuts, {added} new spoken shortcuts, shared with every Tandem PC",
        lines.len()
    ));
    crate::metrics::write("learn", serde_json::json!({ "app": key, "from": "menus", "items": lines.len(), "macros": added }));
    help_pages(shared, &key, &win.title, path.clone(), version, lang);
    Some(text)
}

/// Puts what Tandem knows about the app in this window into the agent's history, once per run
/// (learning it first on a first visit). Browsers are left out: their pages change, not their menus.
pub fn give(shared: &Arc<Shared>, win: &WinInfo, history: &mut Vec<String>) {
    // Buttons the person showed Tandem in learn mode (teach.rs), with where they are now.
    if !history.iter().any(|h| h.starts_with("(Buttons the person showed")) {
        if let Some(n) = crate::teach::notes_for(win) {
            history.push(n);
        }
    }
    const MARK: &str = "(What this app offers, learned";
    if input::is_browser_title(&win.title) || history.iter().any(|h| h.starts_with(MARK)) {
        return;
    }
    if let Some(n) = first_visit(shared, win) {
        let n: String = n.chars().take(2500).collect();
        history.push(format!(
            "{MARK} from its own menus; use these menus and shortcuts instead of guessing. Nothing here was clicked.)\n{n}"
        ));
    }
}

/// The app's shortcuts from help pages on the web, through the server's how-to lookup (cached as a
/// playbook there). Added to the notes when it arrives; nothing on screen is touched.
fn help_pages(shared: &Arc<Shared>, key: &str, title: &str, path: PathBuf, version: String, lang: String) {
    let cfg = shared.cfg.clone();
    let key = key.to_string();
    let title = title.to_string();
    std::thread::spawn(move || {
        let q = format!("most useful keyboard shortcuts and where the main menus are in {key}");
        match crate::brain::lookup(&cfg, &key, &title, &q, "learn the app on a first visit") {
            Ok(h) if !h.steps.is_empty() || !h.tips.is_empty() => {
                let mut add = String::from("\nFROM HELP PAGES ON THE WEB:\n");
                for s in h.steps.iter().chain(h.tips.iter()).take(10) {
                    add.push_str("- ");
                    add.push_str(s);
                    add.push('\n');
                }
                if let Ok(mut t) = std::fs::read_to_string(&path) {
                    t.push_str(&add);
                    let _ = std::fs::write(&path, t);
                }
                let help: Vec<&String> = h.steps.iter().chain(h.tips.iter()).take(10).collect();
                crate::brain::log(&cfg, "app_put", serde_json::json!({ "app": key, "version": version, "lang": lang, "help": help }), 10);
                crate::live::note(&format!("learned {key}: added shortcuts from help pages"));
            }
            Ok(_) => crate::live::note(&format!("learned {key}: the help pages had nothing to add")),
            Err(e) => crate::live::note(&format!("learned {key}: help page lookup failed ({})", e.chars().take(100).collect::<String>())),
        }
    });
}

/// The app's major version ("11" for Notepad 11.2408), from its program file. Empty when it can't be read.
#[cfg(windows)]
fn app_version(hwnd: isize) -> String {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn CloseHandle(h: *mut c_void) -> i32;
        fn QueryFullProcessImageNameW(h: *mut c_void, flags: u32, name: *mut u16, size: *mut u32) -> i32;
    }
    #[link(name = "version")]
    extern "system" {
        fn GetFileVersionInfoSizeW(file: *const u16, handle: *mut u32) -> u32;
        fn GetFileVersionInfoW(file: *const u16, handle: u32, len: u32, data: *mut c_void) -> i32;
        fn VerQueryValueW(block: *const c_void, sub: *const u16, buf: *mut *mut c_void, len: *mut u32) -> i32;
    }
    let pid = input::pid_of(hwnd);
    if pid == 0 {
        return String::new();
    }
    // SAFETY: plain Win32 calls with buffers that live for the whole call; every handle is closed.
    unsafe {
        let h = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
        if h.is_null() {
            return String::new();
        }
        let mut buf = vec![0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut size);
        CloseHandle(h);
        if ok == 0 || size == 0 {
            return String::new();
        }
        buf.truncate(size as usize);
        buf.push(0);
        let mut dummy = 0u32;
        let len = GetFileVersionInfoSizeW(buf.as_ptr(), &mut dummy);
        if len == 0 {
            return String::new();
        }
        let mut data = vec![0u8; len as usize];
        if GetFileVersionInfoW(buf.as_ptr(), 0, len, data.as_mut_ptr() as *mut c_void) == 0 {
            return String::new();
        }
        let root: Vec<u16> = "\\".encode_utf16().chain(std::iter::once(0)).collect();
        let mut p: *mut c_void = std::ptr::null_mut();
        let mut plen = 0u32;
        if VerQueryValueW(data.as_ptr() as *const c_void, root.as_ptr(), &mut p, &mut plen) == 0 || p.is_null() || plen < 16 {
            return String::new();
        }
        // VS_FIXEDFILEINFO: signature, struct version, then the file version's high word pair.
        let ms = *(p as *const u32).add(2);
        let major = ms >> 16;
        if major == 0 { String::new() } else { major.to_string() }
    }
}

#[cfg(not(windows))]
fn app_version(_hwnd: isize) -> String {
    String::new()
}

/// The Windows language, like "en-US", since menus are named in it.
#[cfg(windows)]
fn ui_lang() -> String {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultLocaleName(name: *mut u16, len: i32) -> i32;
    }
    let mut buf = [0u16; 85];
    // SAFETY: the buffer is 85 wide characters, as LOCALE_NAME_MAX_LENGTH asks.
    let n = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 1 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..(n - 1) as usize])
}

/// The system language from the locale, like "en-US".
#[cfg(not(windows))]
fn ui_lang() -> String {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|v| !v.is_empty() && v != "C" && v != "POSIX")
        .map(|v| v.split('.').next().unwrap_or("").replace('_', "-"))
        .unwrap_or_default()
}

/// Commands that are never made into spoken shortcuts: they change or lose work, or reach people.
const RISKY: &[&str] = &[
    "save", "delete", "remove", "close", "exit", "quit", "print", "send", "publish", "share", "upload", "clear",
    "discard", "revert", "replace all", "format", "erase", "sign", "log out", "logout", "uninstall", "install",
    "buy", "pay", "restart", "shut", "empty", "reset", "overwrite", "export", "import", "new window", "cut",
];

/// "Edit > Find... (Ctrl+F)" -> ("find", "ctrl+f") for a safe command with a plain shortcut.
fn macro_of(line: &str) -> Option<(String, String)> {
    let (left, keys) = line.rsplit_once(" (")?;
    let keys = keys.trim_end_matches(')').trim();
    let name = left.rsplit(" > ").next()?.trim().trim_end_matches("...").trim_end_matches('…').trim();
    let say = name.to_lowercase();
    if say.is_empty() || say.split_whitespace().count() > 4 || !say.chars().all(|c| c.is_alphanumeric() || c == ' ' || c == '\'') {
        return None;
    }
    if RISKY.iter().any(|r| say.contains(r)) {
        return None;
    }
    let combo: Vec<String> = keys
        .split('+')
        .map(|k| match k.trim().to_lowercase().as_str() {
            "control" | "ctrl" => "ctrl".to_string(),
            "del" => "delete".to_string(),
            "esc" => "esc".to_string(),
            o => o.to_string(),
        })
        .collect();
    let ok = combo.len() <= 4
        && combo.iter().all(|k| {
            matches!(k.as_str(), "ctrl" | "shift" | "alt" | "tab" | "space" | "home" | "end" | "up" | "down" | "left" | "right")
                || (k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()))
                || (k.starts_with('f') && k[1..].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)))
        })
        && combo.iter().any(|k| matches!(k.as_str(), "ctrl" | "alt") || k.starts_with('f'));
    if !ok {
        return None;
    }
    Some((say, combo.join("+")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_safe_shortcuts() {
        assert_eq!(app_key("Untitled - Notepad"), "notepad");
        assert_eq!(app_key("Adobe Premiere Pro 2025 - C:\\x.prproj"), "adobe-premiere-pro");
        assert_eq!(macro_of("Edit > Find... (Ctrl+F)"), Some(("find".into(), "ctrl+f".into())));
        assert_eq!(macro_of("View > Zoom in (Ctrl+Plus)"), None);
        assert_eq!(macro_of("Edit > Go to (Ctrl+G)"), Some(("go to".into(), "ctrl+g".into())));
        assert_eq!(macro_of("File > Save (Ctrl+S)"), None);
        assert_eq!(macro_of("File > Exit"), None);
        assert_eq!(macro_of("Edit > Delete (Del)"), None);
        assert_eq!(macro_of("tab: Home"), None);
    }
}
