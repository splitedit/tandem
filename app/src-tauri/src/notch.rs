//! Remy's notch: the one place Tandem shows itself after setup (the public app). A see-through window
//! at the top centre of the screen holds the page (ui/notch.html); only the notch itself takes the
//! mouse, clicks anywhere else in the window go straight to the app behind it.
//!
//! Windows, Linux and Macs without a notch get a drawn one. On a Mac with a camera notch the page is
//! told its real size and wraps around it, so there is never a second one.
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, LogicalSize, Manager, WebviewWindow};

/// The window's size (logical pixels): the open app, its shadow and the "zzz" beside the notch.
const W: f64 = 900.0;
const H: f64 = 800.0;

/// Where the window is. `x`, `y` are in the units the mouse position uses (`input::cursor_pos`):
/// real pixels on Windows and Linux, points on a Mac. `k` turns those units into page pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Place {
    x: f64,
    y: f64,
    k: f64,
    w: f64,
    h: f64,
    /// The Mac's own notch, 0 when there is none.
    hww: f64,
    hwh: f64,
}

static PLACE: Mutex<Option<Place>> = Mutex::new(None);
/// The part of the page that takes the mouse: x, y, width, height in page pixels.
static ZONE: Mutex<[f64; 4]> = Mutex::new([0.0; 4]);
static OPEN: AtomicBool = AtomicBool::new(false);
static SHOWN: AtomicBool = AtomicBool::new(false);
static WATCHING: AtomicBool = AtomicBool::new(false);
/// After an agent clicked under the notch, the mouse left there doesn't count as resting on it.
static IGNORE_HOVER: AtomicBool = AtomicBool::new(false);
/// Until when (ms since start) clicks pass through the notch too.
static PASS_UNTIL: AtomicI64 = AtomicI64::new(0);
/// The window that was in front before the app took the keyboard, to give it back.
static BEFORE: AtomicIsize = AtomicIsize::new(0);

fn ms() -> i64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as i64
}

fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("widget")
}

fn send(app: &AppHandle, kind: &str, payload: Value) {
    crate::hover::to_notch(app, kind, payload);
}

/// The screen the notch belongs on: the Mac's own notch if it has one, else the main screen.
fn target(app: &AppHandle) -> Option<Place> {
    #[cfg(target_os = "macos")]
    if let Some(n) = mac::notch(app) {
        return Some(Place { x: n.x + (n.width - W.min(n.width)) / 2.0, y: n.y, k: 1.0, w: W.min(n.width), h: H.min(n.height), hww: n.hww, hwh: n.hwh });
    }
    let m = app.primary_monitor().ok().flatten()?;
    let s = m.scale_factor();
    let (mx, my) = (f64::from(m.position().x), f64::from(m.position().y));
    let (mw, mh) = (f64::from(m.size().width) / s, f64::from(m.size().height) / s);
    let (w, h) = (W.min(mw), H.min(mh));
    // A Mac counts the mouse in points, the others in real pixels.
    let k = if cfg!(target_os = "macos") { 1.0 } else { s };
    let (ox, oy) = if cfg!(target_os = "macos") { (mx / s, my / s) } else { (mx, my) };
    Some(Place { x: ox + (mw - w) / 2.0 * k, y: oy, k, w, h, hww: 0.0, hwh: 0.0 })
}

/// How far down the open app may reach: to the taskbar.
fn max_height(app: &AppHandle, p: &Place) -> f64 {
    let area = app.primary_monitor().ok().flatten().map(|m| {
        let a = m.work_area();
        (f64::from(a.position.y - m.position().y) + f64::from(a.size.height)) / m.scale_factor()
    });
    area.filter(|h| *h > 200.0 && p.hww == 0.0).unwrap_or(p.h).min(p.h)
}

fn place_json(app: &AppHandle, p: &Place) -> Value {
    json!({ "w": p.w, "h": p.h, "max": max_height(app, p), "hww": p.hww, "hwh": p.hwh })
}

/// Puts the window at the top centre of its screen. Does nothing when it is already there.
fn put(app: &AppHandle, force: bool) {
    let (Some(w), Some(p)) = (window(app), target(app)) else { return };
    let same = PLACE.lock().map(|g| *g == Some(p)).unwrap_or(false);
    if same && !force {
        return;
    }
    if let Ok(mut g) = PLACE.lock() {
        *g = Some(p);
    }
    let _ = w.set_size(LogicalSize::new(p.w, p.h));
    if cfg!(target_os = "macos") {
        let _ = w.set_position(tauri::LogicalPosition::new(p.x, p.y));
    } else {
        let _ = w.set_position(tauri::PhysicalPosition::new(p.x.round() as i32, p.y.round() as i32));
        // Moving to a screen with another zoom level can change the size: set it once more.
        let _ = w.set_size(LogicalSize::new(p.w, p.h));
    }
    send(app, "place", place_json(app, &p));
}

