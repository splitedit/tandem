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
