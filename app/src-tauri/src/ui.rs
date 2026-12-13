// The two windows: the overlay (whole screen, see-through, clicks pass through) and the pill
// (top centre). Neither ever takes focus, so the app you are working in stays in front.
use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize};

pub const PILL_W: f64 = 420.0;
pub const PILL_H: f64 = 96.0;
pub const TYPE_W: f64 = 560.0;
pub const TYPE_H: f64 = 76.0;

/// The colours agents get, in order.
pub const COLORS: [&str; 6] = [
    "#3b82f6", "#a855f7", "#f97316", "#22c55e", "#ec4899", "#eab308",
];

pub fn place_windows(app: &AppHandle) {
    if let Some(ov) = app.get_webview_window("overlay") {
        if let Ok(Some(m)) = ov.primary_monitor() {
            let _ = ov.set_position(*m.position());
            let _ = ov.set_size(*m.size());
        }
        let _ = ov.set_focusable(false);
        let _ = ov.set_ignore_cursor_events(true);
        let _ = ov.show();
    }
    if let Some(pill) = app.get_webview_window("pill") {
        let _ = pill.set_focusable(false);
        let _ = pill.set_ignore_cursor_events(true);
        if let Ok(Some(m)) = pill.primary_monitor() {
            let s = m.scale_factor();
            let w = (PILL_W * s) as u32;
            let h = (PILL_H * s) as u32;
            let x = m.position().x + ((m.size().width.saturating_sub(w)) / 2) as i32;
            let y = m.position().y + (10.0 * s) as i32;
            let _ = pill.set_size(PhysicalSize::new(w, h));
            let _ = pill.set_position(PhysicalPosition::new(x, y));
        }
        let _ = pill.hide();
    }
    if let Some(t) = app.get_webview_window("typebox") {
        let _ = t.hide();
    }
}

/// Opens the type box (a bar near the top of the screen) so a request can be typed instead of
/// said. The one window that takes focus, because it has to receive the keys you type.
pub fn show_typebox(app: &AppHandle) {
    let Some(w) = app.get_webview_window("typebox") else {
        return;
    };
    if let Ok(Some(m)) = w.primary_monitor() {
        let s = m.scale_factor();
        let tw = (TYPE_W * s) as u32;
        let th = (TYPE_H * s) as u32;
        let x = m.position().x + ((m.size().width.saturating_sub(tw)) / 2) as i32;
        let y = m.position().y + (f64::from(m.size().height) * 0.2) as i32;
        let _ = w.set_size(PhysicalSize::new(tw, th));
        let _ = w.set_position(PhysicalPosition::new(x, y));
    }
    let _ = w.set_focusable(true);
    let _ = w.show();
    // Windows only lets the app that got the last key take focus: take it properly, then ask.
    #[cfg(windows)]
    if let Ok(h) = w.hwnd() {
        let _ = crate::input::bring_to_front(h.0 as isize);
    }
    let _ = w.set_focus();
    let _ = app.emit("typebox-open", ());
}

pub fn hide_typebox(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("typebox") {
        let _ = w.hide();
    }
}

pub fn typebox_visible(app: &AppHandle) -> bool {
    app.get_webview_window("typebox")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false)
}

pub fn tray(app: &AppHandle) -> tauri::Result<()> {
    let quit = MenuItem::with_id(app, "quit", "Quit Tandem", true, None::<&str>)?;
    let hint = MenuItem::with_id(
        app,
        "hint",
        "Hold the Windows key and talk",
        false,
        None::<&str>,
    )?;
    let typing = MenuItem::with_id(app, "type", "Type a request   Ctrl+Alt+Space", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&hint, &typing, &quit])?;
    let mut tray = TrayIconBuilder::with_id("tandem")
        .tooltip("Tandem: hold the Windows key and talk, or press Ctrl+Alt+Space to type")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "quit" => app.exit(0),
            "type" => show_typebox(app),
            _ => {}
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

