// Reading and working an app on macOS through the Accessibility API (AXUIElement): the same tree
// of buttons, fields and labels VoiceOver reads. Roles are given the same names the Windows
// version uses ("Button", "Edit", "Hyperlink"...), so the agents read one kind of list everywhere.
use super::{Node, BUDGET_MS, MAX_DEPTH, MAX_NODES, MAX_VISIT};
use crate::mac_sys::{self as sys, Ax};
use std::sync::Once;
use std::time::Instant;

pub struct Snapshot {
    pub text: String,
    pub nodes: Vec<Node>,
    elems: Vec<Ax>,
}

pub struct Uia {
    sys: Ax,
}

struct Reading {
    started: Instant,
    visited: usize,
    win: (i32, i32, i32, i32),
    skip_docs: bool,
    budget_ms: u128,
    last_start: Option<usize>,
}

/// AX role (and subrole) to the names the rest of Tandem knows from Windows.
fn role_name(role: &str, subrole: &str) -> String {
    let r = match (role, subrole) {
        (_, "AXTabButton") => "TabItem",
        (_, "AXSearchField") => "Edit",
        ("AXButton" | "AXMenuButton" | "AXDisclosureTriangle" | "AXColorWell", _) => "Button",
        ("AXCheckBox" | "AXSwitch" | "AXToggle", _) => "CheckBox",
        ("AXRadioButton", _) => "RadioButton",
        ("AXTextField" | "AXSecureTextField" | "AXTextArea", _) => "Edit",
        ("AXComboBox" | "AXPopUpButton", _) => "ComboBox",
        ("AXMenuItem" | "AXMenuBarItem", _) => "MenuItem",
        ("AXLink", _) => "Hyperlink",
        ("AXSlider" | "AXScrollBar", _) => "Slider",
        ("AXStaticText" | "AXHeading", _) => "Text",
        ("AXImage", _) => "Image",
        ("AXWebArea", _) => "Document",
        ("AXRow" | "AXCell", _) => "ListItem",
        ("AXList", _) => "List",
        ("AXTable" | "AXOutline" | "AXBrowser", _) => "Table",
        ("AXGroup" | "AXRadioGroup" | "AXTabGroup", _) => "Group",
        ("AXScrollArea" | "AXSplitGroup" | "AXLayoutArea", _) => "Pane",
        ("AXToolbar", _) => "ToolBar",
        ("AXWindow" | "AXSheet" | "AXDrawer", _) => "Window",
        ("AXMenu", _) => "Menu",
        ("AXMenuBar", _) => "MenuBar",
        ("AXIncrementor", _) => "Spinner",
        ("AXProgressIndicator" | "AXBusyIndicator", _) => "ProgressBar",
        _ => "",
    };
    if r.is_empty() {
        role.trim_start_matches("AX").to_string()
    } else {
        r.to_string()
    }
}

/// The first non-empty of several values, on one line.
fn first(vals: &[Option<String>]) -> String {
    vals.iter()
        .flatten()
        .map(|s| s.replace(['\n', '\r'], " ").trim().to_string())
        .find(|s| !s.is_empty())
        .unwrap_or_default()
}

const ATTRS: [&str; 10] = [
    "AXRole", "AXSubrole", "AXTitle", "AXDescription", "AXValue", "AXPosition", "AXSize", "AXChildren", "AXEnabled", "AXPlaceholderValue",
];

struct Facts {
    role: String,
    subrole: String,
    title: Option<String>,
    desc: Option<String>,
    value: Option<String>,
    frame: Option<(i32, i32, i32, i32)>,
    children: Vec<Ax>,
    enabled: bool,
    placeholder: Option<String>,
}

