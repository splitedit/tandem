//! One-click Chrome setup. Chrome only lets another app work inside your own Chrome profile when you
//! switch on "remote debugging" yourself at chrome://inspect/#remote-debugging and click Allow on
//! Chrome's prompt; no app may switch it on for you. So on first launch Tandem opens that page, flies
//! its cursor to the switch, says what to do, and checks every second and a half whether Chrome lets
//! it in. The moment it does, it says "Chrome is connected" and stops asking. If the person skips it,
//! Tandem asks again (at most once a day) only when a Chrome job had to fall back to the slower
//! screenshot method.
use crate::input;
use crate::state::Shared;
use crate::ui::{self, AgentCursor};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::AppHandle;

static RUNNING: AtomicBool = AtomicBool::new(false);

fn file() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("Tandem").join("chrome_setup.json"))
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// (connected before, last time it asked)
fn state() -> (bool, u64) {
    let v: serde_json::Value = file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    (v.get("done").and_then(|x| x.as_bool()).unwrap_or(false), v.get("asked").and_then(|x| x.as_u64()).unwrap_or(0))
}

fn set_state(done: bool, asked: u64) {
    if let Some(p) = file() {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(p, serde_json::json!({ "done": done, "asked": asked }).to_string());
    }
}

/// Can Tandem work inside the person's Chrome right now? (Connecting also makes Chrome show its own
/// Allow prompt the first time.)
fn connected() -> bool {
    if !crate::tools::browser_ready() {
        return false;
    }
    // The same read the browser driver starts with: it only works when Chrome lets Tandem in.
    let mut a = crate::tools::args(&["--session", "tandem_probe"]);
    a.extend(crate::chrome_debug::target_args());
    a.extend(crate::tools::args(&["snapshot", "-i"]));
    crate::tools::browser(&a, None, Duration::from_secs(6)).is_ok()
}

fn chrome_installed() -> bool {
    crate::apps::find("google chrome").or_else(|| crate::apps::find("chrome")).is_some()
}

/// On launch: once Tandem is up, the setup runs if Chrome is installed and not connected yet.
pub fn start(app: AppHandle, shared: Arc<Shared>) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(10));
        // Asked only after setup is finished (setup has its own "Make Chrome fast" step).
        while !crate::hover::ready() {
            std::thread::sleep(Duration::from_secs(5));
        }
        let (done, asked) = state();
        if crate::chrome_debug::on() || done || asked > 0 || !chrome_installed() {
            return;
        }
        // Wait for a quiet moment: never in the middle of a job.
        for _ in 0..60 {
            if !shared.busy.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_secs(5));
        }
        if connected() {
            set_state(true, now_secs());
            return;
        }
        run(&app);
    });
}

/// A Chrome job just fell back to screenshots: ask again, at most once a day.
/// "Set it up" / "Redo setup" in the app: run the Chrome setup now, whatever was decided before.
pub fn setup_now(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        if !connected() {
            run(&app);
        } else {
            set_state(true, now_secs());
            ui::pill(&app, "done", "Chrome is already connected. Clicks in Chrome are fast.", 0);
        }
    });
}

pub fn nudge(app: &AppHandle) {
    // The debugging Chrome needs no switch: Tandem starts it itself.
    if crate::chrome_debug::on() {
        return;
    }
    let (done, asked) = state();
    if now_secs().saturating_sub(asked) < 24 * 3600 && asked > 0 && !done {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        if !connected() {
            run(&app);
        }
    });
}

fn run(app: &AppHandle) {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    set_state(false, now_secs());
    // Started from the setup screens, Remy's pointer still needs to show on Chrome's page.
    let overlay = tauri::Manager::get_webview_window(app, "overlay");
    if overlay.is_some() {
        ui::show_overlay(app);
    }
    let hide_after = !crate::hover::ready();
    let _ = crate::shell::open("chrome.exe", "chrome://inspect/#remote-debugging");
    ui::pill(app, "done", "Turn on the switch on this Chrome page so I can work in Chrome fast. Then click Allow when Chrome asks.", 0);
    crate::live::note("Chrome setup: opened chrome://inspect/#remote-debugging and pointed at the switch");
    let started = Instant::now();
    let mut pointed = false;
    while started.elapsed() < Duration::from_secs(180) {
        std::thread::sleep(Duration::from_millis(1500));
        if !pointed {
            pointed = point_at_switch(app);
        }
        if connected() {
            set_state(true, now_secs());
            ui::pill(app, "done", "Chrome is connected. Clicks in Chrome are fast now.", 0);
            crate::live::note("Chrome setup: connected");
            crate::metrics::write("chrome_setup", serde_json::json!({ "connected": true, "secs": started.elapsed().as_secs() }));
            RUNNING.store(false, Ordering::SeqCst);
            if hide_after && !crate::hover::ready() {
                if let Some(o) = &overlay {
                    let _ = o.hide();
                }
            }
            return;
        }
    }
    crate::live::note("Chrome setup: not switched on, Chrome jobs use the screenshot method for now");
    crate::metrics::write("chrome_setup", serde_json::json!({ "connected": false }));
    RUNNING.store(false, Ordering::SeqCst);
    if hide_after && !crate::hover::ready() {
        if let Some(o) = &overlay {
            let _ = o.hide();
        }
    }
}

/// Flies Tandem's cursor to the remote debugging switch on the page. True once it is shown.
fn point_at_switch(app: &AppHandle) -> bool {
    let Some(w) = input::windows().into_iter().find(|w| w.title.to_lowercase().contains("inspect") && input::is_browser_title(&w.title)) else {
        return false;
    };
    let Ok(uia) = crate::uia::Uia::new() else { return false };
    let Ok(s) = uia.snapshot(w.hwnd) else { return false };
    let hit = s.nodes.iter().find(|n| {
        let t = n.name.to_lowercase();
        matches!(n.role.as_str(), "CheckBox" | "Button" | "RadioButton" | "Custom")
            && (t.contains("remote debugging") || t.contains("allow remote") || t.contains("discover"))
    });
    let Some(n) = hit else { return false };
    let (cx, cy) = n.center();
    let (x, y) = ui::to_overlay(app, cx, cy);
    ui::agent_cursor(
        app,
        AgentCursor { id: 90, name: "Tandem".into(), color: ui::COLORS[0].into(), x, y, label: "Turn this on".into() },
    );
    true
}
