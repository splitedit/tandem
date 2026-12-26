//! Commands done right in the app, with no AI: "click Sign in", "click the search bar", "pick the
//! sixth one", "press enter", "scroll down", "go back", "new tab", "close this tab", "go to the
//! YouTube tab", "clear it". What was said is matched against the names of the controls in the window
//! in front, the control is clicked at once, and the screen is checked to see that it reacted.
//!
//! A map of the window in front is kept fresh in the background (every couple of seconds, and at
//! once when another window comes to the front), so a command usually needs no reading at all.
//!
//! Anything risky (Send, Pay, Delete, Buy, Publish...), unclear (two equally good matches) or not
//! found goes to the planner as before, which asks the person when it should.
use crate::input;
use crate::state::Shared;
use crate::uia::Node;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The window in front and its controls, as last read.
struct Map {
    hwnd: isize,
    title: String,
    at: Instant,
    nodes: Vec<Node>,
}

static MAP: Mutex<Option<Map>> = Mutex::new(None);

/// How old a map may be and still be used for a command.
const FRESH: Duration = Duration::from_millis(1500);

/// Keeps the map of the window in front up to date while Tandem is idle.
pub fn start_map(shared: Arc<Shared>) {
    std::thread::spawn(move || {
        crate::decide::probe(&shared);
        let Ok(uia) = crate::uia::Uia::new() else { return };
        loop {
            std::thread::sleep(Duration::from_millis(400));
            if shared.busy.load(Ordering::SeqCst) {
                continue;
            }
            let fg = input::foreground();
            if fg == 0 || input::is_own(fg) {
                continue;
            }
            let title = input::info(fg).map(|w| w.title).unwrap_or_default();
            let stale = MAP.lock().ok().map_or(true, |m| match m.as_ref() {
                Some(m) => m.hwnd != fg || m.title != title || m.at.elapsed() > Duration::from_millis(1200),
                None => true,
            });
            if !stale {
                continue;
            }
            if let Ok(s) = uia.snapshot(fg) {
                if let Ok(mut g) = MAP.lock() {
                    *g = Some(Map { hwnd: fg, title, at: Instant::now(), nodes: s.nodes });
                }
            }
        }
    });
}

/// The controls of `hwnd`: from the map when it is fresh, else read now.
fn nodes_of(hwnd: isize) -> Option<Vec<Node>> {
    let title = input::info(hwnd).map(|w| w.title).unwrap_or_default();
    if let Ok(g) = MAP.lock() {
        if let Some(m) = g.as_ref() {
            if m.hwnd == hwnd && m.title == title && m.at.elapsed() < FRESH {
                return Some(m.nodes.clone());
            }
        }
    }
    let s = crate::uia::Uia::new().ok()?.snapshot(hwnd).ok()?;
    if let Ok(mut g) = MAP.lock() {
        *g = Some(Map { hwnd, title, at: Instant::now(), nodes: s.nodes.clone() });
    }
    Some(s.nodes)
}

/// The map's controls only, never read now (for acting while you are still talking).
fn cached_nodes(hwnd: isize) -> Option<Vec<Node>> {
    let g = MAP.lock().ok()?;
    let m = g.as_ref()?;
    (m.hwnd == hwnd && m.at.elapsed() < Duration::from_secs(3)).then(|| m.nodes.clone())
}

