//! Linux system calls shared by the Linux parts of Tandem (input_linux.rs, uia_linux.rs,
//! hotkey_linux.rs): the X11 window list and window properties (EWMH, the standard every desktop
//! follows), the AT-SPI accessibility bus (the tree Orca, the Linux screen reader, reads) and which
//! kind of session this is (X11 or Wayland).
#![allow(dead_code)]
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{Atom, AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask, MapState, Window};
use x11rb::rust_connection::RustConnection;

/// A Wayland session (GNOME and KDE by default these days). Apps there can't see other windows or
/// send keys to them, so some things work only for apps running through XWayland.
pub fn wayland() -> bool {
    std::env::var("XDG_SESSION_TYPE").map(|v| v.eq_ignore_ascii_case("wayland")).unwrap_or(false)
        || (std::env::var_os("WAYLAND_DISPLAY").is_some() && std::env::var_os("DISPLAY").is_none())
}

/// Whether a program is installed (on the PATH).
pub fn has_program(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()))
        .unwrap_or(false)
}

pub struct X {
    pub conn: RustConnection,
    pub root: Window,
    pub width: u16,
    pub height: u16,
    atoms: Mutex<HashMap<&'static str, Atom>>,
}

/// The X server (or XWayland), connected once. None when there is no X display at all.
pub fn x() -> Option<&'static X> {
    static X11: OnceLock<Option<X>> = OnceLock::new();
    X11.get_or_init(|| {
        std::env::var_os("DISPLAY")?;
        let (conn, screen) = x11rb::connect(None).ok()?;
        let s = conn.setup().roots.get(screen)?;
        let (root, width, height) = (s.root, s.width_in_pixels, s.height_in_pixels);
        Some(X { conn, root, width, height, atoms: Mutex::new(HashMap::new()) })
    })
    .as_ref()
}

impl X {
    pub fn atom(&self, name: &'static str) -> Atom {
        if let Ok(g) = self.atoms.lock() {
            if let Some(a) = g.get(name) {
                return *a;
            }
        }
        let a = self
            .conn
            .intern_atom(false, name.as_bytes())
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.atom)
            .unwrap_or(0);
        if let Ok(mut g) = self.atoms.lock() {
            g.insert(name, a);
        }
        a
    }

    fn prop_raw(&self, win: Window, name: &'static str) -> Option<x11rb::protocol::xproto::GetPropertyReply> {
        let a = self.atom(name);
        self.conn.get_property(false, win, a, AtomEnum::ANY, 0, 4096).ok()?.reply().ok()
    }

    pub fn prop32(&self, win: Window, name: &'static str) -> Vec<u32> {
        self.prop_raw(win, name).and_then(|r| r.value32().map(|v| v.collect())).unwrap_or_default()
    }

    pub fn prop_str(&self, win: Window, name: &'static str) -> String {
        self.prop_raw(win, name).map(|r| String::from_utf8_lossy(&r.value).trim_end_matches('\0').to_string()).unwrap_or_default()
    }

    /// Top-level app windows, front to back.
    pub fn clients(&self) -> Vec<Window> {
        let mut v = self.prop32(self.root, "_NET_CLIENT_LIST_STACKING");
        if v.is_empty() {
            v = self.prop32(self.root, "_NET_CLIENT_LIST");
        }
        v.reverse();
        v
    }

    pub fn active(&self) -> Window {
        self.prop32(self.root, "_NET_ACTIVE_WINDOW").first().copied().unwrap_or(0)
    }

    pub fn title(&self, win: Window) -> String {
        let t = self.prop_str(win, "_NET_WM_NAME");
        if t.is_empty() {
            self.prop_str(win, "WM_NAME")
        } else {
            t
        }
    }

    pub fn pid(&self, win: Window) -> u32 {
        self.prop32(win, "_NET_WM_PID").first().copied().unwrap_or(0)
    }

    /// (x, y, width, height) on the screen.
    pub fn rect(&self, win: Window) -> Option<(i32, i32, i32, i32)> {
        let g = self.conn.get_geometry(win).ok()?.reply().ok()?;
        let t = self.conn.translate_coordinates(win, self.root, 0, 0).ok()?.reply().ok()?;
        Some((i32::from(t.dst_x), i32::from(t.dst_y), i32::from(g.width), i32::from(g.height)))
    }

    pub fn viewable(&self, win: Window) -> bool {
        self.conn
            .get_window_attributes(win)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|a| a.map_state == MapState::VIEWABLE)
            .unwrap_or(false)
    }

    pub fn has_state(&self, win: Window, state: &'static str) -> bool {
        let a = self.atom(state);
        self.prop32(win, "_NET_WM_STATE").contains(&a)
    }

    pub fn is_type(&self, win: Window, kind: &'static str) -> bool {
        let a = self.atom(kind);
        self.prop32(win, "_NET_WM_WINDOW_TYPE").contains(&a)
    }

    pub fn transient_for(&self, win: Window) -> Window {
        self.prop32(win, "WM_TRANSIENT_FOR").first().copied().unwrap_or(0)
    }

    /// WM_CLASS's class part ("Gedit", "firefox").
    pub fn class(&self, win: Window) -> String {
        let raw = self.prop_raw(win, "WM_CLASS").map(|r| r.value).unwrap_or_default();
        let parts: Vec<String> = raw.split(|b| *b == 0).filter(|p| !p.is_empty()).map(|p| String::from_utf8_lossy(p).to_string()).collect();
        parts.last().cloned().unwrap_or_default()
    }

    /// Asks the window manager to bring a window to the front and give it the keyboard.
    pub fn activate(&self, win: Window) {
        let atom = self.atom("_NET_ACTIVE_WINDOW");
        let ev = ClientMessageEvent::new(32, win, atom, [2u32, 0, 0, 0, 0]);
        let _ = self.conn.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, ev);
        let _ = self.conn.map_window(win);
        let _ = self.conn.flush();
    }

    pub fn pointer(&self) -> Option<(i32, i32)> {
        let r = self.conn.query_pointer(self.root).ok()?.reply().ok()?;
        Some((i32::from(r.root_x), i32::from(r.root_y)))
    }

    /// The bottom of the usable screen (above a bottom panel).
    pub fn work_bottom(&self) -> i32 {
        let w = self.prop32(self.root, "_NET_WORKAREA");
        if w.len() >= 4 && w[3] > 0 {
            (w[1] + w[3]) as i32
        } else {
            i32::from(self.height)
        }
    }

    /// Which keys are held down right now (X key codes, which are Linux key codes plus 8).
    pub fn keymap(&self) -> Option<[u8; 32]> {
        let r = self.conn.query_keymap().ok()?.reply().ok()?;
        Some(r.keys)
    }
}