fn facts(el: &Ax) -> Facts {
    let v = el.many(&ATTRS);
    let s = |i: usize| v.get(i).and_then(|x| x.as_ref()).and_then(sys::cf_string);
    let pos = v.get(5).and_then(|x| x.as_ref()).and_then(sys::cf_pair);
    let size = v.get(6).and_then(|x| x.as_ref()).and_then(sys::cf_pair);
    let frame = match (pos, size) {
        (Some((x, y)), Some((w, h))) => Some((x.round() as i32, y.round() as i32, w.round() as i32, h.round() as i32)),
        _ => None,
    };
    Facts {
        role: s(0).unwrap_or_default(),
        subrole: s(1).unwrap_or_default(),
        title: s(2),
        desc: s(3),
        value: s(4),
        frame,
        children: v.get(7).and_then(|x| x.as_ref()).map(sys::cf_elements).unwrap_or_default(),
        enabled: v.get(8).and_then(|x| x.as_ref()).and_then(sys::cf_bool).unwrap_or(true),
        placeholder: s(9),
    }
}

/// Asks once per run for the Accessibility permission (macOS shows its own prompt).
fn ask_once() {
    static ASKED: Once = Once::new();
    ASKED.call_once(|| {
        let _ = sys::ax_trusted(true);
    });
}

fn window_of(hwnd: isize) -> Result<Ax, String> {
    let w = sys::window_list()
        .into_iter()
        .find(|w| w.id as isize == hwnd)
        .ok_or("that window is closed")?;
    sys::ax_window(w.pid, w.id).ok_or_else(|| "couldn't read that window (is Tandem allowed under Accessibility?)".to_string())
}

/// Breadth-first search for the first element that `want` accepts, looking at no more than `max`.
fn find_first(root: &Ax, max: usize, want: &dyn Fn(&Facts) -> bool) -> Option<Ax> {
    let mut queue = std::collections::VecDeque::from([root.clone()]);
    let mut seen = 0;
    while let Some(el) = queue.pop_front() {
        seen += 1;
        if seen > max {
            break;
        }
        let f = facts(&el);
        if want(&f) {
            return Some(el);
        }
        queue.extend(f.children);
    }
    None
}

impl Uia {
    pub fn new() -> Result<Self, String> {
        if !sys::ax_trusted(false) {
            ask_once();
            return Err("Tandem needs the Accessibility permission to read and press controls: System Settings > Privacy & Security > Accessibility".into());
        }
        let sys = Ax::system().ok_or("Accessibility is not available")?;
        sys.set_timeout(0.6);
        Ok(Self { sys })
    }

