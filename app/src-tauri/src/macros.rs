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

/// Shortcuts that come built in, per app. `app` is matched against the window title in lower case,
/// so " - word" means a title ending in "- Word". Only actions that are safe and easy to undo are
/// here: nothing that sends, deletes files or closes anything.
const PACKS: &[(&str, &[(&[&str], &str)])] = &[
    // YouTube first, so "full screen" on a YouTube page means the video, not the browser.
    ("youtube", &[
        (&["pause", "play", "pause the video", "play the video", "pause it", "resume"], "k"),
        (&["mute", "unmute", "mute the video"], "m"),
        (&["full screen", "fullscreen", "exit full screen"], "f"),
        (&["skip ahead", "forward 10 seconds", "skip forward", "fast forward"], "l"),
        (&["rewind", "back 10 seconds", "go back 10 seconds", "skip back"], "j"),
        (&["next video", "play the next video", "skip this video"], "shift+n"),
        (&["captions", "subtitles", "turn on captions", "turn off captions", "turn on subtitles"], "c"),
        (&["speed up", "play faster", "faster"], "shift+period"),
        (&["slow down", "play slower", "slower"], "shift+comma"),
        (&["theater mode", "theatre mode"], "t"),
    ]),
    ("google chrome", BROWSER),
    ("edge", BROWSER),
    ("mozilla firefox", BROWSER),
    ("capcut", &[
        (&["play", "pause", "play it", "stop playback", "play pause"], "space"),
        (&["split", "split here", "split the clip", "split clip", "cut here", "cut the clip here"], "ctrl+b"),
        (&["undo", "undo that"], "ctrl+z"),
        (&["redo", "redo that"], "ctrl+shift+z"),
        (&["trim left", "delete left", "trim the start"], "q"),
        (&["trim right", "delete right", "trim the end"], "w"),
        (&["add a marker", "add marker", "marker", "mark this"], "m"),
        (&["export", "export the video", "export this"], "ctrl+e"),
        (&["zoom in", "zoom in the timeline"], "ctrl+equal"),
        (&["zoom out", "zoom out the timeline"], "ctrl+minus"),
        (&["delete the clip", "delete clip", "delete this clip"], "delete"),
        (&["copy", "copy the clip"], "ctrl+c"),
        (&["paste", "paste the clip"], "ctrl+v"),
        (&["select all", "select everything"], "ctrl+a"),
        (&["next frame", "one frame forward"], "right"),
        (&["previous frame", "one frame back"], "left"),
    ]),
    ("premiere pro", &[
        (&["undo", "undo that"], "ctrl+z"),
        (&["redo", "redo that"], "ctrl+shift+z"),
        (&["save", "save the project"], "ctrl+s"),
        (&["zoom in", "zoom in the timeline"], "equal"),
        (&["zoom out", "zoom out the timeline"], "minus"),
        (&["selection tool", "select tool"], "v"),
        (&["razor tool", "blade tool"], "c"),
        (&["next edit", "go to the next cut"], "down"),
        (&["previous edit", "go to the previous cut"], "up"),
    ]),
    ("photoshop", &[
        (&["undo", "undo that"], "ctrl+z"),
        (&["redo", "redo that"], "ctrl+shift+z"),
        (&["save", "save it"], "ctrl+s"),
        (&["zoom in"], "ctrl+equal"),
        (&["zoom out"], "ctrl+minus"),
        (&["fit on screen", "fit to screen"], "ctrl+0"),
        (&["deselect", "select none"], "ctrl+d"),
        (&["select all"], "ctrl+a"),
        (&["free transform", "transform"], "ctrl+t"),
        (&["duplicate layer", "duplicate the layer"], "ctrl+j"),
        (&["merge down", "merge layers"], "ctrl+e"),
        (&["invert", "invert colors", "invert colours"], "ctrl+i"),
        (&["brush", "brush tool"], "b"),
        (&["move tool"], "v"),
        (&["eraser", "eraser tool"], "e"),
        (&["crop", "crop tool"], "c"),
        (&["text tool", "type tool"], "t"),
        (&["bigger brush", "brush bigger"], "bracketright"),
        (&["smaller brush", "brush smaller"], "bracketleft"),
    ]),
    ("vlc media player", &[
        (&["play", "pause", "play pause"], "space"),
        (&["full screen", "fullscreen"], "f"),
        (&["mute", "unmute"], "m"),
        (&["volume up", "louder"], "ctrl+up"),
        (&["volume down", "quieter"], "ctrl+down"),
        (&["skip ahead", "forward 10 seconds", "fast forward"], "alt+right"),
        (&["rewind", "back 10 seconds", "skip back"], "alt+left"),
        (&["faster", "speed up"], "bracketright"),
        (&["slower", "slow down"], "bracketleft"),
        (&["next", "next video", "next song"], "n"),
        (&["previous", "previous video", "previous song"], "p"),
        (&["subtitles", "captions"], "v"),
    ]),
    ("visual studio code", &[
        (&["save", "save the file"], "ctrl+s"),
        (&["command palette"], "ctrl+shift+p"),
        (&["quick open", "open a file"], "ctrl+p"),
        (&["toggle terminal", "open the terminal", "show the terminal"], "ctrl+backquote"),
        (&["toggle sidebar", "hide the sidebar", "show the sidebar"], "ctrl+b"),
        (&["find"], "ctrl+f"),
        (&["search in files", "search everywhere"], "ctrl+shift+f"),
        (&["comment this line", "comment out", "toggle comment"], "ctrl+slash"),
        (&["format document", "format the file"], "shift+alt+f"),
        (&["go to line"], "ctrl+g"),
        (&["undo"], "ctrl+z"),
        (&["redo"], "ctrl+y"),
        (&["zoom in"], "ctrl+equal"),
        (&["zoom out"], "ctrl+minus"),
    ]),
    (" - word", &[
        (&["bold", "make it bold"], "ctrl+b"),
        (&["italic", "make it italic"], "ctrl+i"),
        (&["underline", "underline it"], "ctrl+u"),
        (&["center it", "centre it", "align center", "align centre"], "ctrl+e"),
        (&["align left"], "ctrl+l"),
        (&["align right"], "ctrl+r"),
        (&["justify", "justify it"], "ctrl+j"),
        (&["page break", "new page"], "ctrl+enter"),
        (&["bigger font", "increase the font size", "make the text bigger"], "ctrl+shift+period"),
        (&["smaller font", "decrease the font size", "make the text smaller"], "ctrl+shift+comma"),
        (&["find and replace", "replace"], "ctrl+h"),
        (&["new document"], "ctrl+n"),
    ]),
    (" - excel", &[
        (&["autosum", "sum"], "alt+equal"),
        (&["new sheet", "add a sheet"], "shift+f11"),
        (&["bold", "make it bold"], "ctrl+b"),
        (&["italic"], "ctrl+i"),
        (&["underline"], "ctrl+u"),
        (&["find and replace", "replace"], "ctrl+h"),
        (&["new workbook"], "ctrl+n"),
    ]),
    (" - powerpoint", &[
        (&["new slide", "add a slide"], "ctrl+m"),
        (&["duplicate slide", "duplicate the slide"], "ctrl+d"),
        (&["start the slideshow", "start slideshow", "start the presentation", "present"], "f5"),
        (&["present from here", "present from this slide"], "shift+f5"),
        (&["bold", "make it bold"], "ctrl+b"),
        (&["italic"], "ctrl+i"),
        (&["underline"], "ctrl+u"),
    ]),
    (" - notepad", &[
        (&["new tab"], "ctrl+t"),
        (&["zoom in", "bigger text"], "ctrl+equal"),
        (&["zoom out", "smaller text"], "ctrl+minus"),
        (&["reset zoom"], "ctrl+0"),
        (&["find and replace", "replace"], "ctrl+h"),
    ]),
    (" - paint", &[
        (&["zoom in"], "ctrl+pageup"),
        (&["zoom out"], "ctrl+pagedown"),
        (&["redo", "redo that"], "ctrl+y"),
    ]),
];