/// The accessibility bus, where apps publish their buttons, fields and labels (AT-SPI).
pub mod a11y {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;
    use zbus::blocking::Connection;
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

    /// One accessible element: the app's bus name and the object's path.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Acc {
        pub bus: String,
        pub path: OwnedObjectPath,
    }

    pub const ROOT_BUS: &str = "org.a11y.atspi.Registry";
    pub const ROOT_PATH: &str = "/org/a11y/atspi/accessible/root";

    pub fn conn() -> Option<&'static Connection> {
        static C: OnceLock<Option<Connection>> = OnceLock::new();
        C.get_or_init(|| {
            let session = Connection::session().ok()?;
            // Apps only publish their controls once something says it is reading them.
            let _ = session.call_method(
                Some("org.a11y.Bus"),
                "/org/a11y/bus",
                Some("org.freedesktop.DBus.Properties"),
                "Set",
                &("org.a11y.Status", "IsEnabled", Value::from(true)),
            );
            let reply = session
                .call_method(Some("org.a11y.Bus"), "/org/a11y/bus", Some("org.a11y.Bus"), "GetAddress", &())
                .ok()?;
            let addr: String = reply.body().deserialize().ok()?;
            zbus::blocking::connection::Builder::address(addr.as_str())
                .ok()?
                .method_timeout(Duration::from_millis(900))
                .build()
                .ok()
        })
        .as_ref()
    }

    pub fn root() -> Acc {
        Acc { bus: ROOT_BUS.into(), path: OwnedObjectPath::try_from(ROOT_PATH).expect("valid path") }
    }

    impl Acc {
        fn call<B, R>(&self, iface: &str, method: &str, body: &B) -> Option<R>
        where
            B: serde::Serialize + zbus::zvariant::DynamicType,
            R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
        {
            let c = conn()?;
            let m = c.call_method(Some(self.bus.as_str()), self.path.as_str(), Some(iface), method, body).ok()?;
            m.body().deserialize::<R>().ok()
        }

        fn prop(&self, iface: &str, name: &str) -> Option<OwnedValue> {
            self.call("org.freedesktop.DBus.Properties", "Get", &(iface, name))
        }

        pub fn name(&self) -> String {
            self.prop("org.a11y.atspi.Accessible", "Name").and_then(|v| String::try_from(v).ok()).unwrap_or_default()
        }

        pub fn description(&self) -> String {
            self.prop("org.a11y.atspi.Accessible", "Description").and_then(|v| String::try_from(v).ok()).unwrap_or_default()
        }

        pub fn role_name(&self) -> String {
            self.call::<_, String>("org.a11y.atspi.Accessible", "GetRoleName", &()).unwrap_or_default()
        }

        pub fn children(&self) -> Vec<Acc> {
            self.call::<_, Vec<(String, OwnedObjectPath)>>("org.a11y.atspi.Accessible", "GetChildren", &())
                .unwrap_or_default()
                .into_iter()
                .filter(|(b, p)| !b.is_empty() && p.as_str() != "/org/a11y/atspi/null")
                .map(|(bus, path)| Acc { bus, path })
                .collect()
        }

        pub fn parent(&self) -> Option<Acc> {
            let v = self.prop("org.a11y.atspi.Accessible", "Parent")?;
            let (bus, path): (String, OwnedObjectPath) = v.try_into().ok()?;
            (!bus.is_empty() && path.as_str() != "/org/a11y/atspi/null").then_some(Acc { bus, path })
        }

        /// The state bits (see STATE_*).
        pub fn states(&self) -> u64 {
            let v = self.call::<_, Vec<u32>>("org.a11y.atspi.Accessible", "GetState", &()).unwrap_or_default();
            u64::from(v.first().copied().unwrap_or(0)) | (u64::from(v.get(1).copied().unwrap_or(0)) << 32)
        }

        /// (x, y, width, height) on the screen.
        pub fn extents(&self) -> Option<(i32, i32, i32, i32)> {
            self.call::<_, (i32, i32, i32, i32)>("org.a11y.atspi.Component", "GetExtents", &(0u32,))
        }

        pub fn at_point(&self, x: i32, y: i32) -> Option<Acc> {
            let (bus, path) = self.call::<_, (String, OwnedObjectPath)>("org.a11y.atspi.Component", "GetAccessibleAtPoint", &(x, y, 0u32))?;
            (!bus.is_empty() && path.as_str() != "/org/a11y/atspi/null").then_some(Acc { bus, path })
        }

        pub fn grab_focus(&self) -> bool {
            self.call::<_, bool>("org.a11y.atspi.Component", "GrabFocus", &()).unwrap_or(false)
        }

        pub fn action_names(&self) -> Vec<String> {
            let n = self.prop("org.a11y.atspi.Action", "NActions").and_then(|v| i32::try_from(v).ok()).unwrap_or(0);
            (0..n.clamp(0, 8)).map(|i| self.call::<_, String>("org.a11y.atspi.Action", "GetName", &(i,)).unwrap_or_default()).collect()
        }

        pub fn key_binding(&self, i: i32) -> String {
            self.call::<_, String>("org.a11y.atspi.Action", "GetKeyBinding", &(i,)).unwrap_or_default()
        }

        pub fn do_action(&self, i: i32) -> bool {
            self.call::<_, bool>("org.a11y.atspi.Action", "DoAction", &(i,)).unwrap_or(false)
        }

        pub fn text(&self) -> Option<String> {
            self.call::<_, String>("org.a11y.atspi.Text", "GetText", &(0i32, -1i32))
        }

        pub fn set_text(&self, t: &str) -> bool {
            self.call::<_, bool>("org.a11y.atspi.EditableText", "SetTextContents", &(t,)).unwrap_or(false)
        }

        pub fn current_value(&self) -> Option<f64> {
            self.prop("org.a11y.atspi.Value", "CurrentValue").and_then(|v| f64::try_from(v).ok())
        }

        /// The process behind an app on the bus.
        pub fn pid(&self) -> u32 {
            static PIDS: Mutex<Option<HashMap<String, u32>>> = Mutex::new(None);
            if let Ok(g) = PIDS.lock() {
                if let Some(p) = g.as_ref().and_then(|m| m.get(&self.bus)) {
                    return *p;
                }
            }
            let Some(c) = conn() else { return 0 };
            let pid = c
                .call_method(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus"), "GetConnectionUnixProcessID", &(self.bus.as_str(),))
                .ok()
                .and_then(|m| m.body().deserialize::<u32>().ok())
                .unwrap_or(0);
            if let Ok(mut g) = PIDS.lock() {
                g.get_or_insert_with(HashMap::new).insert(self.bus.clone(), pid);
            }
            pid
        }
    }

    pub const STATE_ACTIVE: u64 = 1 << 1;
    pub const STATE_CHECKED: u64 = 1 << 4;
    pub const STATE_EDITABLE: u64 = 1 << 7;
    pub const STATE_ENABLED: u64 = 1 << 8;
    pub const STATE_FOCUSED: u64 = 1 << 12;
    pub const STATE_PRESSED: u64 = 1 << 20;
    pub const STATE_SELECTED: u64 = 1 << 23;
    pub const STATE_SENSITIVE: u64 = 1 << 24;
    pub const STATE_SHOWING: u64 = 1 << 25;
    pub const STATE_VISIBLE: u64 = 1 << 30;

    /// The top-level frame of the app with this process that best matches `title`.
    pub fn frame_of(pid: u32, title: &str) -> Option<Acc> {
        let apps: Vec<Acc> = root().children().into_iter().filter(|a| a.pid() == pid).collect();
        let frames: Vec<Acc> = apps.iter().flat_map(|a| a.children()).collect();
        let t = title.trim();
        if !t.is_empty() {
            if let Some(f) = frames.iter().find(|f| f.name().trim() == t) {
                return Some(f.clone());
            }
        }
        frames.iter().find(|f| f.states() & STATE_ACTIVE != 0).or(frames.first()).cloned()
    }
}
