// Reading and working an app on Linux through AT-SPI, the accessibility bus that GTK, Qt,
// Firefox, Chrome (with accessibility on) and LibreOffice publish their controls on, the same
// tree the Orca screen reader uses. Roles get the same names the Windows version uses.
use super::{Node, BUDGET_MS, MAX_DEPTH, MAX_NODES, MAX_VISIT};
use crate::linux_sys::a11y::{self, Acc, STATE_CHECKED, STATE_ENABLED, STATE_FOCUSED, STATE_PRESSED, STATE_SELECTED, STATE_SENSITIVE, STATE_SHOWING};
use std::time::Instant;

pub struct Snapshot {
    pub text: String,
    pub nodes: Vec<Node>,
    elems: Vec<Acc>,
}

pub struct Uia;

struct Reading {
    started: Instant,
    visited: usize,
    win: (i32, i32, i32, i32),
    skip_docs: bool,
    budget_ms: u128,
    last_start: Option<usize>,
}

fn role_name(r: &str) -> String {
    let m = match r {
        "push button" | "button" | "toggle button" | "push button menu" => "Button",
        "check box" | "check menu item" | "switch" => "CheckBox",
        "radio button" | "radio menu item" => "RadioButton",
        "text" | "entry" | "password text" | "editbar" | "terminal" | "spin button" => "Edit",
        "combo box" => "ComboBox",
        "menu item" | "tearoff menu item" => "MenuItem",
        "page tab" => "TabItem",
        "link" => "Hyperlink",
        "slider" | "scroll bar" => "Slider",
        "label" | "static" | "paragraph" | "heading" | "caption" => "Text",
        "image" | "icon" => "Image",
        "document web" | "document frame" | "document text" | "document spreadsheet" | "document presentation" => "Document",
        "list item" | "table cell" | "tree item" | "table row" => "ListItem",
        "list" | "list box" => "List",
        "table" | "tree" | "tree table" => "Table",
        "frame" | "window" | "dialog" | "alert" | "file chooser" => "Window",
        "panel" | "filler" | "section" | "grouping" | "form" | "block quote" => "Group",
        "scroll pane" | "viewport" | "split pane" | "layered pane" => "Pane",
        "tool bar" => "ToolBar",
        "menu" => "Menu",
        "menu bar" => "MenuBar",
        "progress bar" => "ProgressBar",
        _ => "",
    };
    if !m.is_empty() {
        return m.to_string();
    }
    r.split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        })
        .collect()
}

fn one_line(s: &str) -> String {
    s.replace(['\n', '\r'], " ").trim().to_string()
}

fn window_of(hwnd: isize) -> Result<Acc, String> {
    a11y::conn().ok_or("the accessibility bus isn't running (install at-spi2-core)")?;
    let pid = crate::input::pid_of(hwnd);
    let title = crate::input::info(hwnd).map(|w| w.title).unwrap_or_default();
    a11y::frame_of(pid, &title).ok_or_else(|| "this app doesn't publish its controls for accessibility".to_string())
}

fn find_first(root: &Acc, max: usize, want: &dyn Fn(&Acc, &str) -> bool) -> Option<Acc> {
    let mut queue = std::collections::VecDeque::from([root.clone()]);
    let mut seen = 0;
    while let Some(el) = queue.pop_front() {
        seen += 1;
        if seen > max {
            break;
        }
        let r = el.role_name();
        if want(&el, &r) {
            return Some(el);
        }
        queue.extend(el.children());
    }
    None
}

impl Uia {
    pub fn new() -> Result<Self, String> {
        a11y::conn().ok_or("the accessibility bus isn't running (install at-spi2-core)")?;
        Ok(Uia)
    }