/// Shows the notch (setup is finished) or hides it (signed out).
pub fn show(app: &AppHandle, on: bool) {
    let Some(w) = window(app) else { return };
    SHOWN.store(on, Ordering::SeqCst);
    if !on {
        let _ = w.hide();
        return;
    }
    put(app, true);
    let _ = w.show();
    // After showing it: on Linux a window that was never shown can't be made click-through.
    let _ = w.set_ignore_cursor_events(true);
    #[cfg(target_os = "macos")]
    mac::raise(app);
    put(app, true);
    if !WATCHING.swap(true, Ordering::SeqCst) {
        let app = app.clone();
        std::thread::spawn(move || watch(&app));
    }
}

/// Follows the mouse: the window takes clicks only while the mouse is on the notch.
fn watch(app: &AppHandle) {
    let mut over = false;
    let mut tucked = false;
    let mut last_place = Instant::now();
    let mut last_front = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(if SHOWN.load(Ordering::SeqCst) { 20 } else { 250 }));
        if !SHOWN.load(Ordering::SeqCst) {
            over = false;
            continue;
        }
        let inside = crate::input::cursor_pos().map(|(x, y)| in_zone(x, y)).unwrap_or(false);
        if !inside {
            IGNORE_HOVER.store(false, Ordering::SeqCst);
        }
        let now = inside && !IGNORE_HOVER.load(Ordering::SeqCst) && ms() >= PASS_UNTIL.load(Ordering::SeqCst);
        if now != over {
            over = now;
            if let Some(w) = window(app) {
                let _ = w.set_ignore_cursor_events(!over);
            }
            if over && !OPEN.load(Ordering::SeqCst) {
                remember_front();
            }
            send(app, "hover", json!({ "over": over }));
        }
        if last_place.elapsed() > Duration::from_secs(2) {
            last_place = Instant::now();
            put(app, false);
        }
        if cfg!(windows) && last_front.elapsed() > Duration::from_millis(700) {
            last_front = Instant::now();
            let full = full_screen_app(app);
            if full != tucked {
                tucked = full;
                send(app, "tuck", json!({ "on": full }));
            }
        }
    }
}

fn in_zone(x: i32, y: i32) -> bool {
    let Some(p) = PLACE.lock().ok().and_then(|g| *g) else { return false };
    let z = ZONE.lock().map(|g| *g).unwrap_or([0.0; 4]);
    hit(&p, &z, f64::from(x), f64::from(y))
}

fn hit(p: &Place, z: &[f64; 4], x: f64, y: f64) -> bool {
    let (px, py) = ((x - p.x) / p.k, (y - p.y) / p.k);
    // The very top row of the screen counts too (the mouse stops there).
    z[2] > 0.0 && px >= z[0] && px < z[0] + z[2] && py >= z[1] - 1.0 && py < z[1] + z[3]
}

/// A video or a game fills the whole screen: exactly the screen's rectangle (a maximised window is a
/// little larger or stops at the taskbar), and not the desktop itself.
fn full_screen_app(app: &AppHandle) -> bool {
    let h = crate::input::foreground();
    if h == 0 || crate::input::is_own(h) {
        return false;
    }
    let (Some(i), Some(m)) = (crate::input::info(h), app.primary_monitor().ok().flatten()) else { return false };
    let same = i.x == m.position().x && i.y == m.position().y && i.w == m.size().width as i32 && i.h == m.size().height as i32;
    same && !matches!(crate::input::class_of(h).as_str(), "Progman" | "WorkerW" | "XamlExplorerHostIslandWindow")
}

fn remember_front() {
    let h = crate::input::foreground();
    if h != 0 && !crate::input::is_own(h) {
        BEFORE.store(h, Ordering::SeqCst);
    }
}

/// Gives the keyboard back to the app you were in (before a job starts, and when the app closes).
pub fn give_back() {
    let h = BEFORE.load(Ordering::SeqCst);
    if h != 0 && crate::input::is_own(crate::input::foreground()) {
        let _ = crate::input::bring_to_front(h);
    }
}

/// The app is open and has the keyboard (Esc then closes it instead of stopping the agents).
pub fn has_keyboard(app: &AppHandle) -> bool {
    OPEN.load(Ordering::SeqCst) && window(app).and_then(|w| w.is_focused().ok()).unwrap_or(false)
}

/// Opens the app from the tray, a shortcut or by starting Tandem again; `typing` is ready for a request.
pub fn open(app: &AppHandle, tab: Option<&str>, typing: bool) {
    let Some(w) = window(app) else { return };
    remember_front();
    let _ = w.show();
    send(app, "open", json!({ "tab": tab, "typing": typing }));
    // Windows only lets the app that got the last key take the keyboard: take it properly, then ask.
    #[cfg(windows)]
    if let Ok(h) = w.hwnd() {
        let _ = crate::input::bring_to_front(h.0 as isize);
    }
    let _ = w.set_focus();
}

/// An agent is about to click at this point: if the notch is there, it steps aside and lets it through.
pub fn make_way(app: &AppHandle, x: i32, y: i32) {
    if !SHOWN.load(Ordering::SeqCst) || !in_zone(x, y) {
        return;
    }
    IGNORE_HOVER.store(true, Ordering::SeqCst);
    PASS_UNTIL.store(ms() + 900, Ordering::SeqCst);
    if let Some(w) = window(app) {
        let _ = w.set_ignore_cursor_events(true);
    }
    send(app, "make_way", json!({}));
    std::thread::sleep(Duration::from_millis(60));
}

