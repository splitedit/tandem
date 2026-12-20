//! App shortcuts said out loud: "cut here" in Premiere Pro presses Ctrl+K at once, with no AI.
//! Five Premiere Pro ones come built in, and you can teach more for any app by saying
//! "when I say clean up, press control shift a" while that app is in front. They are kept in
//! %APPDATA%\Tandem\macros.json, which you can also edit by hand.
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::Duration;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Macro {
    /// A word from the app's window title, lower case ("premiere pro", "notepad").
    pub app: String,
    /// What you say, any of these.
    pub say: Vec<String>,
    /// The keys, like "ctrl+k" or "shift+delete".
    pub keys: String,
}

fn defaults() -> Vec<Macro> {
    let m = |say: &[&str], keys: &str| Macro { app: "premiere pro".into(), say: say.iter().map(|s| s.to_string()).collect(), keys: keys.into() };
    vec![
        m(&["cut here", "cut at the playhead", "split the clip", "split clip", "add edit", "razor here"], "ctrl+k"),
        m(&["ripple delete", "ripple delete that", "delete the gap"], "shift+delete"),
        m(&["add a marker", "add marker", "marker", "mark this", "drop a marker"], "m"),
        m(&["export", "export media", "export the video", "export this"], "ctrl+m"),
        m(&["play", "pause", "play pause", "stop playback", "play it"], "space"),
    ]
}

static LIST: Mutex<Option<Vec<Macro>>> = Mutex::new(None);

fn file() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("Tandem").join("macros.json"))
}

fn load() -> Vec<Macro> {
    if let Ok(g) = LIST.lock() {
        if let Some(v) = g.as_ref() {
            return v.clone();
        }
    }
    let v = file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str::<Vec<Macro>>(&t).ok())
        .unwrap_or_else(|| {
            let d = defaults();
            save(&d);
            d
        });
    if let Ok(mut g) = LIST.lock() {
        *g = Some(v.clone());
    }
    v
}

fn save(v: &[Macro]) {
    if let Some(p) = file() {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(t) = serde_json::to_string_pretty(v) {
            let _ = std::fs::write(p, t);
        }
    }
    if let Ok(mut g) = LIST.lock() {
        *g = Some(v.to_vec());
    }
}

fn norm(s: &str) -> String {
    let n: String = s
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '\'' { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut r = n.as_str();
    for lead in ["hey tandem ", "tandem ", "please ", "now "] {
        r = r.strip_prefix(lead).unwrap_or(r);
    }
    r.strip_suffix(" please").unwrap_or(r).to_string()
}

/// The app part of a window title: "Adobe Premiere Pro 2025 - C:\x.prproj" -> "adobe premiere pro",
/// "Untitled - Notepad" -> "notepad".
fn app_of(title: &str) -> String {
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
}

/// Spoken keys to a key combo: "control shift a" -> "ctrl+shift+a".
fn keys_of(said: &str) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    for w in norm(said).split_whitespace() {
        let k = match w {
            "plus" | "and" | "the" | "key" | "keys" => continue,
            "control" | "ctrl" => "ctrl",
            "shift" => "shift",
            "alt" | "option" => "alt",
            "windows" | "win" => "win",
            "enter" | "return" => "enter",
            "escape" | "esc" => "esc",
            "space" | "spacebar" => "space",
            "delete" | "del" => "delete",
            "backspace" => "backspace",
            "tab" => "tab",
            "up" | "down" | "left" | "right" | "home" | "end" => w,
            w if w.len() == 1 => w,
            w if w.starts_with('f') && w[1..].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)) => w,
            _ => return None,
        };
        out.push(k.to_string());
    }
    if out.is_empty() || out.len() > 4 {
        return None;
    }
    Some(out.join("+"))
}

/// "when I say X press Y" (or "... hit Y"): a new shortcut for the app in front. Returns the reply.
pub fn teach(fg: isize, text: &str) -> Option<String> {
    let n = norm(text);
    let rest = n.strip_prefix("when i say ").or_else(|| n.strip_prefix("whenever i say "))?;
    let (phrase, keys) = [" press ", " hit ", " use "].iter().find_map(|sep| rest.split_once(sep))?;
    let phrase = phrase.trim().trim_end_matches(" just").trim().to_string();
    let title = crate::input::info(fg).map(|w| w.title).unwrap_or_default();
    let (keys, app) = match keys.rsplit_once(" in ") {
        Some((k, a)) if keys_of(k).is_some() => (k.to_string(), a.trim().to_string()),
        _ => (keys.to_string(), app_of(&title)),
    };
    let Some(combo) = keys_of(&keys) else {
        return Some(format!("I didn't catch the keys in \"{keys}\". Say them like \"control shift a\"."));
    };
    if phrase.is_empty() || app.is_empty() {
        return Some("Open the app first, then tell me the shortcut while it's in front.".into());
    }
    let mut v = load();
    v.retain(|m| !(m.app == app && m.say.iter().any(|s| s == &phrase)));
    v.push(Macro { app: app.clone(), say: vec![phrase.clone()], keys: combo.clone() });
    save(&v);
    Some(format!("Got it: in {app}, \"{phrase}\" presses {combo}."))
}

/// A known shortcut for the app in front: pressed right away. Returns the reply.
pub fn run(fg: isize, text: &str) -> Option<String> {
    if fg == 0 || crate::input::is_own(fg) {
        return None;
    }
    let said = norm(text);
    if said.is_empty() || said.split_whitespace().count() > 6 {
        return None;
    }
    let title = crate::input::info(fg).map(|w| w.title.to_lowercase()).unwrap_or_default();
    let m = load().into_iter().find(|m| !m.app.is_empty() && title.contains(&m.app) && m.say.iter().any(|s| norm(s) == said))?;
    crate::input::bring_to_front(fg);
    std::thread::sleep(Duration::from_millis(120));
    if crate::input::foreground() != fg {
        return None;
    }
    crate::input::press_keys(&m.keys).ok()?;
    Some(format!("Pressed {}.", m.keys))
}

/// Shortcuts read from an app's own menus on a first visit (learn.rs): each becomes a spoken
/// shortcut for that app, unless one with the same words is already there. Returns how many were added.
pub fn add_learned(app: &str, found: &[(String, String)]) -> usize {
    if app.trim().is_empty() || found.is_empty() {
        return 0;
    }
    let mut v = load();
    let mut added = 0;
    for (say, keys) in found {
        let taken = v.iter().any(|m| m.app == app && m.say.iter().any(|s| norm(s) == norm(say)));
        if !taken {
            v.push(Macro { app: app.to_string(), say: vec![say.clone()], keys: keys.clone() });
            added += 1;
        }
    }
    if added > 0 {
        save(&v);
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spoken_keys_and_titles() {
        assert_eq!(keys_of("control shift a").as_deref(), Some("ctrl+shift+a"));
        assert_eq!(keys_of("shift plus delete").as_deref(), Some("shift+delete"));
        assert_eq!(keys_of("make it bold"), None);
        assert_eq!(app_of("Adobe Premiere Pro 2025 - C:\\\\Work\\\\ad.prproj *"), "adobe premiere pro");
        assert_eq!(app_of("Untitled - Notepad"), "notepad");
    }
}
