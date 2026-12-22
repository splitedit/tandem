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

/// "close all apps", "close all running apps", "close everything": every app window on the screen
/// gets Alt+F4, as if you pressed it in each, so anything unsaved still asks first. Tandem's own
/// windows and the desktop and taskbar are left alone.
pub fn close_all(text: &str) -> Option<String> {
    let n = norm(text);
    let mut rest = n.as_str();
    for lead in ["hey tandem ", "tandem ", "remy ", "please ", "can you ", "could you ", "now "] {
        rest = rest.strip_prefix(lead).unwrap_or(rest);
    }
    let rest = rest.trim_end_matches(" please").trim();
    let all = [
        "close all apps", "close all the apps", "close all running apps", "close all open apps", "close all programs",
        "close all windows", "close all open windows", "close everything", "close all applications", "close all running applications",
        "quit all apps", "quit everything",
    ];
    if !all.contains(&rest) {
        return None;
    }
    let me = std::process::id();
    let skip = |t: &str| {
        let t = t.to_lowercase();
        t.is_empty() || t == "program manager" || t.starts_with("tandem") || t == "remy" || t.contains("windows input experience")
    };
    let wins: Vec<_> = crate::input::windows().into_iter().filter(|w| !skip(&w.title) && crate::input::pid_of(w.hwnd) != me).collect();
    if wins.is_empty() {
        return Some("Nothing to close.".into());
    }
    let mut closed = 0;
    for w in &wins {
        if crate::input::bring_to_front(w.hwnd) {
            std::thread::sleep(Duration::from_millis(150));
            if crate::input::foreground() == w.hwnd && crate::input::press_keys("alt+f4").is_ok() {
                closed += 1;
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }
    Some(format!("Closed {closed} of {} windows. Anything unsaved asks before it closes.", wins.len()))
}

/// The program file for apps whose windows don't carry the app's name.
fn exe_for(name: &str) -> Option<&'static str> {
    Some(match name {
        "file explorer" | "explorer" | "files" | "file manager" | "folders" | "folder" | "this pc" | "my computer" => "explorer.exe",
        "chrome" => "chrome.exe",
        "edge" | "microsoft edge" => "msedge.exe",
        "vs code" | "vscode" | "visual studio code" | "code" => "code.exe",
        "word" | "microsoft word" => "winword.exe",
        "excel" | "microsoft excel" => "excel.exe",
        "powerpoint" | "microsoft powerpoint" => "powerpnt.exe",
        "outlook" => "outlook.exe",
        "teams" | "microsoft teams" => "ms-teams.exe",
        "settings" => "systemsettings.exe",
        "calculator" => "calculatorapp.exe",
        "paint" => "mspaint.exe",
        "terminal" | "windows terminal" => "windowsterminal.exe",
        "task manager" => "taskmgr.exe",
        _ => return None,
    })
}

/// Does this program file belong to the app named? ("telegram" -> telegram.exe, "capcut" -> capcut.exe)
fn exe_matches(file: &str, name: &str, known: Option<&str>) -> bool {
    if file.is_empty() {
        return false;
    }
    if let Some(k) = known {
        return file == k || (k == "ms-teams.exe" && file == "teams.exe");
    }
    let stem = file.trim_end_matches(".exe");
    let squashed: String = name.chars().filter(|c| c.is_alphanumeric()).collect();
    stem == squashed || (squashed.len() >= 4 && stem.contains(&squashed)) || (stem.len() >= 4 && squashed.contains(stem))
}

/// "close Calculator", "quit Paint", "close Chrome": the app's own window gets Alt+F4, exactly as if
/// you pressed it, so it can still ask to save. Closing tabs is left to the agents.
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
    // "close the tab", "close all tabs" are for the agents; "close Chrome" closes the window here.
    if name.split_whitespace().any(|w| matches!(w, "tab" | "tabs")) {
        return None;
    }
    // "close it", "close that": which app is meant isn't said, so the planner works it out.
    if name.chars().count() < 3 || matches!(name, "it" | "this" | "that" | "them" | "everything" | "all" | "window" | "everything else") {
        return None;
    }
    let name = match name {
        "browser" | "the browser" | "google chrome" => "chrome",
        "note pad" => "notepad",
        n => n,
    };
    // Every window of that app: by its title ("Untitled - Notepad") or by its program
    // ("explorer.exe" for File Explorer, whose windows are named after the folder they show).
    let exe = exe_for(name);
    let me = std::process::id();
    let t = |w: &crate::input::WinInfo| w.title.to_lowercase();
    let wins: Vec<_> = crate::input::windows()
        .into_iter()
        .filter(|w| !w.title.trim().is_empty() && w.title != "Program Manager" && crate::input::pid_of(w.hwnd) != me)
        .filter(|w| {
            let title = t(w);
            title == name
                || title.ends_with(&format!(" - {name}"))
                || title.ends_with(&format!(" \u{2013} {name}"))
                || title.contains(name)
                || exe_matches(&crate::input::exe_of(w.hwnd), name, exe)
        })
        .collect();
    if wins.is_empty() {
        // A real app that just isn't open says so; anything else ("close the deal") is a job for the planner.
        return (exe.is_some() || crate::apps::find_exact(name).is_some()).then(|| format!("{name} isn't open."));
    }
    let mut closed = 0;
    for w in &wins {
        if crate::input::bring_to_front(w.hwnd) {
            std::thread::sleep(Duration::from_millis(200));
            if crate::input::foreground() == w.hwnd && crate::input::press_keys("alt+f4").is_ok() {
                closed += 1;
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }
    let first: String = wins[0].title.chars().take(60).collect();
    Some(match (closed, wins.len()) {
        (0, _) => format!("I couldn't close {name}: its window wouldn't come to the front."),
        (1, 1) => format!("Closed {first}."),
        (c, n) => format!("Closed {c} of {n} {name} windows."),
    })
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

/// What Tandem is about to do, in a few plain words, for the label by the cursor while the AI
/// plans ("Opening Chrome", "Searching jollof rice") instead of just "Thinking".
pub fn describe(cmd: &str) -> String {
    let c = cmd
        .trim()
        .trim_matches(|ch: char| matches!(ch, '“' | '”' | '"' | '.' | ',' | '!' | '?' | ' '))
        .trim();
    let mut c = c;
    // Only the first request of a sentence ("open Chrome, then ..."): the rest comes after it.
    let mut more = false;
    let lower_all = c.to_lowercase();
    if lower_all.len() == c.len() {
        for sep in [", then ", " and then ", " then ", ", and ", " and "] {
            if let Some(i) = lower_all.find(sep) {
                if i > 0 && i < c.len() && c.is_char_boundary(i) {
                    c = c[..i].trim();
                    more = true;
                    break;
                }
            }
        }
    }
    let mut lower = c.to_lowercase();
    let mut start = 0usize;
    if lower.len() == c.len() {
        loop {
            let before = start;
            for lead in ["please ", "can you ", "could you ", "now ", "just ", "okay ", "ok "] {
                if lower[start..].starts_with(lead) {
                    start += lead.len();
                }
            }
            if start == before {
                break;
            }
        }
    } else {
        lower = String::new();
    }
    const VERBS: &[(&str, &str)] = &[
        ("open up ", "Opening"), ("open ", "Opening"), ("launch ", "Opening"), ("start ", "Starting"),
        ("close ", "Closing"), ("quit ", "Closing"), ("search for ", "Searching"), ("search ", "Searching"),
        ("google ", "Searching"), ("look up ", "Looking up"), ("find ", "Finding"), ("play ", "Playing"),
        ("make ", "Making"), ("create ", "Making"), ("send ", "Sending"), ("go to ", "Going to"),
        ("show ", "Showing"), ("read ", "Reading"), ("summarize ", "Summarizing"), ("summarise ", "Summarizing"),
        ("check ", "Checking"), ("download ", "Downloading"), ("save ", "Saving"), ("copy ", "Copying"),
        ("paste ", "Pasting"), ("delete ", "Deleting"), ("move ", "Moving"), ("rename ", "Renaming"),
        ("reply ", "Replying"), ("draft ", "Drafting"), ("add ", "Adding"), ("set ", "Setting"),
        ("turn ", "Turning"), ("switch ", "Switching"), ("click ", "Clicking"), ("scroll ", "Scrolling"),
        ("explain ", "Explaining"), ("translate ", "Translating"), ("write ", "Writing"),
    ];
    let mut out = String::new();
    if !lower.is_empty() {
        let l = &lower[start..];
        if l.starts_with("type ") || l == "type" {
            out = "Typing".into();
        } else if let Some((v, label)) = VERBS.iter().find(|(v, _)| l.starts_with(*v)) {
            let obj = c[start + v.len()..].trim();
            let short: String = obj.chars().take(32).collect();
            let cut = if obj.chars().count() > 32 { "…" } else { "" };
            out = format!("{label} {short}{cut}").trim().to_string();
        } else if ["what", "how", "who", "when", "where", "why", "which", "is ", "are ", "does ", "do "]
            .iter()
            .any(|q| l.starts_with(q))
        {
            out = "Looking into it".into();
        }
    }
    if out.is_empty() {
        out = "Working on it".into();
    }
    if more {
        out.push('…');
    }
    out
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