/// The same keys in Chrome, Edge and Firefox. Only page-level actions, nothing that closes.
const BROWSER: &[(&[&str], &str)] = &[
    (&["new tab", "open a new tab"], "ctrl+t"),
    (&["reopen closed tab", "reopen the tab", "reopen the last tab", "bring back the tab"], "ctrl+shift+t"),
    (&["next tab", "switch tab"], "ctrl+tab"),
    (&["previous tab", "last tab"], "ctrl+shift+tab"),
    (&["refresh", "reload", "refresh the page", "reload the page"], "f5"),
    (&["go back", "back"], "alt+left"),
    (&["go forward", "forward"], "alt+right"),
    (&["zoom in", "make it bigger"], "ctrl+equal"),
    (&["zoom out", "make it smaller"], "ctrl+minus"),
    (&["reset zoom", "normal size"], "ctrl+0"),
    (&["find on page", "find on this page", "find"], "ctrl+f"),
    (&["bookmark this page", "bookmark this", "save this page"], "ctrl+d"),
    (&["open history", "show history", "show my history"], "ctrl+h"),
    (&["open downloads", "show downloads", "show my downloads"], "ctrl+j"),
    (&["full screen", "fullscreen", "exit full screen"], "f11"),
    (&["new window", "open a new window"], "ctrl+n"),
    (&["incognito", "new incognito window", "open incognito", "private window"], "ctrl+shift+n"),
    (&["scroll to the top", "go to the top", "top of the page"], "home"),
    (&["scroll to the bottom", "go to the bottom", "bottom of the page"], "end"),
    (&["page down"], "pagedown"),
    (&["page up"], "pageup"),
];