pub(crate) fn norm(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '\'' { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// What a command asks for.
#[derive(Debug, PartialEq)]
pub(crate) enum Cmd {
    /// Click the control named this.
    Click(String),
    /// Click the n-th item of a list (1 = first, 0 = last).
    Nth(usize),
    /// Press these keys.
    Keys(String),
    /// Scroll: notches down (negative is up).
    Scroll(i32),
    /// Click a browser tab whose name has this in it.
    Tab(String),
    /// Empty the text box named this (or the one with the focus when empty).
    Clear(String),
}

/// Words that never get a click without the person's OK.
const RISKY: &[&str] = &[
    "send", "pay", "buy", "delete", "remove", "publish", "post", "submit", "order", "purchase", "checkout",
    "sign out", "log out", "transfer", "confirm", "uninstall", "install", "format", "erase", "discard", "reply all",
];

fn risky(name: &str) -> bool {
    let n = format!(" {} ", norm(name));
    RISKY.iter().any(|r| n.contains(&format!(" {r} ")) || n.contains(&format!(" {r}")))
}

const ORDINALS: &[(&str, usize)] = &[
    ("first", 1), ("second", 2), ("third", 3), ("fourth", 4), ("fifth", 5), ("sixth", 6), ("seventh", 7),
    ("eighth", 8), ("ninth", 9), ("tenth", 10), ("1st", 1), ("2nd", 2), ("3rd", 3), ("4th", 4), ("5th", 5),
    ("6th", 6), ("7th", 7), ("8th", 8), ("9th", 9), ("10th", 10), ("last", 0),
];

/// "the sixth option", "number 6", "the last one" -> 6 / 6 / 0.
fn ordinal(s: &str) -> Option<usize> {
    let w: Vec<&str> = s.split_whitespace().filter(|w| !matches!(*w, "the" | "on" | "one" | "option" | "result" | "item" | "link" | "video" | "entry" | "choice" | "suggestion" | "row")).collect();
    match w.as_slice() {
        [o] => ORDINALS.iter().find(|(k, _)| k == o).map(|(_, n)| *n),
        ["number" | "option" | "item" | "result", n] => n.parse::<usize>().ok().filter(|n| (1..=30).contains(n)),
        _ => None,
    }
}

/// Spoken keys to a key combo, or None.
fn keys_of(s: &str) -> Option<String> {
    let k = match s {
        "enter" | "return" | "the enter key" | "enter key" => "enter",
        "escape" | "esc" | "the escape key" => "esc",
        "tab" | "the tab key" => "tab",
        "space" | "spacebar" | "the space bar" | "space bar" => "space",
        "backspace" | "back space" => "backspace",
        "delete" | "the delete key" => "delete",
        "up" | "up arrow" | "arrow up" => "up",
        "down" | "down arrow" | "arrow down" => "down",
        "left" | "left arrow" => "left",
        "right" | "right arrow" => "right",
        "page down" => "pagedown",
        "page up" => "pageup",
        "home" => "home",
        "end" => "end",
        "f5" => "f5",
        _ => {
            // "control c", "ctrl shift t"
            let mut out = Vec::new();
            for w in s.split_whitespace() {
                out.push(match w {
                    "control" | "ctrl" => "ctrl".to_string(),
                    "shift" => "shift".to_string(),
                    "alt" => "alt".to_string(),
                    "plus" | "and" => continue,
                    w if w.len() == 1 && w.chars().all(|c| c.is_ascii_alphanumeric()) => w.to_string(),
                    w if w.starts_with('f') && w[1..].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)) => w.to_string(),
                    _ => return None,
                });
            }
            if out.len() < 2 || !matches!(out[0].as_str(), "ctrl" | "alt" | "shift") {
                return None;
            }
            return Some(out.join("+"));
        }
    };
    Some(k.to_string())
}

/// Notches to scroll for "scroll down a bit" and the like (negative is up), or None.
fn scroll_words(n: &str) -> Option<i32> {
    let n = n.replace("scroll the page ", "scroll ").replace("scroll this page ", "scroll ");
    let (rest, sign) = if let Some(r) = n.strip_prefix("scroll down") {
        (r, 1)
    } else if let Some(r) = n.strip_prefix("scroll up") {
        (r, -1)
    } else {
        return None;
    };
    let rest = rest.trim();
    let rest = ["on this page", "on the page", "the page", "this page", "here"]
        .iter()
        .find_map(|w| rest.strip_suffix(w).or_else(|| rest.strip_prefix(w)))
        .unwrap_or(rest)
        .trim();
    let notches = match rest {
        "" | "some" => 5,
        "a little" | "a bit" | "a little bit" | "slightly" | "a tiny bit" => 3,
        "more" | "some more" | "a bit more" | "a little more" | "again" | "a lot" | "further" => 10,
        _ => return None,
    };
    Some(sign * notches)
}

