//! Commands that need no AI: closing an app, stopping, and "no, don't..." that cancels what was
//! queued. Each check is cheap and strict, so a normal request is never mistaken for one.
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Bumped when you say stop, cancel or "no, don't...": queued commands from before are dropped.
static CANCEL_GEN: AtomicU64 = AtomicU64::new(0);

pub fn cancel_gen() -> u64 {
    CANCEL_GEN.load(Ordering::SeqCst)
}

/// Drops every command that was queued but has not started yet.
pub fn cancel_queued() {
    CANCEL_GEN.fetch_add(1, Ordering::SeqCst);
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

/// "stop", "cancel that", "never mind": stop what is running and what is queued.
pub fn is_stop(c: &str) -> bool {
    matches!(
        norm(c).as_str(),
        "stop" | "stop it" | "stop that" | "stop now" | "stop everything" | "stop all" | "cancel" | "cancel that"
            | "cancel it" | "cancel everything" | "never mind" | "nevermind" | "abort" | "halt"
    )
}

/// "no, don't close Notepad", "wait", "scratch that": not a command, it takes back what came before.
pub fn is_negation(c: &str) -> bool {
    let n = norm(c);
    n == "no"
        || n == "wait"
        || n == "no no"
        || ["no ", "don't ", "dont ", "do not ", "wait ", "scratch that", "never mind "]
            .iter()
            .any(|p| n.starts_with(p))
}

/// "close Calculator", "quit Paint": the app's own window gets Alt+F4, exactly as if you pressed it,
/// so it can still ask to save. Browsers are left to the agents, so no tabs are thrown away.
pub fn close_app(text: &str) -> Option<String> {
    let n = norm(text);
    let mut rest = n.as_str();
    for lead in ["hey tandem ", "tandem ", "please ", "can you ", "could you ", "now "] {
        rest = rest.strip_prefix(lead).unwrap_or(rest);
    }
    let name = ["close the ", "close ", "quit ", "exit "].iter().find_map(|v| rest.strip_prefix(v))?;
    let name = name.trim_end_matches(" app").trim_end_matches(" window").trim_end_matches(" please").trim();
    let words = name.split_whitespace().count();
    if name.is_empty() || words > 4 || format!(" {name} ").contains(" and ") || format!(" {name} ").contains(" then ") {
        return None;
    }
    let browsers = ["chrome", "edge", "firefox", "brave", "opera", "browser", "tab", "tabs"];
    if browsers.iter().any(|b| name.contains(b)) {
        return None;
    }
    let wins = crate::input::windows();
    let t = |w: &crate::input::WinInfo| w.title.to_lowercase();
    let found = wins
        .iter()
        .find(|w| t(w) == name || t(w).ends_with(&format!(" - {name}")) || t(w).ends_with(&format!(" \u{2013} {name}")))
        .or_else(|| wins.iter().find(|w| t(w).contains(name)))?
        .clone();
    if !crate::input::bring_to_front(found.hwnd) {
        return None;
    }
    std::thread::sleep(Duration::from_millis(200));
    if crate::input::foreground() != found.hwnd {
        return None;
    }
    crate::input::press_keys("alt+f4").ok()?;
    let title: String = found.title.chars().take(60).collect();
    Some(format!("Closed {title}."))
}

/// "type hello world", "dictate see you at five": the words go straight into the window you are
/// working in, typed like a keyboard, with no AI. Anything naming another app ("type hi in
/// Notepad") or a second step ("type hi then press enter") is left to the planner.
pub fn dictate(fg: isize, text: &str) -> Option<String> {
    let t = text.trim();
    let lower = t.to_lowercase();
    let mut body = None;
    for lead in ["hey tandem, ", "tandem, ", "hey tandem ", "tandem "] {
        if lower.starts_with(lead) {
            return dictate(fg, &t[lead.len()..]);
        }
    }
    for p in ["type out ", "dictate ", "type "] {
        if lower.starts_with(p) {
            body = Some(t[p.len()..].trim());
            break;
        }
    }
    let mut body = body?.trim_matches(|c: char| c == '"' || c == '\u{201c}' || c == '\u{201d}').trim().to_string();
    let lb = format!(" {} ", body.to_lowercase());
    if body.is_empty() || lb.contains(" then ") || lb.contains(" and press ") || lb.contains(" and send") || lb.contains(" into ") {
        return None;
    }
    // "... in Notepad" / "... on WhatsApp": a target app, so the planner decides.
    if let Some((_, tail)) = lb.trim().rsplit_once(" in ").or_else(|| lb.trim().rsplit_once(" on ")) {
        let tail = tail.trim().trim_end_matches(['.', '!']).trim_start_matches("the ").trim();
        if !tail.is_empty() && tail.split_whitespace().count() <= 3 {
            let named_window = crate::input::windows().iter().any(|w| w.title.to_lowercase().contains(tail));
            if named_window || crate::apps::find_exact(tail).is_some() {
                return None;
            }
        }
    }
    // Speech adds a full stop to short phrases; "type hello world" means just those words.
    if body.split_whitespace().count() <= 4 && body.ends_with('.') && !body[..body.len() - 1].contains('.') {
        body.pop();
    }
    if fg == 0 || crate::input::is_own(fg) || !crate::input::is_shown(fg) {
        return None;
    }
    crate::input::bring_to_front(fg);
    std::thread::sleep(Duration::from_millis(120));
    if crate::input::foreground() != fg {
        return None;
    }
    crate::input::type_text(&body);
    let title: String = crate::input::info(fg).map(|w| w.title).unwrap_or_default().chars().take(50).collect();
    Some(if title.is_empty() { "Typed it.".to_string() } else { format!("Typed it into {title}.") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_and_negation() {
        assert!(is_stop("Stop."));
        assert!(is_stop("never mind"));
        assert!(!is_stop("stop the music in Spotify"));
        assert!(is_negation("No, no, don't close Notepad"));
        assert!(is_negation("don't close it"));
        assert!(!is_negation("notepad"));
        assert!(!is_negation("open Notepad"));
    }
}