/// Office apps share these.
const OFFICE: &[(&[&str], &str)] = &[
    (&["save", "save it", "save the file", "save this"], "ctrl+s"),
    (&["undo", "undo that"], "ctrl+z"),
    (&["redo", "redo that"], "ctrl+y"),
    (&["select all", "select everything"], "ctrl+a"),
    (&["copy", "copy that"], "ctrl+c"),
    (&["paste", "paste it"], "ctrl+v"),
    (&["find"], "ctrl+f"),
];

fn defaults() -> Vec<Macro> {
    let m = |app: &str, say: &[&str], keys: &str| Macro { app: app.into(), say: say.iter().map(|s| s.to_string()).collect(), keys: keys.into() };
    let mut v = vec![
        m("premiere pro", &["cut here", "cut at the playhead", "split the clip", "split clip", "add edit", "razor here"], "ctrl+k"),
        m("premiere pro", &["ripple delete", "ripple delete that", "delete the gap"], "shift+delete"),
        m("premiere pro", &["add a marker", "add marker", "marker", "mark this", "drop a marker"], "m"),
        m("premiere pro", &["export", "export media", "export the video", "export this"], "ctrl+m"),
        m("premiere pro", &["play", "pause", "play pause", "stop playback", "play it"], "space"),
    ];
    for (app, list) in PACKS {
        for (say, keys) in list.iter() {
            v.push(m(app, say, keys));
        }
    }
    for app in [" - word", " - excel", " - powerpoint", " - notepad", " - paint"] {
        for (say, keys) in OFFICE {
            if !v.iter().any(|x| x.app == app && x.say.iter().any(|s| say.contains(&s.as_str()))) {
                v.push(m(app, say, keys));
            }
        }
    }
    v
}

/// Built-in shortcuts added since a person's macros.json was written are added to it, without
/// touching the ones they taught or changed.
fn with_new_defaults(mut v: Vec<Macro>) -> (Vec<Macro>, bool) {
    let mut added = false;
    for d in defaults() {
        let known = v.iter().any(|m| m.app == d.app && m.say.iter().any(|s| d.say.contains(s)));
        if !known {
            v.push(d);
            added = true;
        }
    }
    (v, added)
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
        .map(|v| {
            let (v, added) = with_new_defaults(v);
            if added {
                save(&v);
            }
            v
        })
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
    // "Scroll down" and the like are done with the mouse wheel over the page (quick.rs). They used to be
    // the PageDown key here, which does nothing while the address bar or another box has the focus,
    // and older macros.json files still hold that, so scroll words never press keys from here.
    if said.starts_with("scroll ") || matches!(crate::quick::parse(text), Some(crate::quick::Cmd::Scroll(_))) {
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
