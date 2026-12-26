// The overlay (whole screen, see-through, clicks pass through) with the cursors and Remy's replies,
// and the tray icon. It never takes focus, so the app you are working in stays in front.
// Everything else on screen is Remy's notch (notch.rs).
use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition};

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
        // On Linux a window can only be made click-through once it has been shown (asking earlier
        // stops the whole app), so that waits for show_overlay.
        if !cfg!(target_os = "linux") {
            let _ = ov.set_ignore_cursor_events(true);
        }
        // Shown once setup is finished (hover::apply_ready).
        let _ = ov.hide();
    }
}

/// Shows the cursors' see-through window; clicks go through it.
pub fn show_overlay(app: &AppHandle) {
    if let Some(ov) = app.get_webview_window("overlay") {
        let _ = ov.show();
        let _ = ov.set_ignore_cursor_events(true);
    }
}

/// Ready to type a request (Ctrl+Alt+Space, the tray): the app opens with the Ask box selected.
pub fn show_typebox(app: &AppHandle) {
    crate::hover::reveal(app);
}

/// Opens the Agents window (saved agents, schedules and the notes about the person).
pub fn show_agents(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("agents") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        let _ = w.emit("agents-open", ());
    }
}

pub fn tray(app: &AppHandle) -> tauri::Result<()> {
    let quit = MenuItem::with_id(app, "quit", "Quit Tandem", true, None::<&str>)?;
    // The key you hold to talk has another name on each system.
    let key = if cfg!(target_os = "macos") { "Command" } else if cfg!(target_os = "linux") { "Super" } else { "Windows" };
    let hint = MenuItem::with_id(
        app,
        "hint",
        format!("Say \"Remy\" or hold the {key} key"),
        false,
        None::<&str>,
    )?;
    let typing = MenuItem::with_id(app, "type", "Type a request   Ctrl+Alt+Space", true, None::<&str>)?;
    let agents = MenuItem::with_id(app, "agents", "Agents and about you", true, None::<&str>)?;
    let console = MenuItem::with_id(app, "console", "Open Tandem", true, None::<&str>)?;
    let pause = MenuItem::with_id(app, "pause_listen", "Pause listening", true, None::<&str>)?;
    let resume = MenuItem::with_id(app, "resume_listen", "Resume listening", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&hint, &console, &typing, &pause, &resume, &agents, &quit])?;
    let mut tray = TrayIconBuilder::with_id("tandem")
        .tooltip(format!("Tandem: say \"Remy\" and your request, hold the {key} key and talk, or press Ctrl+Alt+Space to type"))
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "quit" => app.exit(0),
            "type" => show_typebox(app),
            "agents" if cfg!(feature = "admin") => show_agents(app),
            "agents" => crate::hover::show_console(app, Some("agents")),
            "console" => crate::hover::show_console(app, None),
            "pause_listen" => crate::ears::set_paused(app, true),
            "resume_listen" => crate::ears::set_paused(app, false),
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
        // A Mac gives the mouse and the controls in points already, not in screen pixels.
        if cfg!(target_os = "macos") {
            return (f64::from(x) - f64::from(o.x) / s, f64::from(y) - f64::from(o.y) / s);
        }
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
/// A soft click: a spoken command was understood. Off with "click_sound": false.
pub fn tick(app: &AppHandle, on: bool) {
    if on {
        let _ = app.emit_to("overlay", "tick", ());
    }
}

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

/// Called before every mouse click, drag or scroll an agent makes: if Tandem's own notch (or the admin
/// app's command bar) covers that point, it makes way first, so the click reaches the app behind it.
pub fn make_way(x: i32, y: i32) {
    crate::hover::uncover(x, y);
}

/// What Tandem is doing now: the notch shows it, and replies are written next to your cursor.
pub fn pill(app: &AppHandle, state: &'static str, text: impl Into<String>, count: usize) {
    // Nothing from Tandem shows before setup is finished.
    if !crate::hover::ready() {
        return;
    }
    // The moment you start talking, Tandem stops talking.
    if state == "listening" {
        crate::speak::stop();
    }
    let p = Pill {
        state,
        text: text.into(),
        count,
    };
    // Remy's notch (the admin app: its console, command bar and review card) shows this.
    crate::hover::pill(app, state, &p.text);
    // Only Tandem's replies are written next to your cursor, never your own spoken words, so
    // you never have to look up at the notch.
    if matches!(state, "agents" | "done" | "error")
        && p.text != "Listening…"
        && p.text != "Working…"
    {
        say(app, state, &p.text);
    }
    // A question also goes to your phone, if Telegram is set up; reply yes or no there.
    if state == "ask" {
        crate::telegram::notify(&format!("Tandem asks: {} (reply yes or no)", p.text));
    }
    // The overlay listens too, so the cursor can pulse while you talk.
    let _ = app.emit_to("overlay", "pill", p);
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

/// One agent has finished: its cursor fades away now instead of staying on screen.
pub fn agent_gone(app: &AppHandle, id: usize) {
    let _ = app.emit_to("overlay", "cursor_gone", serde_json::json!({ "id": id }));
}

pub fn clear_agents(app: &AppHandle) {
    let _ = app.emit_to("overlay", "clear", ());
}
