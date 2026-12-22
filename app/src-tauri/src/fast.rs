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

/// A shut down or restart Remy asked about and is waiting on a yes for, with when it was asked.
static POWER_ASKED: std::sync::Mutex<Option<(&'static str, std::time::Instant)>> = std::sync::Mutex::new(None);

/// "shut down my PC", "restart the computer", "put my laptop to sleep", "lock my PC": done through
/// Windows itself, never by pressing keys in whatever app is in front. Shutting down and restarting
/// ask first ("say yes"), and apps with unsaved work can still stop Windows and ask you.
pub fn power(text: &str) -> Option<String> {
    let mut n = norm(text);
    for lead in ["hey remy ", "remy ", "hey tandem ", "tandem ", "please ", "can you ", "could you "] {
        if let Some(r) = n.strip_prefix(lead) {
            n = r.to_string();
        }
    }
    let n = n.trim_end_matches(" please").trim().to_string();
    let asked = POWER_ASKED.lock().ok().and_then(|mut g| {
        let v = *g;
        *g = None;
        v
    });
    if let Some((what, at)) = asked.filter(|(_, at)| at.elapsed().as_secs() <= 45) {
        let _ = at;
        let yes = matches!(n.as_str(), "yes" | "yeah" | "yep" | "yes please" | "do it" | "go ahead" | "confirm" | "sure" | "ok" | "okay")
            || n == format!("yes {}", if what == "shutdown" { "shut down" } else { "restart" });
        if yes {
            let args = if what == "shutdown" { "/s /t 0" } else { "/r /t 0" };
            return Some(match crate::shell::open("shutdown.exe", args) {
                Ok(()) => (if what == "shutdown" { "Shutting down your PC." } else { "Restarting your PC." }).to_string(),
                Err(e) => format!("Windows didn't let me: {e}"),
            });
        }
        if matches!(n.as_str(), "no" | "nope" | "cancel" | "don't" | "dont" | "never mind" | "nevermind" | "stop") {
            return Some("Okay, I won't.".into());
        }
    }
    let pc = [" pc", " computer", " laptop", " machine"]
        .iter()
        .any(|w| format!(" {n}").contains(w));
    let has = |ws: &[&str]| ws.iter().any(|w| format!(" {n} ").contains(&format!(" {w} ")));
    if pc && has(&["shut down", "shutdown", "turn off", "power off", "switch off", "power down"]) {
        if let Ok(mut g) = POWER_ASKED.lock() {
            *g = Some(("shutdown", std::time::Instant::now()));
        }
        return Some("Shut down your PC? Save your work first. Say yes to go ahead.".into());
    }
    if pc && has(&["restart", "reboot"]) {
        if let Ok(mut g) = POWER_ASKED.lock() {
            *g = Some(("restart", std::time::Instant::now()));
        }
        return Some("Restart your PC? Save your work first. Say yes to go ahead.".into());
    }
    if pc && has(&["sleep"]) {
        return Some(match crate::shell::open("rundll32.exe", "powrprof.dll,SetSuspendState 0,1,0") {
            Ok(()) => "Putting your PC to sleep.".into(),
            Err(e) => format!("Windows didn't let me: {e}"),
        });
    }
    if (pc || has(&["screen"])) && has(&["lock"]) {
        return Some(match crate::shell::open("rundll32.exe", "user32.dll,LockWorkStation") {
            Ok(()) => "Locked.".into(),
            Err(e) => format!("Windows didn't let me: {e}"),
        });
    }
    None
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
    fn power_words() {
        assert!(super::power("shut down my pc").unwrap().contains("Say yes"));
        assert!(super::power("restart chrome").is_none());
        assert!(super::power("turn off the lights").is_none());
        assert!(super::power("restart the computer").unwrap().contains("Say yes"));
        assert_eq!(super::power("no").as_deref(), Some("Okay, I won't."));
        assert!(super::power("yes").is_none());
        assert!(super::power("turn off windows defender").is_none());
        assert!(super::power("lock my pc").is_some() || cfg!(not(windows)));
    }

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

/// "Play the movie Obsession", "open Obsession in my downloads", "double click Obsession" (with
/// File Explorer in front): the file is found in the person's own folders and opened in its own app,
/// the way a double-click does. No clicking through File Explorer, so it is fast and exact.
pub fn open_file(text: &str, front_title: &str) -> Option<String> {
    let n = norm(text);
    let mut rest = n.as_str();
    for lead in ["hey tandem ", "tandem ", "remy ", "okay ", "ok ", "please ", "can you ", "could you ", "now ", "oh i mean "] {
        rest = rest.strip_prefix(lead).unwrap_or(rest);
    }
    let verbs = ["double click on ", "double click ", "play ", "watch ", "open up ", "open ", "launch ", "start ", "click on ", "click "];
    let (verb, mut name) = verbs.iter().find_map(|v| rest.strip_prefix(v).map(|r| (v.trim(), r.to_string())))?;
    let explorer_front = front_title.ends_with("File Explorer");
    // Words that say it is a file ("the movie", "in my downloads"); without them, plain "open X" is
    // left to the app and website routes unless File Explorer is in front.
    let file_words = [" movie", " film", " video", " song", " music", " file", " document", " pdf", " picture", " photo", " download"];
    let padded = format!(" {name} ");
    let says_file = file_words.iter().any(|w| padded.contains(w)) || matches!(verb, "play" | "watch") || explorer_front;
    if !says_file || (verb.starts_with("click") && !explorer_front) {
        return None;
    }
    // Where to look first: a folder the person named, or the one File Explorer shows.
    let folders = crate::agents::user_folders();
    let mut order: Vec<String> = Vec::new();
    for (label, path) in &folders {
        if padded.contains(&format!(" {label} ")) || padded.contains(&format!(" {} ", label.trim_end_matches('s'))) {
            order.push(path.clone());
        }
    }
    if explorer_front {
        let shown = front_title.trim_end_matches("File Explorer").trim_end_matches(" - ").trim().to_lowercase();
        if let Some((_, p)) = folders.iter().find(|(l, _)| *l == shown) {
            order.insert(0, p.clone());
        }
    }
    for (_, p) in &folders {
        if !order.contains(p) {
            order.push(p.clone());
        }
    }
    // What is left once the filler is gone is the file's name.
    for cut in [" in my ", " in the ", " in ", " from my ", " from ", " on my ", " on the ", " to open it", " again", " for me", " please", " double click", " click ", " okay", " yeah"] {
        if let Some(i) = name.find(cut) {
            name.truncate(i);
        }
    }
    let filler = ["the", "a", "my", "movie", "film", "video", "song", "file", "document", "pdf", "titled", "called", "named", "it", "that", "this", "on"];
    let words: Vec<String> = name.split_whitespace().filter(|w| !filler.contains(w)).map(|w| w.to_string()).collect();
    if words.is_empty() || words.iter().all(|w| w.len() < 3) {
        return None;
    }
    let media = matches!(verb, "play" | "watch");
    let found = find_file(&order, &words, media)?;
    let file_name = std::path::Path::new(&found).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    // Programs and scripts are never started this way: only documents, media and folders.
    let ext = std::path::Path::new(&found).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if ["exe", "com", "bat", "cmd", "ps1", "vbs", "vbe", "js", "jse", "wsf", "scr", "msi", "msix", "appx", "reg", "hta", "cpl", "jar"].contains(&ext.as_str()) {
        return Some(format!("{file_name} is a program, so I won't start it myself. Open it yourself if you trust it."));
    }
    match crate::shell::open(&found, "") {
        Ok(()) => Some(format!("Opening {file_name}.")),
        Err(e) => Some(format!("Found {file_name} but Windows couldn't open it: {e}")),
    }
}

/// The best file (or folder) in these folders, and one level of folders inside them, whose name
/// holds every word asked for. Media files win when the person said "play".
fn find_file(dirs: &[String], words: &[String], media: bool) -> Option<String> {
    const MEDIA: [&str; 14] = ["mp4", "mkv", "avi", "mov", "wmv", "webm", "m4v", "flv", "mp3", "wav", "m4a", "flac", "aac", "ogg"];
    let squash = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let wanted: Vec<String> = words.iter().map(|w| squash(w)).filter(|w| !w.is_empty()).collect();
    // Spoken requests carry extra words ("click Obsession, double click to open it"), so a file
    // needs most of the words, or one long distinctive one, rather than every single word.
    let mut best: Option<(u8, usize, String)> = None;
    let consider = |path: &std::path::Path, best: &mut Option<(u8, usize, String)>| {
        let name = path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        let flat = squash(&name);
        let hits: Vec<&String> = wanted.iter().filter(|w| w.len() >= 3 && flat.contains(w.as_str())).collect();
        let enough = !hits.is_empty() && (hits.len() * 2 >= wanted.len() || hits.iter().any(|w| w.len() >= 5));
        if !enough {
            return;
        }
        let missed = (wanted.len() - hits.len()) as u8;
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let is_media = MEDIA.contains(&ext.as_str());
        let partial = name.to_lowercase().ends_with(".crdownload") || name.to_lowercase().ends_with(".part") || name.to_lowercase().ends_with(".tmp");
        if partial {
            return;
        }
        let kind: u8 = if media && is_media { 0 } else if media && path.is_dir() { 1 } else if is_media || path.is_file() { 2 } else { 3 };
        let rank = missed * 4 + kind;
        let key = (rank, name.len());
        if best.as_ref().map_or(true, |(r, l, _)| key < (*r, *l)) {
            *best = Some((rank, name.len(), path.to_string_lossy().to_string()));
        }
    };
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for e in rd.flatten().take(5000) {
            let p = e.path();
            consider(&p, &mut best);
            if p.is_dir() {
                if let Ok(inner) = std::fs::read_dir(&p) {
                    for e2 in inner.flatten().take(500) {
                        consider(&e2.path(), &mut best);
                    }
                }
            }
        }
        if best.as_ref().is_some_and(|(r, _, _)| *r == 0) {
            break;
        }
    }
    let (_, _, path) = best?;
    // A folder holding the movie: open the movie inside it rather than the folder.
    if media && std::path::Path::new(&path).is_dir() {
        if let Ok(rd) = std::fs::read_dir(&path) {
            let mut vids: Vec<_> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().map(|e| MEDIA.contains(&e.to_string_lossy().to_lowercase().as_str())).unwrap_or(false))
                .collect();
            vids.sort_by_key(|p| std::cmp::Reverse(p.metadata().map(|m| m.len()).unwrap_or(0)));
            if let Some(v) = vids.first() {
                return Some(v.to_string_lossy().to_string());
            }
        }
    }
    Some(path)
}