/// What was said, as a command this file can do, or None for the planner.
pub(crate) fn parse(text: &str) -> Option<Cmd> {
    let mut n = norm(text);
    for lead in ["please ", "can you ", "could you ", "now ", "just ", "okay ", "ok ", "and ", "then ", "also "] {
        while let Some(r) = n.strip_prefix(lead) {
            n = r.to_string();
        }
    }
    let n = n.trim_end_matches(" please").trim().to_string();
    if n.is_empty() || n.split_whitespace().count() > 9 || n.contains(" and ") || n.contains(" then ") {
        return None;
    }
    match n.as_str() {
        "go back" | "back" | "go back a page" => return Some(Cmd::Keys("alt+left".into())),
        "go forward" | "forward" => return Some(Cmd::Keys("alt+right".into())),
        "refresh" | "reload" | "refresh the page" | "reload the page" | "refresh this page" => return Some(Cmd::Keys("f5".into())),
        "new tab" | "open a new tab" | "open new tab" => return Some(Cmd::Keys("ctrl+t".into())),
        "close this tab" | "close the tab" | "close tab" => return Some(Cmd::Keys("ctrl+w".into())),
        "next tab" => return Some(Cmd::Keys("ctrl+tab".into())),
        "select all" | "select everything" | "highlight everything" | "highlight all" => return Some(Cmd::Keys("ctrl+a".into())),
        "copy" | "copy it" | "copy that" | "copy this" => return Some(Cmd::Keys("ctrl+c".into())),
        "paste" | "paste it" | "paste that" | "paste here" => return Some(Cmd::Keys("ctrl+v".into())),
        "undo" | "undo that" | "undo it" => return Some(Cmd::Keys("ctrl+z".into())),
        "redo" | "redo that" => return Some(Cmd::Keys("ctrl+y".into())),
        "previous tab" | "last tab" => return Some(Cmd::Keys("ctrl+shift+tab".into())),
        "scroll down" | "scroll down a bit" | "go down" => return Some(Cmd::Scroll(5)),
        "scroll up" | "scroll up a bit" | "go up" => return Some(Cmd::Scroll(-5)),
        "scroll down more" | "scroll more" | "keep scrolling" => return Some(Cmd::Scroll(10)),
        "scroll to the top" | "go to the top" => return Some(Cmd::Keys("ctrl+home".into())),
        "scroll to the bottom" | "go to the bottom" => return Some(Cmd::Keys("ctrl+end".into())),
        "clear it" | "clear this" | "clear everything" | "clear all" | "clear the text" | "erase it" | "erase everything" => {
            return Some(Cmd::Clear(String::new()))
        }
        _ => {}
    }
    // "Scroll down a little", "scroll the page down", "scroll down on this page": the mouse wheel over the
    // page, never a key (a key does nothing while the address bar or a box has the focus).
    if let Some(d) = scroll_words(&n) {
        return Some(Cmd::Scroll(d));
    }
    if let Some(k) = n.strip_prefix("press ").or_else(|| n.strip_prefix("hit ")).and_then(|r| keys_of(r.trim_start_matches("the ").trim_end_matches(" key").trim())) {
        return Some(Cmd::Keys(k));
    }
    for v in ["go to the ", "go to ", "switch to the ", "switch to ", "go back to the ", "go back to ", "go back on the ", "go back on ", "go up to the ", "open the "] {
        if let Some(r) = n.strip_prefix(v) {
            if let Some(t) = r.strip_suffix(" tab") {
                if !t.trim().is_empty() {
                    return Some(Cmd::Tab(t.trim().to_string()));
                }
            }
        }
    }
    for v in ["clear what's on the ", "clear what is on the ", "clear what's in the ", "clear the ", "erase the ", "empty the "] {
        if let Some(r) = n.strip_prefix(v) {
            return Some(Cmd::Clear(r.trim().to_string()));
        }
    }
    let verbs = ["click on ", "click ", "tap on ", "tap ", "press on ", "press the ", "select ", "pick ", "choose ", "hit the "];
    let rest = verbs.iter().find_map(|v| n.strip_prefix(v))?.trim();
    let rest = rest.trim_start_matches("on ").trim();
    if let Some(k) = ordinal(rest) {
        return Some(Cmd::Nth(k));
    }
    let target = rest
        .trim_start_matches("the ")
        .trim_end_matches(" button")
        .trim_end_matches(" link")
        .trim_end_matches(" option")
        .trim_end_matches(" tab")
        .trim_end_matches(" icon")
        .trim();
    if target.is_empty() || matches!(target, "it" | "that" | "this" | "there" | "here") {
        return None;
    }
    Some(Cmd::Click(target.to_string()))
}

const CLICKABLE: &[&str] = &[
    "Button", "Hyperlink", "ListItem", "MenuItem", "TabItem", "CheckBox", "RadioButton", "Edit", "ComboBox",
    "SplitButton", "TreeItem", "DataItem", "Image", "Text", "Custom", "Group",
];

fn visible(n: &Node) -> bool {
    n.w > 2 && n.h > 2
}

