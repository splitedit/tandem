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

pub const MAX_NODES: usize = 400;
pub const MAX_DEPTH: usize = 16;

#[cfg(windows)]
mod imp {
    use super::{Node, MAX_DEPTH, MAX_NODES};
    use uiautomation::patterns::{
        UIExpandCollapsePattern, UIInvokePattern, UISelectionItemPattern, UITogglePattern,
        UIValuePattern,
    };
    use uiautomation::types::{ControlType, Handle};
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
    }

    impl Uia {
        /// One per thread: UI Automation is COM and stays on the thread that made it.
        pub fn new() -> Result<Self, String> {
            let auto = UIAutomation::new().map_err(|e| e.to_string())?;
            let walker = auto.get_control_view_walker().map_err(|e| e.to_string())?;
            Ok(Self { auto, walker })
        }

        pub fn snapshot(&self, hwnd: isize) -> Result<Snapshot, String> {
            let root = self
                .auto
                .element_from_handle(Handle::from(HWND(hwnd as *mut core::ffi::c_void)))
                .map_err(|e| e.to_string())?;
            let mut snap = Snapshot {
                text: String::new(),
                nodes: Vec::new(),
                elems: Vec::new(),
            };
            self.walk(&root, 0, &mut snap);
            Ok(snap)
        }

        fn walk(&self, el: &UIElement, depth: usize, snap: &mut Snapshot) {
            if snap.elems.len() >= MAX_NODES || depth > MAX_DEPTH {
                return;
            }
            if !el.is_offscreen().unwrap_or(false) {
                let role = el
                    .get_control_type()
                    .map(|c| format!("{c:?}"))
                    .unwrap_or_else(|_| "Unknown".into());
                let mut name: String = el.get_name().unwrap_or_default().chars().take(70).collect();
                name = name.replace(['\n', '\r'], " ");
                let r = el.get_bounding_rectangle().ok();
                let (x, y, w, h) = r
                    .map(|r| (r.get_left(), r.get_top(), r.get_width(), r.get_height()))
                    .unwrap_or((0, 0, 0, 0));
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
                if interesting && w > 0 && h > 0 {
                    let id = snap.elems.len();
                    let mut line = format!("{}[{id}] {role} \"{name}\"", "  ".repeat(depth.min(8)));
                    if matches!(
                        el.get_control_type(),
                        Ok(ControlType::Edit) | Ok(ControlType::ComboBox)
                    ) {
                        if let Ok(v) = el
                            .get_pattern::<UIValuePattern>()
                            .and_then(|p| p.get_value())
                        {
                            let v: String = v.chars().take(60).collect();
                            line.push_str(&format!(" value=\"{v}\""));
                        }
                    }
                    if !el.is_enabled().unwrap_or(true) {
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
            let mut child = self.walker.get_first_child(el).ok();
            while let Some(c) = child {
                if snap.elems.len() >= MAX_NODES {
                    break;
                }
                self.walk(&c, depth + 1, snap);
                child = self.walker.get_next_sibling(&c).ok();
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
    }
}

pub use imp::*;