    pub fn describe_at(&self, x: i32, y: i32) -> Option<String> {
        let win = crate::input::window_at(x, y);
        let mut cur = window_of(win).ok()?;
        for _ in 0..12 {
            match cur.at_point(x, y) {
                Some(c) if c != cur => cur = c,
                _ => break,
            }
        }
        let mut best: Option<(String, String, Vec<&'static str>)> = None;
        for _ in 0..3 {
            let role = role_name(&cur.role_name());
            let name: String = one_line(&cur.name()).chars().take(60).collect();
            let s = cur.states();
            let mut state: Vec<&'static str> = Vec::new();
            if s & STATE_SELECTED != 0 {
                state.push("selected");
            }
            if s & (STATE_CHECKED | STATE_PRESSED) != 0 {
                state.push("on");
            }
            if best.is_none() {
                best = Some((role.clone(), name.clone(), state.clone()));
            }
            if !state.is_empty() {
                best = Some((role, name, state));
                break;
            }
            match cur.parent() {
                Some(p) => cur = p,
                None => break,
            }
        }
        let (role, name, state) = best?;
        let mut out = if role.is_empty() { "control".to_string() } else { role };
        if !name.trim().is_empty() {
            out.push_str(&format!(" \"{}\"", name.trim()));
        }
        if !state.is_empty() {
            out.push_str(&format!(" ({})", state.join(", ")));
        }
        Some(out)
    }

    pub fn snapshot(&self, hwnd: isize) -> Result<Snapshot, String> {
        self.snapshot_with(hwnd, None)
    }

    pub fn snapshot_with(&self, hwnd: isize, dialog: Option<(isize, &str)>) -> Result<Snapshot, String> {
        let mut snap = Snapshot { text: String::new(), nodes: Vec::new(), elems: Vec::new() };
        if let Some((dh, title)) = dialog {
            if let Ok(droot) = window_of(dh) {
                let dwin = droot.extents().map(|(x, y, w, h)| (x, y, x + w, y + h)).unwrap_or((i32::MIN, i32::MIN, i32::MAX, i32::MAX));
                snap.text.push_str(&format!(
                    "DIALOG IN FRONT of the app: \"{}\". Deal with it first, using these controls:\n",
                    title.chars().take(60).collect::<String>()
                ));
                let mut rd = Reading { started: Instant::now(), visited: 0, win: dwin, skip_docs: false, budget_ms: 450, last_start: None };
                walk(&droot, 1, &mut snap, &mut rd, MAX_NODES - 60);
                snap.text.push_str("Behind the dialog, the app's own window:\n");
            }
        }
        let root = window_of(hwnd)?;
        let win = crate::input::info(hwnd)
            .map(|w| (w.x, w.y, w.x + w.w, w.y + w.h))
            .unwrap_or((i32::MIN, i32::MIN, i32::MAX, i32::MAX));
        let doc = find_first(&root, 300, &|el, r| {
            r.starts_with("document") && el.extents().map(|(_, _, w, h)| w > 100 && h > 100).unwrap_or(false)
        });
        if let Some(d) = doc {
            snap.text.push_str("Web page:\n");
            let mut rd = Reading { started: Instant::now(), visited: 0, win, skip_docs: false, budget_ms: BUDGET_MS, last_start: None };
            walk(&d, 1, &mut snap, &mut rd, MAX_NODES - 50);
            snap.text.push_str("Browser (tabs, address bar):\n");
            let mut rd = Reading { started: Instant::now(), visited: 0, win, skip_docs: true, budget_ms: 200, last_start: None };
            walk(&root, 0, &mut snap, &mut rd, MAX_NODES);
        } else {
            let mut rd = Reading { started: Instant::now(), visited: 0, win, skip_docs: false, budget_ms: BUDGET_MS, last_start: None };
            walk(&root, 0, &mut snap, &mut rd, MAX_NODES);
        }
        let title = crate::input::info(hwnd).map(|w| w.title).unwrap_or_default();
        if crate::privacy::private_title(&title) || snap.nodes.iter().any(|n| crate::privacy::private_label(&title, &n.role, &n.name)) {
            crate::privacy::mark_private(hwnd);
            return Err(crate::privacy::SKIPPED.into());
        }
        Ok(snap)
    }

    /// The text in the focused control of the window in front.
    pub fn focused_text(&self) -> Option<String> {
        let root = window_of(crate::input::foreground()).ok()?;
        let el = find_first(&root, 500, &|el, _| el.states() & STATE_FOCUSED != 0)?;
        if el.role_name() == "password text" {
            return None;
        }
        el.text().filter(|t| !t.is_empty())
    }

    /// The app's menus, read without opening them: "File > Save As... (Ctrl+Shift+S)".
    pub fn explore_app(&self, hwnd: isize, budget_ms: u128) -> Vec<String> {
        let started = Instant::now();
        let mut out = Vec::new();
        let Ok(root) = window_of(hwnd) else { return out };
        let Some(bar) = find_first(&root, 200, &|_, r| r == "menu bar") else { return out };
        for top in bar.children() {
            let top_name = one_line(&top.name());
            if top_name.is_empty() {
                continue;
            }
            for item in top.children().into_iter().flat_map(|c| if c.role_name() == "menu" { c.children() } else { vec![c] }) {
                if started.elapsed().as_millis() > budget_ms {
                    return out;
                }
                let name = one_line(&item.name());
                if name.is_empty() {
                    continue;
                }
                let mut line = format!("{top_name} > {name}");
                let kb = item.key_binding(0);
                // Bindings look like "<Control>s" or "Alt+F;<Control>s": the last part is the shortcut.
                if let Some(short) = kb.split(';').last().map(str::trim).filter(|s| s.contains('<')) {
                    let keys = short
                        .replace("<Control>", "Ctrl+")
                        .replace("<Primary>", "Ctrl+")
                        .replace("<Shift>", "Shift+")
                        .replace("<Alt>", "Alt+")
                        .replace("<Super>", "Win+");
                    let (mods, key) = keys.rsplit_once('+').map(|(m, k)| (format!("{m}+"), k.to_uppercase())).unwrap_or((String::new(), keys.to_uppercase()));
                    line.push_str(&format!(" ({mods}{key})"));
                }
                out.push(line);
            }
        }
        out
    }

    pub fn text_starting(&self, hwnd: isize, prefix: &str) -> Option<String> {
        let root = window_of(hwnd).ok()?;
        let p = prefix.to_lowercase();
        let hit = find_first(&root, 700, &|el, r| matches!(r, "label" | "static" | "paragraph" | "heading") && el.name().to_lowercase().starts_with(&p))?;
        Some(hit.name())
    }

    pub fn document_text(&self, hwnd: isize) -> Option<String> {
        let root = window_of(hwnd).ok()?;
        let el = find_first(&root, 600, &|el, r| {
            matches!(r, "text" | "document text" | "entry") && el.extents().map(|(_, _, w, h)| w > 150 && h > 100).unwrap_or(false)
        })?;
        el.text()
    }
}

fn walk(el: &Acc, depth: usize, snap: &mut Snapshot, rd: &mut Reading, cap: usize) {
    if snap.elems.len() >= cap || depth > MAX_DEPTH || rd.visited >= MAX_VISIT || rd.started.elapsed().as_millis() > rd.budget_ms {
        return;
    }
    rd.visited += 1;
    let raw_role = el.role_name();
    if rd.skip_docs && raw_role.starts_with("document") {
        return;
    }
    let states = el.states();
    // Scrolled out of sight or collapsed: skipped along with everything inside it.
    if depth > 0 && states & STATE_SHOWING == 0 {
        return;
    }
    let (x, y, w, h) = el.extents().unwrap_or((0, 0, 0, 0));
    let outside = w > 0 && h > 0 && (x + w <= rd.win.0 || x >= rd.win.2 || y + h <= rd.win.1 || y >= rd.win.3);
    if outside {
        return;
    }
    let role = role_name(&raw_role);
    let secure = raw_role == "password text";
    let mut name = one_line(&el.name());
    if name.is_empty() && role == "Text" {
        name = el.text().map(|t| one_line(&t)).unwrap_or_default();
    }
    if name.is_empty() {
        name = one_line(&el.description());
    }
    name = name.chars().take(70).collect();
    let interesting = !name.is_empty()
        || matches!(role.as_str(), "Edit" | "Button" | "ComboBox" | "CheckBox" | "MenuItem" | "TabItem" | "ListItem" | "Hyperlink" | "Slider");
    let mut dropped_inner = false;
    if interesting && w > 0 && h > 0 && !name.is_empty() {
        if let (Some(start), Some(prev)) = (rd.last_start, snap.nodes.last()) {
            let near = |a: i32, b: i32| (a - b).abs() <= 3;
            let same_box = near(prev.x, x) && near(prev.y, y) && near(prev.w, w) && near(prev.h, h);
            let inside = prev.x - 3 <= x && prev.y - 3 <= y && x + w <= prev.x + prev.w + 3 && y + h <= prev.y + prev.h + 3;
            if prev.name == name {
                if same_box
                    && matches!(prev.role.as_str(), "ListItem" | "Group" | "Custom" | "Pane")
                    && matches!(role.as_str(), "Hyperlink" | "Button" | "MenuItem" | "TabItem" | "CheckBox" | "ComboBox" | "Edit")
                {
                    snap.text.truncate(start);
                    snap.nodes.pop();
                    snap.elems.pop();
                } else if inside && matches!(role.as_str(), "Text" | "Image") {
                    dropped_inner = true;
                }
            }
        }
    }
    if interesting && w > 0 && h > 0 && !dropped_inner {
        let id = snap.elems.len();
        rd.last_start = Some(snap.text.len());
        let mut line = format!("{}[{id}] {role} \"{name}\"", "  ".repeat(depth.min(8)));
        if (role == "Edit" || role == "ComboBox") && !secure {
            if let Some(v) = el.text() {
                let v: String = one_line(&v).chars().take(60).collect();
                line.push_str(&format!(" value=\"{v}\""));
            }
        }
        if role == "Button" && states & (STATE_ENABLED | STATE_SENSITIVE) == 0 {
            line.push_str(" disabled");
        }
        line.push_str(&format!(" @{x},{y} {w}x{h}\n"));
        snap.text.push_str(&line);
        snap.nodes.push(Node { role, name, x, y, w, h });
        snap.elems.push(el.clone());
    }
    for c in el.children() {
        if snap.elems.len() >= cap || rd.visited >= MAX_VISIT || rd.started.elapsed().as_millis() > rd.budget_ms {
            break;
        }
        walk(&c, depth + 1, snap, rd, cap);
    }
}

impl Snapshot {
    fn el(&self, id: usize) -> Result<&Acc, String> {
        self.elems.get(id).ok_or_else(|| format!("no element {id} on screen any more"))
    }

    pub fn invoke(&self, id: usize) -> Result<bool, String> {
        let el = self.el(id)?;
        let names = el.action_names();
        let pick = names
            .iter()
            .position(|n| matches!(n.to_lowercase().as_str(), "click" | "press" | "activate" | "jump" | "toggle" | "select" | "open"))
            .or(if names.is_empty() { None } else { Some(0) });
        match pick {
            Some(i) => Ok(el.do_action(i as i32)),
            None => Ok(false),
        }
    }

    pub fn set_text(&self, id: usize, text: &str) -> Result<bool, String> {
        let el = self.el(id)?;
        if el.set_text(text) {
            return Ok(true);
        }
        el.grab_focus();
        Ok(false)
    }

    pub fn focus(&self, id: usize) -> Result<(), String> {
        if self.el(id)?.grab_focus() {
            Ok(())
        } else {
            Err("that control can't take the keyboard".into())
        }
    }

    pub fn value_of(&self, id: usize) -> Option<String> {
        let el = self.el(id).ok()?;
        if el.role_name() == "password text" {
            return None;
        }
        el.text().or_else(|| el.current_value().map(|v| v.to_string()))
    }
}