/// Turns a point in physical screen pixels into CSS pixels inside the overlay.
pub fn to_overlay(app: &AppHandle, x: i32, y: i32) -> (f64, f64) {
    if let Some(ov) = app.get_webview_window("overlay") {
        let s = ov.scale_factor().unwrap_or(1.0);
        let o = ov.outer_position().unwrap_or(PhysicalPosition::new(0, 0));
        return (f64::from(x - o.x) / s, f64::from(y - o.y) / s);
    }
    (f64::from(x), f64::from(y))
}

#[derive(Clone, Serialize)]
struct Buddy {
    x: f64,
    y: f64,
}

/// The buddy cursor: always beside your mouse.
pub fn follow_mouse(app: AppHandle) {
    std::thread::spawn(move || {
        let mut last = (i32::MIN, i32::MIN);
        loop {
            if let Some((x, y)) = crate::input::cursor_pos() {
                if (x, y) != last {
                    last = (x, y);
                    let (cx, cy) = to_overlay(&app, x, y);
                    let _ = app.emit_to("overlay", "buddy", Buddy { x: cx, y: cy });
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
    });
}

#[derive(Clone, Serialize, Default)]
pub struct Pill {
    /// idle | listening | thinking | agents | ask | done | error
    pub state: &'static str,
    pub text: String,
    pub count: usize,
}

#[derive(Clone, Serialize)]
struct Say {
    state: &'static str,
    text: String,
}

/// Shows text in the bubble that rides along with your cursor, typed out live.
pub fn say(app: &AppHandle, state: &'static str, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    let _ = app.emit_to(
        "overlay",
        "say",
        Say {
            state,
            text: text.to_string(),
        },
    );
}

pub fn pill(app: &AppHandle, state: &'static str, text: impl Into<String>, count: usize) {
    // The moment you start talking, Tandem stops talking.
    if state == "listening" {
        crate::speak::stop();
    }
    let p = Pill {
        state,
        text: text.into(),
        count,
    };
    // Only Tandem's replies are written next to your cursor, never your own spoken words, so
    // you never have to look up at the pill. Done lives only there; the pill keeps listening
    // (with its bars), agents (with Stop), questions and errors.
    if matches!(state, "agents" | "done" | "error")
        && p.text != "Listening…"
        && p.text != "Working…"
    {
        say(app, state, &p.text);
    }
    let bubble_only = matches!(state, "thinking" | "done");
    if let Some(w) = app.get_webview_window("pill") {
        // The pill sits at the top of the screen, over toolbars and colour palettes. Only a
        // question (Yes/No) needs clicks; the rest of the time clicks must pass straight through
        // to the app underneath, or the agent clicks the pill instead of the control. Esc stops.
        let _ = w.set_ignore_cursor_events(state != "ask");
        if state == "idle" || bubble_only {
            let _ = w.hide();
        } else {
            let _ = w.show();
        }
    }
    if !bubble_only {
        let _ = app.emit_to("pill", "pill", p.clone());
    }
    // The overlay listens too, so the cursor can pulse while you talk.
    let _ = app.emit_to("overlay", "pill", p);
}

pub fn level(app: &AppHandle, v: f32) {
    let _ = app.emit_to("pill", "level", v);
}

#[derive(Clone, Serialize)]
pub struct AgentCursor {
    pub id: usize,
    pub name: String,
    pub color: String,
    pub x: f64,
    pub y: f64,
    pub label: String,
}

#[derive(Clone, Serialize)]
pub struct AgentWindow {
    pub id: usize,
    pub name: String,
    pub color: String,
    pub app: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// working | waiting | done | failed
    pub status: String,
}

pub fn agent_cursor(app: &AppHandle, c: AgentCursor) {
    let _ = app.emit_to("overlay", "cursor", c);
}

pub fn agent_window(app: &AppHandle, w: AgentWindow) {
    let _ = app.emit_to("overlay", "agentwin", w);
}

pub fn clear_agents(app: &AppHandle) {
    let _ = app.emit_to("overlay", "clear", ());
}