    /// What is under a screen point, like `Button "Oval" (selected)`.
    pub fn describe_at(&self, x: i32, y: i32) -> Option<String> {
        let mut cur = self.sys.at(x, y)?;
        let mut best: Option<(String, String, Vec<&'static str>)> = None;
        for _ in 0..3 {
            let f = facts(&cur);
            let role = role_name(&f.role, &f.subrole);
            let name: String = first(&[f.title.clone(), f.desc.clone()]).chars().take(60).collect();
            let mut state: Vec<&'static str> = Vec::new();
            if cur.boolean("AXSelected").unwrap_or(false) {
                state.push("selected");
            }
            if matches!(role.as_str(), "CheckBox" | "RadioButton") && f.value.as_deref() == Some("1") {
                state.push("on");
            }
            if best.is_none() {
                best = Some((role.clone(), name.clone(), state.clone()));
            }
            if !state.is_empty() {
                best = Some((role, name, state));
                break;
            }
            match cur.element("AXParent") {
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

    /// Reads the app's window, and first, when it has one open, its dialog.
    pub fn snapshot_with(&self, hwnd: isize, dialog: Option<(isize, &str)>) -> Result<Snapshot, String> {
        let mut snap = Snapshot { text: String::new(), nodes: Vec::new(), elems: Vec::new() };
        if let Some((dh, title)) = dialog {
            if let Ok(droot) = window_of(dh) {
                let dwin = droot.frame().map(|(x, y, w, h)| (x, y, x + w, y + h)).unwrap_or((i32::MIN, i32::MIN, i32::MAX, i32::MAX));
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
        let win = root.frame().map(|(x, y, w, h)| (x, y, x + w, y + h)).unwrap_or((i32::MIN, i32::MIN, i32::MAX, i32::MAX));
        // A sheet (Save, a "replace?" question) hangs off the window itself: read it first.
        if let Some(sheet) = facts(&root).children.into_iter().find(|c| facts(c).role == "AXSheet") {
            snap.text.push_str("DIALOG IN FRONT of the app (a sheet). Deal with it first, using these controls:\n");
            let mut rd = Reading { started: Instant::now(), visited: 0, win, skip_docs: false, budget_ms: 400, last_start: None };
            walk(&sheet, 1, &mut snap, &mut rd, MAX_NODES - 60);
            snap.text.push_str("Behind the sheet, the app's own window:\n");
        }
        let doc = find_first(&root, 400, &|f| f.role == "AXWebArea" && f.frame.map(|(_, _, w, h)| w > 100 && h > 100).unwrap_or(false));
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

    /// The text in the control that has the keyboard focus.
    pub fn focused_text(&self) -> Option<String> {
        let el = self.sys.element("AXFocusedUIElement")?;
        if el.string("AXRole").as_deref() == Some("AXSecureTextField") {
            return None;
        }
        el.string("AXValue").filter(|v| !v.is_empty())
    }

    /// The app's menu bar, read without opening anything: "File > Save As... (Cmd+Shift+S)".
    pub fn explore_app(&self, hwnd: isize, budget_ms: u128) -> Vec<String> {
        let started = Instant::now();
        let mut out = Vec::new();
        let pid = crate::input::pid_of(hwnd) as i32;
        let Some(app) = Ax::app(pid) else { return out };
        let Some(bar) = app.element("AXMenuBar") else { return out };
        let clean = |s: String| -> String { s.replace(['\n', '\r'], " ").split_whitespace().collect::<Vec<_>>().join(" ").chars().take(70).collect() };
        for top in bar.elements("AXChildren") {
            if started.elapsed().as_millis() > budget_ms {
                break;
            }
            let top_name = clean(top.string("AXTitle").unwrap_or_default());
            if top_name.is_empty() || top_name == "Apple" {
                continue;
            }
            for menu in top.elements("AXChildren") {
                for item in menu.elements("AXChildren") {
                    if started.elapsed().as_millis() > budget_ms {
                        break;
                    }
                    let v = item.many(&["AXTitle", "AXMenuItemCmdChar", "AXMenuItemCmdModifiers", "AXEnabled"]);
                    let name = clean(v[0].as_ref().and_then(sys::cf_string).unwrap_or_default());
                    if name.is_empty() {
                        continue;
                    }
                    let key = v[1].as_ref().and_then(sys::cf_string).unwrap_or_default();
                    let mods = v[2].as_ref().and_then(sys::cf_string).and_then(|m| m.parse::<i64>().ok()).unwrap_or(0);
                    let mut line = format!("{top_name} > {name}");
                    if !key.trim().is_empty() {
                        let mut combo = Vec::new();
                        if mods & 4 != 0 {
                            combo.push("Ctrl");
                        }
                        if mods & 2 != 0 {
                            combo.push("Alt");
                        }
                        if mods & 1 != 0 {
                            combo.push("Shift");
                        }
                        if mods & 8 == 0 {
                            combo.insert(0, "Cmd");
                        }
                        let k = key.trim().to_uppercase();
                        line.push_str(&format!(" ({}+{k})", combo.join("+")));
                    }
                    out.push(line);
                }
            }
        }
        out
    }

    pub fn text_starting(&self, hwnd: isize, prefix: &str) -> Option<String> {
        let root = window_of(hwnd).ok()?;
        let p = prefix.to_lowercase();
        let hit = find_first(&root, 700, &|f| {
            f.role == "AXStaticText" && first(&[f.value.clone(), f.title.clone()]).to_lowercase().starts_with(&p)
        })?;
        let f = facts(&hit);
        Some(first(&[f.value, f.title]))
    }

    /// The text of the window's main text area (TextEdit, Notes, an editor).
    pub fn document_text(&self, hwnd: isize) -> Option<String> {
        let root = window_of(hwnd).ok()?;
        let el = find_first(&root, 600, &|f| {
            matches!(f.role.as_str(), "AXTextArea" | "AXTextField") && f.frame.map(|(_, _, w, h)| w > 150 && h > 100).unwrap_or(false)
        })?;
        el.string("AXValue")
    }
}

fn walk(el: &Ax, depth: usize, snap: &mut Snapshot, rd: &mut Reading, cap: usize) {
    if snap.elems.len() >= cap || depth > MAX_DEPTH || rd.visited >= MAX_VISIT || rd.started.elapsed().as_millis() > rd.budget_ms {
        return;
    }
    rd.visited += 1;
    let f = facts(el);
    if rd.skip_docs && f.role == "AXWebArea" {
        return;
    }
    let (x, y, w, h) = f.frame.unwrap_or((0, 0, 0, 0));
    let outside = w > 0 && h > 0 && (x + w <= rd.win.0 || x >= rd.win.2 || y + h <= rd.win.1 || y >= rd.win.3);
    if outside {
        return;
    }
    let role = role_name(&f.role, &f.subrole);
    let secure = f.role == "AXSecureTextField";
    let is_text = role == "Text";
    let mut name: String = if is_text {
        first(&[f.value.clone(), f.title.clone(), f.desc.clone()])
    } else if role == "Edit" || role == "ComboBox" {
        first(&[f.title.clone(), f.desc.clone(), f.placeholder.clone()])
    } else {
        first(&[f.title.clone(), f.desc.clone()])
    };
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
            if let Some(v) = &f.value {
                let v: String = v.replace(['\n', '\r'], " ").chars().take(60).collect();
                line.push_str(&format!(" value=\"{v}\""));
            }
        }
        if role == "Button" && !f.enabled {
            line.push_str(" disabled");
        }
        line.push_str(&format!(" @{x},{y} {w}x{h}\n"));
        snap.text.push_str(&line);
        snap.nodes.push(Node { role, name, x, y, w, h });
        snap.elems.push(el.clone());
    }
    for c in &f.children {
        if snap.elems.len() >= cap || rd.visited >= MAX_VISIT || rd.started.elapsed().as_millis() > rd.budget_ms {
            break;
        }
        walk(c, depth + 1, snap, rd, cap);
    }
}

impl Snapshot {
    fn el(&self, id: usize) -> Result<&Ax, String> {
        self.elems.get(id).ok_or_else(|| format!("no element {id} on screen any more"))
    }

    /// Presses a control the way its app expects (AXPress, picking, opening its menu).
    pub fn invoke(&self, id: usize) -> Result<bool, String> {
        let el = self.el(id)?;
        let actions = el.actions();
        for a in ["AXPress", "AXPick", "AXConfirm", "AXShowMenu"] {
            if actions.iter().any(|x| x == a) {
                return Ok(el.perform(a));
            }
        }
        if el.settable("AXSelected") {
            return Ok(el.set_bool("AXSelected", true));
        }
        Ok(false)
    }

    /// Puts text into a field. False when it takes no direct value, so the caller types instead.
    pub fn set_text(&self, id: usize, text: &str) -> Result<bool, String> {
        let el = self.el(id)?;
        if el.settable("AXValue") && el.set_string("AXValue", text) {
            return Ok(true);
        }
        let _ = el.set_bool("AXFocused", true);
        Ok(false)
    }

    pub fn focus(&self, id: usize) -> Result<(), String> {
        if self.el(id)?.set_bool("AXFocused", true) {
            Ok(())
        } else {
            Err("that control can't take the keyboard".into())
        }
    }

    pub fn value_of(&self, id: usize) -> Option<String> {
        let el = self.el(id).ok()?;
        if el.string("AXRole").as_deref() == Some("AXSecureTextField") {
            return None;
        }
        el.string("AXValue")
    }
}
