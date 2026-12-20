//! Phase 5: learning a new app. The first time an agent works in an app, Tandem reads what the app
//! offers before the first step: every menu in its menu bar (opened and closed again through UI
//! Automation, never chosen), its ribbon tabs, and the buttons that show a shortcut. Nothing is
//! clicked, saved or deleted. In the background it also asks the server's how-to lookup for the
//! app's keyboard shortcuts from help pages on the web.
//!
//! What it learns is kept in %APPDATA%\Tandem\apps\<app>.txt (plain text, safe to edit or delete)
//! and given to every agent that works in that app afterwards. Shortcuts for safe commands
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
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(&path, &text);
    let added = add_macros(&key, &lines);
    crate::live::note(&format!(
        "learned {key} on a first visit: {} menu items and shortcuts, {added} new spoken shortcuts",
        lines.len()
    ));
    crate::metrics::write("learn", serde_json::json!({ "app": key, "items": lines.len(), "macros": added }));
    help_pages(shared, &key, &win.title, path.clone());
    Some(text)
}

/// Puts what Tandem knows about the app in this window into the agent's history, once per run
/// (learning it first on a first visit). Browsers are left out: their pages change, not their menus.
pub fn give(shared: &Arc<Shared>, win: &WinInfo, history: &mut Vec<String>) {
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
fn help_pages(shared: &Arc<Shared>, key: &str, title: &str, path: PathBuf) {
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
                crate::live::note(&format!("learned {key}: added shortcuts from help pages"));
            }
            Ok(_) => crate::live::note(&format!("learned {key}: the help pages had nothing to add")),
            Err(e) => crate::live::note(&format!("learned {key}: help page lookup failed ({})", e.chars().take(100).collect::<String>())),
        }
    });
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

fn add_macros(app_key: &str, lines: &[String]) -> usize {
    let app = app_key.replace('-', " ");
    let found: Vec<(String, String)> = lines.iter().filter_map(|l| macro_of(l)).collect();
    crate::macros::add_learned(&app, &found)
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
