// Reading and working an app through Windows UI Automation: the same hidden list of buttons,
// fields and labels that screen readers use. Reading it is cheap text (no screenshot), gives
// exact positions, and pressing a button through it never touches your mouse.
#[derive(Clone, Debug)]
#[allow(dead_code)] // role and name are kept for logs and future labels
pub struct Node {
    pub role: String,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Node {
    pub fn center(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
}

pub const MAX_NODES: usize = 250;
pub const MAX_DEPTH: usize = 16;
/// Most elements looked at in one reading, however few are kept. Big web pages have thousands.
pub const MAX_VISIT: usize = 900;
/// Longest a reading may take, so a huge page never makes every step wait seconds.
pub const BUDGET_MS: u128 = 550;

#[cfg(windows)]
mod imp {
    use super::{Node, BUDGET_MS, MAX_DEPTH, MAX_NODES, MAX_VISIT};
    use uiautomation::patterns::{
        UIExpandCollapsePattern, UIInvokePattern, UISelectionItemPattern, UITextPattern,
        UITogglePattern, UIValuePattern,
    };
    use std::time::Instant;
    use uiautomation::types::{ControlType, Handle, TreeScope, UIProperty};
    use uiautomation::variants::Variant;
    use uiautomation::core::UICacheRequest;
    use uiautomation::{UIAutomation, UIElement, UITreeWalker};
    use windows::Win32::Foundation::HWND;

    /// One reading of a window. Element ids in `text` index into `elems`.
    pub struct Snapshot {
        pub text: String,
        pub nodes: Vec<Node>,
        elems: Vec<UIElement>,
    }

    pub struct Uia {
        auto: UIAutomation,
        walker: UITreeWalker,
        /// Name, kind and position are fetched together with each element in ONE call, instead of
        /// one slow cross-process call per property. This is the big speed-up on browsers.
        cache: UICacheRequest,
    }

    /// Where one reading is up to.
    struct Reading {
        started: Instant,
        visited: usize,
        /// The window's own rectangle (left, top, right, bottom).
        win: (i32, i32, i32, i32),
        /// Leave web page documents out (they were already read first).
        skip_docs: bool,
        budget_ms: u128,
        /// Where the last control's line starts in the text, so a wrapper that only repeats the control
        /// inside it (a list row holding a link of the same name) can be swapped for the control itself.
        last_start: Option<usize>,
        /// A dialog that was already read on its own: leave it out of the main window's reading.
        skip_hwnd: isize,
    }

    impl Uia {
        /// One per thread: UI Automation is COM and stays on the thread that made it.
        pub fn new() -> Result<Self, String> {
            let auto = UIAutomation::new().map_err(|e| e.to_string())?;
            let walker = auto.get_control_view_walker().map_err(|e| e.to_string())?;
            let cache = auto.create_cache_request().map_err(|e| e.to_string())?;
            for p in [
                UIProperty::Name,
                UIProperty::ControlType,
                UIProperty::BoundingRectangle,
                UIProperty::NativeWindowHandle,
            ] {
                cache.add_property(p).map_err(|e| e.to_string())?;
            }
            Ok(Self { auto, walker, cache })
        }

        /// What is under a screen point right now, like `Button "Oval" (selected)`. Used right after a
        /// click so the agent is told what it actually hit and whether it took, instead of guessing
        /// from a list that may not change (picking a tool or colour often leaves it the same).
        pub fn describe_at(&self, x: i32, y: i32) -> Option<String> {
            let el = self.auto.element_from_point(uiautomation::types::Point::new(x, y)).ok()?;
            // The pointer is often over a label inside the button: look at it and up to two parents
            // for one that has a state, and take the name from whichever has one.
            let mut cur = el;
            let mut best: Option<(String, String, Vec<&'static str>)> = None;
            for _ in 0..3 {
                let role = cur.get_localized_control_type().unwrap_or_default();
                let name: String = cur
                    .get_name()
                    .unwrap_or_default()
                    .replace(['\n', '\r'], " ")
                    .chars()
                    .take(60)
                    .collect();
                let mut state: Vec<&'static str> = Vec::new();
                if let Ok(p) = cur.get_pattern::<UISelectionItemPattern>() {
                    if p.is_selected().unwrap_or(false) {
                        state.push("selected");
                    }
                }
                if let Ok(p) = cur.get_pattern::<UITogglePattern>() {
                    if matches!(p.get_toggle_state(), Ok(uiautomation::types::ToggleState::On)) {
                        state.push("on");
                    }
                }
                if best.is_none() {
                    best = Some((role.clone(), name.clone(), state.clone()));
                }
                if !state.is_empty() {
                    best = Some((role, name, state));
                    break;
                }
                match self.walker.get_parent(&cur) {
                    Ok(p) => cur = p,
                    Err(_) => break,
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

        /// Reads the app's window, and first, when it has one open, its dialog (Save as, a
        /// "replace?" question). A dialog used to come last in the reading and was often cut off, so
        /// the agent could not see the file name box or the Save button and guessed where they were.
        pub fn snapshot_with(&self, hwnd: isize, dialog: Option<(isize, &str)>) -> Result<Snapshot, String> {
            let mut skip_hwnd = 0isize;
            let mut snap = Snapshot { text: String::new(), nodes: Vec::new(), elems: Vec::new() };
            if let Some((dh, title)) = dialog {
                if let Ok(droot) = self
                    .auto
                    .element_from_handle_build_cache(Handle::from(HWND(dh as *mut core::ffi::c_void)), &self.cache)
                {
                    let dwin = droot
                        .get_cached_bounding_rectangle()
                        .map(|r| (r.get_left(), r.get_top(), r.get_right(), r.get_bottom()))
                        .unwrap_or((i32::MIN, i32::MIN, i32::MAX, i32::MAX));
                    snap.text.push_str(&format!(
                        "DIALOG IN FRONT of the app: \"{}\". Deal with it first, using these controls:\n",
                        title.chars().take(60).collect::<String>()
                    ));
                    let mut rd = Reading { started: Instant::now(), visited: 0, win: dwin, skip_docs: false, budget_ms: 450, last_start: None, skip_hwnd: 0 };
                    self.walk(&droot, 1, &mut snap, &mut rd, MAX_NODES - 60);
                    snap.text.push_str("Behind the dialog, the app's own window:\n");
                    skip_hwnd = dh;
                }
            }
            self.read_window(hwnd, snap, skip_hwnd)
        }

        fn read_window(&self, hwnd: isize, mut snap: Snapshot, skip_hwnd: isize) -> Result<Snapshot, String> {
            let root = self
                .auto
                .element_from_handle_build_cache(
                    Handle::from(HWND(hwnd as *mut core::ffi::c_void)),
                    &self.cache,
                )
                .map_err(|e| e.to_string())?;
            let win = root
                .get_cached_bounding_rectangle()
                .map(|r| (r.get_left(), r.get_top(), r.get_right(), r.get_bottom()))
                .unwrap_or((i32::MIN, i32::MIN, i32::MAX, i32::MAX));
            // In a browser the tab strip and toolbar come first and used up the whole reading, so the
            // agent never saw the page itself (and could not tell that scrolling worked). The web page
            // is read first, then the browser's own bar with what is left.
            let doc = self
                .auto
                .create_property_condition(
                    UIProperty::ControlType,
                    Variant::from(ControlType::Document as i32),
                    None,
                )
                .ok()
                .and_then(|c| root.find_first_build_cache(TreeScope::Descendants, &c, &self.cache).ok())
                .filter(|d| {
                    d.get_cached_bounding_rectangle()
                        .map(|r| r.get_width() > 100 && r.get_height() > 100)
                        .unwrap_or(false)
                });
            if let Some(d) = doc {
                snap.text.push_str("Web page:\n");
                let mut rd = Reading { started: Instant::now(), visited: 0, win, skip_docs: false, budget_ms: BUDGET_MS, last_start: None, skip_hwnd };
                self.walk(&d, 1, &mut snap, &mut rd, MAX_NODES - 50);
                snap.text.push_str("Browser (tabs, address bar):\n");
                let mut rd = Reading { started: Instant::now(), visited: 0, win, skip_docs: true, budget_ms: 200, last_start: None, skip_hwnd };
                self.walk(&root, 0, &mut snap, &mut rd, MAX_NODES);
            } else {
                let mut rd = Reading { started: Instant::now(), visited: 0, win, skip_docs: false, budget_ms: BUDGET_MS, last_start: None, skip_hwnd };
                self.walk(&root, 0, &mut snap, &mut rd, MAX_NODES);
            }
            // Incognito shield: a private window (or a password manager) is never read.
            let title = crate::input::info(hwnd).map(|w| w.title).unwrap_or_default();
            if crate::privacy::private_title(&title)
                || snap.nodes.iter().any(|n| crate::privacy::private_label(&title, &n.role, &n.name))
            {
                crate::privacy::mark_private(hwnd);
                return Err(crate::privacy::SKIPPED.into());
            }
            Ok(snap)
        }

        /// The text in the control that has the keyboard focus right now (a text box or a document),
        /// so typed or pasted text can be checked. None when it can't be read.
        pub fn focused_text(&self) -> Option<String> {
            let el = self.auto.get_focused_element().ok()?;
            if let Ok(p) = el.get_pattern::<UIValuePattern>() {
                if let Ok(v) = p.get_value() {
                    if !v.is_empty() {
                        return Some(v);
                    }
                }
            }
            if let Ok(p) = el.get_pattern::<UITextPattern>() {
                if let Ok(r) = p.get_document_range() {
                    if let Ok(t) = r.get_text(200_000) {
                        return Some(t);
                    }
                }
            }
            None
        }

        /// What an app offers, read on a first visit without clicking anything: every menu in its
        /// menu bar is opened through UI Automation (Expand, never Invoke), its items and their
        /// shortcuts are read, and it is closed again. Ribbon tabs and buttons that show a shortcut or
        /// a tooltip are read too. Nothing is chosen, saved or deleted. Lines like
        /// "File > Save as... (Ctrl+Shift+S)". Stops after `budget_ms`.
        pub fn explore_app(&self, hwnd: isize, budget_ms: u128) -> Vec<String> {
            let started = Instant::now();
            let mut out: Vec<String> = Vec::new();
            let Ok(root) = self.auto.element_from_handle(Handle::from(HWND(hwnd as *mut core::ffi::c_void))) else {
                return out;
            };
            let cond = |t: ControlType| self.auto.create_property_condition(UIProperty::ControlType, Variant::from(t as i32), None).ok();
            let clean = |s: String| -> String {
                s.replace('&', "").replace(['\n', '\r'], " ").split_whitespace().collect::<Vec<_>>().join(" ").chars().take(70).collect()
            };
            // Win32 menus put the shortcut after a tab in the name ("Save\tCtrl+S").
            let item_line = |el: &UIElement| -> Option<(String, String)> {
                let raw = el.get_name().unwrap_or_default();
                let (name, in_name) = match raw.split_once('\t') {
                    Some((n, k)) => (n.to_string(), k.trim().to_string()),
                    None => (raw.clone(), String::new()),
                };
                let name = clean(name);
                if name.trim().is_empty() {
                    return None;
                }
                let key = el.get_accelerator_key().ok().filter(|k| !k.trim().is_empty()).unwrap_or(in_name);
                Some((name, clean(key)))
            };
            // 1. The menu bar.
            if let Some(c) = cond(ControlType::MenuBar) {
                let bars = root.find_all(TreeScope::Descendants, &c).unwrap_or_default();
                let mi = cond(ControlType::MenuItem);
                let menu = cond(ControlType::Menu);
                for bar in bars.iter().take(2) {
                    let tops = mi.as_ref().and_then(|m| bar.find_all(TreeScope::Children, m).ok()).unwrap_or_default();
                    // The title bar's own "System" menu is not the app's.
                    if tops.len() == 1 && tops[0].get_name().unwrap_or_default().eq_ignore_ascii_case("system") {
                        continue;
                    }
                    for top in tops.iter().take(12) {
                        if started.elapsed().as_millis() > budget_ms {
                            return out;
                        }
                        let Some((tname, _)) = item_line(top) else { continue };
                        let Ok(p) = top.get_pattern::<UIExpandCollapsePattern>() else {
                            out.push(tname);
                            continue;
                        };
                        if p.expand().is_err() {
                            out.push(tname);
                            continue;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(350));
                        // The items are under the menu item (new apps) or in a popup menu window (Win32).
                        let mut items = mi.as_ref().and_then(|m| top.find_all(TreeScope::Descendants, m).ok()).unwrap_or_default();
                        if items.is_empty() {
                            if let (Ok(desk), Some(mc), Some(m)) = (self.auto.get_root_element(), menu.as_ref(), mi.as_ref()) {
                                for pop in desk.find_all(TreeScope::Children, mc).unwrap_or_default() {
                                    items.extend(pop.find_all(TreeScope::Descendants, m).unwrap_or_default());
                                }
                            }
                        }
                        for it in items.iter().take(40) {
                            if let Some((n, k)) = item_line(it) {
                                out.push(if k.is_empty() { format!("{tname} > {n}") } else { format!("{tname} > {n} ({k})") });
                            }
                        }
                        let _ = p.collapse();
                        std::thread::sleep(std::time::Duration::from_millis(120));
                    }
                }
            }
            // 2. Ribbon tabs, and buttons that show a shortcut or a tooltip.
            let mut seen: std::collections::HashSet<String> = out.iter().cloned().collect();
            for t in [ControlType::TabItem, ControlType::Button, ControlType::SplitButton, ControlType::MenuItem] {
                if started.elapsed().as_millis() > budget_ms || out.len() >= 160 {
                    break;
                }
                let Some(c) = cond(t) else { continue };
                for el in root.find_all(TreeScope::Descendants, &c).unwrap_or_default().iter().take(300) {
                    if started.elapsed().as_millis() > budget_ms || out.len() >= 160 {
                        break;
                    }
                    let Some((n, mut k)) = item_line(el) else { continue };
                    let help = clean(el.get_help_text().unwrap_or_default());
                    if k.is_empty() {
                        // Tooltips like "Bold (Ctrl+B)".
                        if let (Some(a), Some(b)) = (help.find('('), help.rfind(')')) {
                            let inner = &help[a + 1..b.max(a + 1)];
                            if inner.contains("Ctrl") || inner.contains("Alt") || inner.contains("Shift") || inner.starts_with('F') {
                                k = inner.to_string();
                            }
                        }
                    }
                    let line = match t {
                        ControlType::TabItem => format!("tab: {n}"),
                        _ if !k.is_empty() => format!("{n} ({k})"),
                        _ => continue,
                    };
                    if seen.insert(line.clone()) {
                        out.push(line);
                    }
                }
            }
            out.truncate(160);
            out
        }

        /// The name of the first text in the window that starts with `prefix` ("Display is 360" in
        /// Calculator), so a result is read from the app itself, not taken on trust.
        pub fn text_starting(&self, hwnd: isize, prefix: &str) -> Option<String> {
            let root = self.auto.element_from_handle(Handle::from(HWND(hwnd as *mut core::ffi::c_void))).ok()?;
            let c = self.auto.create_property_condition(UIProperty::ControlType, Variant::from(ControlType::Text as i32), None).ok()?;
            let p = prefix.to_lowercase();
            root.find_all(TreeScope::Descendants, &c)
                .ok()?
                .into_iter()
                .filter_map(|e| e.get_name().ok())
                .find(|n| n.to_lowercase().starts_with(&p))
        }

        /// The text of the window's main document or big text box (Notepad, WordPad, a text editor),
        /// so an agent knows what is already written before it types. None when there is no such
        /// control or it can't be read.
        pub fn document_text(&self, hwnd: isize) -> Option<String> {
            let root = self
                .auto
                .element_from_handle(Handle::from(HWND(hwnd as *mut core::ffi::c_void)))
                .ok()?;
            let big = |e: &UIElement| {
                e.get_bounding_rectangle()
                    .map(|r| r.get_width() > 150 && r.get_height() > 100)
                    .unwrap_or(false)
            };
            let mut found = None;
            for t in [ControlType::Document, ControlType::Edit] {
                let Ok(c) = self.auto.create_property_condition(UIProperty::ControlType, Variant::from(t as i32), None) else { continue };
                if let Ok(list) = root.find_all(TreeScope::Descendants, &c) {
                    if let Some(e) = list.into_iter().filter(|e| big(e)).next() {
                        found = Some(e);
                        break;
                    }
                }
            }
            let el = found?;
            if let Ok(p) = el.get_pattern::<UIValuePattern>() {
                if let Ok(v) = p.get_value() {
                    if !v.is_empty() {
                        return Some(v);
                    }
                }
            }
            let p = el.get_pattern::<UITextPattern>().ok()?;
            let r = p.get_document_range().ok()?;
            r.get_text(200_000).ok()
        }

        fn walk(&self, el: &UIElement, depth: usize, snap: &mut Snapshot, rd: &mut Reading, cap: usize) {
            if snap.elems.len() >= cap
                || depth > MAX_DEPTH
                || rd.visited >= MAX_VISIT
                || rd.started.elapsed().as_millis() > rd.budget_ms
            {
                return;
            }
            rd.visited += 1;
            if rd.skip_hwnd != 0 {
                if let Ok(h) = el.get_cached_native_window_handle() {
                    if isize::from(h) == rd.skip_hwnd {
                        return;
                    }
                }
            }
            let ctype = el.get_cached_control_type().ok();
            if rd.skip_docs && matches!(ctype, Some(ControlType::Document)) {
                return;
            }
            let r = el.get_cached_bounding_rectangle().ok();
            let (x, y, w, h) = r
                .map(|r| (r.get_left(), r.get_top(), r.get_width(), r.get_height()))
                .unwrap_or((0, 0, 0, 0));
            // Everything scrolled or collapsed out of the window is skipped along with its children.
            let outside = w > 0
                && h > 0
                && (x + w <= rd.win.0 || x >= rd.win.2 || y + h <= rd.win.1 || y >= rd.win.3);
            if outside {
                return;
            }
            {
                let role = ctype
                    .map(|c| format!("{c:?}"))
                    .unwrap_or_else(|| "Unknown".into());
                let mut name: String = el
                    .get_cached_name()
                    .unwrap_or_default()
                    .chars()
                    .take(70)
                    .collect();
                name = name.replace(['\n', '\r'], " ");
                let interesting = !name.is_empty()
                    || matches!(
                        role.as_str(),
                        "Edit"
                            | "Button"
                            | "ComboBox"
                            | "CheckBox"
                            | "MenuItem"
                            | "TabItem"
                            | "ListItem"
                            | "Hyperlink"
                            | "Slider"
                    );
                // The same control listed twice: a row or group wrapping a link or button of the same name
                // and size, or a label repeating its button's name. Listing both doubles the list and
                // makes the AI unsure which to press. Keep the one that can be pressed.
                let mut dropped_inner = false;
                if interesting && w > 0 && h > 0 && !name.is_empty() {
                    if let (Some(start), Some(prev)) = (rd.last_start, snap.nodes.last()) {
                        let near = |a: i32, b: i32| (a - b).abs() <= 3;
                        let same_box = near(prev.x, x) && near(prev.y, y) && near(prev.w, w) && near(prev.h, h);
                        let inside = prev.x - 3 <= x
                            && prev.y - 3 <= y
                            && x + w <= prev.x + prev.w + 3
                            && y + h <= prev.y + prev.h + 3;
                        if prev.name == name {
                            if same_box
                                && matches!(prev.role.as_str(), "ListItem" | "Group" | "Custom" | "Pane")
                                && matches!(
                                    role.as_str(),
                                    "Hyperlink" | "Button" | "MenuItem" | "TabItem" | "CheckBox" | "ComboBox" | "Edit"
                                )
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
                    if matches!(ctype, Some(ControlType::Edit) | Some(ControlType::ComboBox)) {
                        if let Ok(v) = el
                            .get_pattern::<UIValuePattern>()
                            .and_then(|p| p.get_value())
                        {
                            let v: String = v.chars().take(60).collect();
                            line.push_str(&format!(" value=\"{v}\""));
                        }
                    }
                    // Only buttons are checked for "disabled" (one slow call each), and only the first few.
                    if matches!(ctype, Some(ControlType::Button)) && snap.elems.len() < 60 && !el.is_enabled().unwrap_or(true) {
                        line.push_str(" disabled");
                    }
                    line.push_str(&format!(" @{x},{y} {w}x{h}\n"));
                    snap.text.push_str(&line);
                    snap.nodes.push(Node {
                        role,
                        name,
                        x,
                        y,
                        w,
                        h,
                    });
                    snap.elems.push(el.clone());
                }
            }
            let mut child = self.walker.get_first_child_build_cache(el, &self.cache).ok();
            while let Some(c) = child {
                if snap.elems.len() >= cap
                    || rd.visited >= MAX_VISIT
                    || rd.started.elapsed().as_millis() > rd.budget_ms
                {
                    break;
                }
                self.walk(&c, depth + 1, snap, rd, cap);
                child = self.walker.get_next_sibling_build_cache(&c, &self.cache).ok();
            }
        }
    }

    impl Snapshot {
        fn el(&self, id: usize) -> Result<&UIElement, String> {
            self.elems
                .get(id)
                .ok_or_else(|| format!("no element {id} on screen any more"))
        }

        /// Presses a control the way its app expects: invoke, toggle, select or expand.
        /// Returns false when the control has none of those, so the caller can decide on a click.
        pub fn invoke(&self, id: usize) -> Result<bool, String> {
            let el = self.el(id)?;
            if let Ok(p) = el.get_pattern::<UIInvokePattern>() {
                return p.invoke().map(|_| true).map_err(|e| e.to_string());
            }
            if let Ok(p) = el.get_pattern::<UITogglePattern>() {
                return p.toggle().map(|_| true).map_err(|e| e.to_string());
            }
            if let Ok(p) = el.get_pattern::<UISelectionItemPattern>() {
                return p.select().map(|_| true).map_err(|e| e.to_string());
            }
            if let Ok(p) = el.get_pattern::<UIExpandCollapsePattern>() {
                return p.expand().map(|_| true).map_err(|e| e.to_string());
            }
            Ok(false)
        }

        /// Puts text into a field. Returns false when the field takes no direct value, so the
        /// caller focuses it and types instead.
        pub fn set_text(&self, id: usize, text: &str) -> Result<bool, String> {
            let el = self.el(id)?;
            if let Ok(p) = el.get_pattern::<UIValuePattern>() {
                if p.set_value(text).is_ok() {
                    return Ok(true);
                }
            }
            el.set_focus().map_err(|e| e.to_string())?;
            Ok(false)
        }

        pub fn focus(&self, id: usize) -> Result<(), String> {
            self.el(id)?.set_focus().map_err(|e| e.to_string())
        }

        /// Reads a field's current value back (None when it has no value pattern).
        pub fn value_of(&self, id: usize) -> Option<String> {
            let el = self.el(id).ok()?;
            let p = el.get_pattern::<UIValuePattern>().ok()?;
            p.get_value().ok()
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Node;
    pub struct Snapshot {
        pub text: String,
        pub nodes: Vec<Node>,
    }
    pub struct Uia;
    impl Uia {
        pub fn new() -> Result<Self, String> {
            Err("UI Automation is Windows only".into())
        }
        pub fn snapshot(&self, _h: isize) -> Result<Snapshot, String> {
            Err("Windows only".into())
        }
        pub fn describe_at(&self, _x: i32, _y: i32) -> Option<String> {
            None
        }
        pub fn snapshot_with(&self, _h: isize, _d: Option<(isize, &str)>) -> Result<Snapshot, String> {
            Err("Windows only".into())
        }
        pub fn focused_text(&self) -> Option<String> {
            None
        }
        pub fn text_starting(&self, _h: isize, _p: &str) -> Option<String> {
            None
        }
        pub fn explore_app(&self, _h: isize, _budget_ms: u128) -> Vec<String> {
            Vec::new()
        }
        pub fn document_text(&self, _h: isize) -> Option<String> {
            None
        }
    }
    impl Snapshot {
        pub fn invoke(&self, _id: usize) -> Result<bool, String> {
            Err("Windows only".into())
        }
        pub fn set_text(&self, _id: usize, _t: &str) -> Result<bool, String> {
            Err("Windows only".into())
        }
        pub fn focus(&self, _id: usize) -> Result<(), String> {
            Err("Windows only".into())
        }
        pub fn value_of(&self, _id: usize) -> Option<String> {
            None
        }
    }
}

pub use imp::*;