/// What the page tells us: the part that takes the mouse, and whether the app is open.
pub fn from_page(app: &AppHandle, data: &Value) -> Value {
    if data["ready"] == true {
        return target(app).map(|p| place_json(app, &p)).unwrap_or(Value::Null);
    }
    if let Some(z) = data["zone"].as_array().filter(|z| z.len() == 4) {
        let mut v = [0.0; 4];
        for (i, n) in z.iter().enumerate() {
            v[i] = n.as_f64().unwrap_or(0.0).clamp(0.0, 4000.0);
        }
        if let Ok(mut g) = ZONE.lock() {
            *g = v;
        }
    }
    let open = data["open"] == true;
    if OPEN.swap(open, Ordering::SeqCst) && !open {
        std::thread::spawn(give_back);
    }
    json!({})
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSScreen, NSWindow, NSWindowCollectionBehavior};
    use objc2_foundation::{NSObjectProtocol, NSPoint, NSRect, NSSize};
    use tauri::{AppHandle, Manager};

    pub struct Screen {
        /// The screen with the notch, in points from the top left of the main screen.
        pub x: f64,
        pub y: f64,
        pub width: f64,
        pub height: f64,
        pub hww: f64,
        pub hwh: f64,
    }

    /// Runs on the main thread (AppKit asks for it) and waits for the answer.
    fn on_main<T: Send + 'static>(app: &AppHandle, f: impl FnOnce(MainThreadMarker) -> T + Send + 'static) -> Option<T> {
        if let Some(m) = MainThreadMarker::new() {
            return Some(f(m));
        }
        let (tx, rx) = std::sync::mpsc::channel();
        app.run_on_main_thread(move || {
            if let Some(m) = MainThreadMarker::new() {
                let _ = tx.send(f(m));
            }
        })
        .ok()?;
        rx.recv_timeout(std::time::Duration::from_secs(2)).ok()
    }

    /// The first screen with a camera notch (built-in displays since 2021), and the notch's size: the
    /// space macOS leaves between the two halves of the menu bar.
    pub fn notch(app: &AppHandle) -> Option<Screen> {
        on_main(app, |m| {
            let screens = NSScreen::screens(m);
            let main_h = screens.iter().next()?.frame().size.height;
            for s in screens.iter() {
                // Only macOS 12 and later can say where the notch is.
                if !s.respondsToSelector(objc2::sel!(auxiliaryTopLeftArea)) {
                    return None;
                }
                let top = s.safeAreaInsets().top;
                let (l, r) = (s.auxiliaryTopLeftArea(), s.auxiliaryTopRightArea());
                let f = s.frame();
                let none = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0));
                if top > 0.0 && l != none && r != none {
                    let hww = f.size.width - l.size.width - r.size.width;
                    if hww > 60.0 && hww < f.size.width / 2.0 {
                        return Some(Screen { x: f.origin.x, y: main_h - (f.origin.y + f.size.height), width: f.size.width, height: f.size.height, hww, hwh: top });
                    }
                }
            }
            None
        })
        .flatten()
    }

    /// Above the menu bar (the notch is in it), on every Space and over full-screen apps.
    pub fn raise(app: &AppHandle) {
        let a = app.clone();
        let _ = on_main(app, move |_| {
            let Some(p) = a.get_webview_window("widget").and_then(|w| w.ns_window().ok()) else { return };
            // SAFETY: Tauri gives the window's own NSWindow, and this runs on the main thread.
            let w: &NSWindow = unsafe { &*p.cast::<NSWindow>() };
            w.setLevel(27);
            w.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::Stationary | NSWindowCollectionBehavior::FullScreenAuxiliary,
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_notch_takes_the_mouse() {
        // A 1920 x 1080 screen at 150%: the page is 900 wide, the notch 128 x 50 in its middle.
        let p = Place { x: (1280.0 - 900.0) / 2.0 * 1.5, y: 0.0, k: 1.5, w: 900.0, h: 720.0, hww: 0.0, hwh: 0.0 };
        let z = [386.0, 0.0, 128.0, 50.0];
        assert!(hit(&p, &z, 960.0, 0.0));
        assert!(hit(&p, &z, 960.0, 74.0));
        assert!(!hit(&p, &z, 960.0, 76.0));
        assert!(!hit(&p, &z, 700.0, 10.0));
        assert!(!hit(&p, &[0.0; 4], 960.0, 10.0));
    }

    #[test]
    fn a_mac_counts_in_points() {
        // A 1512 x 982 point MacBook screen with a 185 point notch, ears included in the zone.
        let p = Place { x: 306.0, y: 0.0, k: 1.0, w: 900.0, h: 800.0, hww: 185.0, hwh: 32.0 };
        let z = [450.0 - 126.5, 0.0, 253.0, 32.0];
        assert!(hit(&p, &z, 756.0, 20.0));
        assert!(!hit(&p, &z, 756.0, 40.0));
        assert!(!hit(&p, &z, 600.0, 10.0));
    }
}