/// The control best named `want`, with how sure the match is (100 = the same name). None when there
/// is no good match, or two different controls match equally well.
pub(crate) fn find(nodes: &[Node], want: &str) -> Option<(Node, u32)> {
    let w = norm(want);
    if w.is_empty() {
        return None;
    }
    // "the search bar", "the address bar": a text box, not a button called "search".
    let boxy = ["search bar", "search box", "search field", "address bar", "url bar", "the box", "text box"].iter().any(|b| w.contains(b));
    let want_words: Vec<&str> = w.split_whitespace().filter(|x| !matches!(*x, "bar" | "box" | "field")).collect();
    let mut scored: Vec<(u32, &Node)> = Vec::new();
    for n in nodes.iter().filter(|n| visible(n) && CLICKABLE.contains(&n.role.as_str())) {
        let name = norm(&n.name);
        if name.is_empty() {
            continue;
        }
        let is_box = matches!(n.role.as_str(), "Edit" | "ComboBox");
        let mut s = if name == w {
            100
        } else if boxy {
            if is_box && want_words.iter().all(|x| name.contains(x)) {
                90
            } else if is_box && name.contains(want_words.first().copied().unwrap_or("search")) {
                80
            } else {
                0
            }
        } else if name.starts_with(&format!("{w} ")) || name.ends_with(&format!(" {w}")) {
            80
        } else if format!(" {name} ").contains(&format!(" {w} ")) {
            70
        } else if !want_words.is_empty() && want_words.iter().all(|x| name.split_whitespace().any(|y| y == *x)) {
            60
        } else {
            0
        };
        // A plain label or group only counts when the name is exact.
        if matches!(n.role.as_str(), "Text" | "Custom" | "Group" | "Image") && s < 100 {
            s = 0;
        }
        if s > 0 {
            scored.push((s, n));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    let (best, node) = *scored.first()?;
    // Two different controls equally good: unclear, so the planner decides.
    if let Some((second, other)) = scored.get(1) {
        let same_spot = (node.center().0 - other.center().0).abs() < 8 && (node.center().1 - other.center().1).abs() < 8;
        let nested = other.x >= node.x && other.y >= node.y && other.x + other.w <= node.x + node.w && other.y + other.h <= node.y + node.h;
        if *second == best && !same_spot && !nested {
            return None;
        }
    }
    Some((node.clone(), best))
}

/// The n-th item of the list on screen (1 = first, 0 = last): options of an open dropdown or list
/// first, then links with longer names (search results, videos).
pub(crate) fn nth(nodes: &[Node], k: usize) -> Option<Node> {
    let pick = |role: &str, min_len: usize| -> Vec<Node> {
        let mut v: Vec<Node> = nodes
            .iter()
            .filter(|n| visible(n) && n.role == role && n.name.trim().chars().count() >= min_len)
            .cloned()
            .collect();
        v.sort_by_key(|n| (n.y / 8, n.x));
        // Leave out an item that sits inside the one before it.
        let mut out: Vec<Node> = Vec::new();
        for n in v {
            let inside = out.iter().any(|o| n.x >= o.x && n.y >= o.y && n.x + n.w <= o.x + o.w && n.y + n.h <= o.y + o.h);
            if !inside {
                out.push(n);
            }
        }
        out
    };
    for (role, min) in [("ListItem", 1), ("DataItem", 1), ("TreeItem", 1), ("Hyperlink", 12)] {
        let list = pick(role, min);
        if list.len() >= 2 && (k == 0 || list.len() >= k) {
            return if k == 0 { list.last().cloned() } else { list.get(k - 1).cloned() };
        }
    }
    None
}

/// The window commands go to: the one you were working in.
fn target_window(shared: &Shared) -> Option<isize> {
    let now = input::foreground();
    if now != 0 && !input::is_own(now) {
        return Some(now);
    }
    let fg = shared.foreground.load(Ordering::SeqCst);
    (fg != 0 && !input::is_own(fg) && input::is_shown(fg)).then_some(fg)
}

fn click_node(hwnd: isize, n: &Node) -> Result<(), String> {
    let (x, y) = n.center();
    let _g = input::INPUT_LOCK.lock();
    input::bring_to_front(hwnd);
    std::thread::sleep(Duration::from_millis(60));
    if let Some(other) = input::click_blocked(hwnd, x, y) {
        return Err(format!("{other} is in the way"));
    }
    input::click(x, y, false, false);
    Ok(())
}

fn press(hwnd: isize, keys: &str) -> Result<(), String> {
    let _g = input::INPUT_LOCK.lock();
    input::bring_to_front(hwnd);
    std::thread::sleep(Duration::from_millis(60));
    if input::foreground() != hwnd {
        return Err("the window didn't come to the front".into());
    }
    input::press_keys(keys)
}

/// Does the command right here. None: not one of these commands, or nothing clear to act on, so the
/// planner takes it.
pub fn run(shared: &Shared, text: &str) -> Option<Result<String, String>> {
    let cmd = parse(text)?;
    let hwnd = target_window(shared)?;
    let t0 = Instant::now();
    let out = match act(hwnd, &cmd) {
        Some(o) => o,
        None => match &cmd {
            Cmd::Click(name) => d2_click(shared, hwnd, name)?,
            _ => return None,
        },
    };
    let (_, changed) = crate::screen::wait_change(1500, &|| false);
    crate::metrics::write(
        "fast",
        serde_json::json!({ "route": "quick", "cmd": format!("{cmd:?}"), "ms": t0.elapsed().as_millis() as u64, "changed": changed }),
    );
    Some(out.map(|m| if changed || !matches!(cmd, Cmd::Click(_) | Cmd::Nth(_) | Cmd::Tab(_)) { m } else { format!("{m} Nothing changed on screen, though.") }))
}

/// "click X" with no control named X: Google Decision 2 picks the one meant (see decide.rs). Only a
/// sure pick of something harmless is clicked; anything else goes to the planner as before.
fn d2_click(shared: &Shared, hwnd: isize, name: &str) -> Option<Result<String, String>> {
    let nodes: Vec<Node> = nodes_of(hwnd)?.into_iter().filter(|n| visible(n)).collect();
    // An exact match that was held back because it is risky stays with the planner, which asks.
    if let Some((n, _)) = find(&nodes, name) {
        if risky(&n.name) {
            return None;
        }
    }
    let title = input::info(hwnd).map(|w| w.title).unwrap_or_default();
    if crate::privacy::private_window(hwnd) || crate::privacy::private_title(&title) {
        return None;
    }
    let p = crate::decide::pick(shared, name, &title, &nodes)?;
    if p.sensitive || risky(&p.node.name) {
        return None;
    }
    Some(click_node(hwnd, &p.node).map(|_| format!("Clicked \"{}\".", p.node.name.trim())))
}

fn act(hwnd: isize, cmd: &Cmd) -> Option<Result<String, String>> {
    match cmd {
        Cmd::Keys(k) => Some(press(hwnd, k).map(|_| format!("Pressed {k}."))),
        Cmd::Scroll(d) => {
            let w = input::info(hwnd)?;
            let _g = input::INPUT_LOCK.lock();
            input::bring_to_front(hwnd);
            input::scroll_at(w.x + w.w / 2, w.y + w.h / 2, *d, 0);
            Some(Ok(if *d > 0 { "Scrolled down.".into() } else { "Scrolled up.".into() }))
        }
        Cmd::Click(name) => {
            let nodes = nodes_of(hwnd)?;
            let (n, _) = find(&nodes, name)?;
            if risky(&n.name) {
                return None;
            }
            Some(click_node(hwnd, &n).map(|_| format!("Clicked \"{}\".", n.name.trim())))
        }
        Cmd::Nth(k) => {
            let nodes = nodes_of(hwnd)?;
            let n = nth(&nodes, *k)?;
            if risky(&n.name) {
                return None;
            }
            Some(click_node(hwnd, &n).map(|_| format!("Clicked \"{}\".", n.name.trim())))
        }
        Cmd::Tab(t) => {
            let nodes = nodes_of(hwnd)?;
            let want = norm(t);
            let tab = nodes.iter().find(|n| n.role == "TabItem" && visible(n) && norm(&n.name).contains(&want))?.clone();
            Some(click_node(hwnd, &tab).map(|_| format!("Went to the {} tab.", tab.name.trim())))
        }
        Cmd::Clear(what) => {
            let nodes = nodes_of(hwnd)?;
            if !what.is_empty() {
                let (n, _) = find(&nodes, what).filter(|(n, _)| matches!(n.role.as_str(), "Edit" | "ComboBox"))?;
                if n.h > 120 {
                    return None; // a whole document: left to the planner
                }
                click_node(hwnd, &n).ok()?;
                std::thread::sleep(Duration::from_millis(80));
            } else {
                // Only a small text box that already has the focus, never a whole document.
                let doc = nodes.iter().any(|n| matches!(n.role.as_str(), "Document") && n.h > 200);
                let fg_title = input::info(hwnd).map(|w| w.title.to_lowercase()).unwrap_or_default();
                if doc && !input::is_browser_title(&fg_title) {
                    return None;
                }
            }
            Some(press(hwnd, "ctrl+a").and_then(|_| {
                std::thread::sleep(Duration::from_millis(40));
                input::press_keys("backspace")
            })
            .map(|_| "Cleared it.".to_string()))
        }
    }
}

/// While you are still talking: a click that is already certain (the exact name of one control in the
/// map, nothing risky) can be done before the sentence ends. Returns true when it was done.
pub fn act_early(shared: &Shared, text: &str) -> bool {
    let Some(Cmd::Click(name)) = parse(text) else { return false };
    let Some(hwnd) = target_window(shared) else { return false };
    let Some(nodes) = cached_nodes(hwnd) else { return false };
    let Some((n, score)) = find(&nodes, &name) else { return false };
    if score < 100 || risky(&n.name) || matches!(n.role.as_str(), "Edit" | "ComboBox") {
        return false;
    }
    let ok = click_node(hwnd, &n).is_ok();
    if ok {
        crate::live::note(&format!("clicked \"{}\" while you were still talking", n.name.trim()));
        crate::metrics::write("fast", serde_json::json!({ "route": "quick_early", "name": n.name }));
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_words_use_the_wheel() {
        assert_eq!(parse("scroll down"), Some(Cmd::Scroll(5)));
        assert_eq!(parse("Scroll down a little bit please"), Some(Cmd::Scroll(3)));
        assert_eq!(parse("scroll the page down"), Some(Cmd::Scroll(5)));
        assert_eq!(parse("scroll up on this page"), Some(Cmd::Scroll(-5)));
        assert_eq!(parse("scroll down more"), Some(Cmd::Scroll(10)));
        assert_eq!(parse("scroll down to the comments"), None);
    }

    fn node(role: &str, name: &str, x: i32, y: i32) -> Node {
        Node { role: role.into(), name: name.into(), x, y, w: 80, h: 20 }
    }

    #[test]
    fn commands() {
        assert_eq!(parse("Press enter."), Some(Cmd::Keys("enter".into())));
        assert_eq!(parse("Click on the search bar"), Some(Cmd::Click("search bar".into())));
        assert_eq!(parse("click on the sixth option"), Some(Cmd::Nth(6)));
        assert_eq!(parse("Go back to the YouTube tab."), Some(Cmd::Tab("youtube".into())));
        assert_eq!(parse("clear what is on the search bar"), Some(Cmd::Clear("search bar".into())));
        assert_eq!(parse("Clear everything."), Some(Cmd::Clear(String::new())));
        assert_eq!(parse("press control shift t"), Some(Cmd::Keys("ctrl+shift+t".into())));
        assert_eq!(parse("click Sign in"), Some(Cmd::Click("sign in".into())));
        assert_eq!(parse("open Chrome and search jollof"), None);
        assert_eq!(parse("click it"), None);
        assert_eq!(parse("Then go up to the YouTube tab."), Some(Cmd::Tab("youtube".into())));
        assert_eq!(parse("select all"), Some(Cmd::Keys("ctrl+a".into())));
    }

    #[test]
    fn matching() {
        let nodes = vec![
            node("Edit", "Address and search bar", 10, 10),
            node("Button", "Search", 300, 10),
            node("Button", "Sign in", 400, 10),
            node("Hyperlink", "Sign in to your account", 400, 200),
            node("ListItem", "join glitch", 10, 60),
            node("ListItem", "join glitch live", 10, 90),
        ];
        assert_eq!(find(&nodes, "search bar").map(|x| x.0.name), Some("Address and search bar".into()));
        assert_eq!(find(&nodes, "sign in").map(|x| (x.0.name, x.1)), Some(("Sign in".into(), 100)));
        assert_eq!(nth(&nodes, 2).map(|n| n.name), Some("join glitch live".into()));
        assert!(risky("Send message"));
        assert!(!risky("Sign in"));
        let two = vec![node("Button", "Open file", 10, 10), node("Button", "Open file", 200, 10)];
        assert!(find(&two, "open file").is_none());
    }
}
