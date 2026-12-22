// Tandem (working name): hold the Windows key, say what you want, and a crew of agents
// works across your apps, each with its own cursor.
//
// Windows: the always-on overlay (click-through, never focused) draws the buddy cursor that
// follows your mouse plus every agent's cursor and "working" bar; the pill at the bottom of the
// screen shows listening / thinking / agents and holds Stop.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod teach;
mod agents;
mod apps;
mod auth;
mod bench;
mod brain;
mod cleanup;
mod config;
mod flow;
mod guard;
mod hover;
mod privacy;
mod plans;
mod decide;
mod bridge;
mod talk;
mod workflows;
mod hotkey;
mod input;
mod learn;
mod live;
mod macros;
mod quick;
mod replay;
mod chrome_setup;
mod chrome_debug;
mod vocab;
mod metrics;
mod record;
mod screen;
mod server;
mod speak;
mod state;
mod tools;
mod desk;
mod direct;
mod draft;
mod ears;
mod shell;
mod fast;
mod vault;
mod webdrv;
mod sched;
mod telegram;
mod ui;
mod uia;
mod voice;
mod web;
#[cfg(target_os = "macos")]
mod mac_sys;
#[cfg(target_os = "linux")]
mod linux_sys;

use std::sync::Arc;

#[tauri::command]
fn stop_all(app: tauri::AppHandle, shared: tauri::State<'_, Arc<state::Shared>>) {
    flow::stop_all(&app, &shared);
}

#[tauri::command]
fn answer(yes: bool, shared: tauri::State<'_, Arc<state::Shared>>) {
    shared.answer(yes);
}

/// The pill measured a question and asks for the height that shows all of it.
#[tauri::command]
fn pill_fit(h: f64, app: tauri::AppHandle) {
    ui::pill_fit(&app, h);
}

/// A request typed into the type box: it goes to the agents exactly like a spoken one.
#[tauri::command]
fn submit_text(text: String, app: tauri::AppHandle, shared: tauri::State<'_, Arc<state::Shared>>) {
    ui::hide_typebox(&app);
    let text = text.trim().to_string();
    if text.is_empty() {
        return;
    }
    let shared = shared.inner().clone();
    // Words typed with digits or capitals inside (n8n, CapCut) are learned for listening.
    vocab::learn_typed(&text);
    std::thread::spawn(move || {
        // Let the type box disappear first, so it is not in the screenshot the planner looks at.
        std::thread::sleep(std::time::Duration::from_millis(180));
        flow::job_text(&app, &shared, text);
    });
}

/// The Agents window: saved agents, schedules, the daily limit and the notes about the person.
#[tauri::command]
fn agents_get() -> serde_json::Value {
    sched::snapshot()
}

#[tauri::command]
fn agents_save(data: serde_json::Value) -> Result<serde_json::Value, String> {
    sched::save_from_window(data)?;
    Ok(sched::snapshot())
}

/// "Run now" in the Agents window.
#[tauri::command]
fn agent_run_now(id: u64, app: tauri::AppHandle, shared: tauri::State<'_, Arc<state::Shared>>) -> Result<(), String> {
    let a = sched::agent_by_id(id).ok_or("that agent is not saved yet: press Save first")?;
    if shared.busy.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("another job is running; try again when it finishes".into());
    }
    let shared = shared.inner().clone();
    std::thread::spawn(move || {
        sched::run_agent(&app, &shared, a);
    });
    Ok(())
}

#[tauri::command]
fn close_typebox(app: tauri::AppHandle) {
    ui::hide_typebox(&app);
}

/// Tandem was opened again: from the Start menu, or by a tandem:// link (the sign-in page's
/// "Open Tandem"). Shows Tandem's window; a sign-in link is collected straight away.
fn opened(app: &tauri::AppHandle, args: &[String]) {
    for a in args {
        if a.starts_with("tandem://") {
            auth::link_opened(a);
        }
    }
    hover::show_console(app, None);
}

/// Tandem keeps its files where Windows says (%APPDATA%\\Tandem and so on). On a Mac and on Linux
/// those names are pointed at the usual places first: ~/Library/Application Support on a Mac,
/// ~/.config and ~/.local/share on Linux, and the home folder.
#[cfg(not(windows))]
fn unix_folders() {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    let set = |k: &str, v: String| {
        if std::env::var_os(k).is_none() {
            std::env::set_var(k, v);
        }
    };
    if cfg!(target_os = "macos") {
        set("APPDATA", format!("{home}/Library/Application Support"));
        set("LOCALAPPDATA", format!("{home}/Library/Application Support"));
    } else {
        set("APPDATA", std::env::var("XDG_CONFIG_HOME").unwrap_or_else(|_| format!("{home}/.config")));
        set("LOCALAPPDATA", std::env::var("XDG_DATA_HOME").unwrap_or_else(|_| format!("{home}/.local/share")));
    }
    set("USERPROFILE", home);
    set("USERNAME", std::env::var("USER").unwrap_or_default());
}

fn main() {
    #[cfg(not(windows))]
    unix_folders();
    // "Tandem.exe mcp": started by an MCP client (Claude Code, Codex...) to reach the running Tandem's
    // local bridge. It only passes messages along, so the app itself never starts here.
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        bridge::stdio();
        return;
    }
    // Count in real screen pixels everywhere (the mouse, the control positions and the screenshots all
    // agree). Without this, Windows may report some numbers scaled by the display's zoom (125%,
    // 150%) and clicks land a little off. It fails harmlessly if it is already set.
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::HiDpi::{
            SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        };
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let shared = Arc::new(state::Shared::new(config::load()));
    // Ask the server whether it moved to a new domain, and follow it.
    server::follow_moves();
    chrome_debug::init(&shared.cfg);
    let result = tauri::Builder::default()
        // One Tandem at a time: opening it again (or a tandem:// link from the sign-in page) goes to
        // the running one.
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| opened(app, &argv)))
        .plugin(tauri_plugin_deep_link::init())
        .manage(shared.clone())
        // The public app marks its screens so the model, key and app-connection settings stay hidden.
        .on_page_load(|webview, payload| {
            if !cfg!(feature = "admin") && matches!(payload.event(), tauri::webview::PageLoadEvent::Finished) {
                let _ = webview.eval("document.documentElement.dataset.edition='user'");
            }
        })
        .invoke_handler(tauri::generate_handler![stop_all, answer, submit_text, close_typebox, pill_fit, agents_get, agents_save, agent_run_now, hover::control])
        .setup(move |app| {
            {
                use tauri_plugin_deep_link::DeepLinkExt;
                // tandem:// links open this app (the installer registers it too).
                #[cfg(any(windows, target_os = "linux"))]
                let _ = app.deep_link().register_all();
                let h = app.handle().clone();
                app.deep_link().on_open_url(move |e| {
                    let urls: Vec<String> = e.urls().iter().map(|u| u.to_string()).collect();
                    opened(&h, &urls);
                });
            }
            ui::place_windows(app.handle());
            ui::tray(app.handle())?;
            hover::start(app.handle());
            ui::follow_mouse(app.handle().clone());
            apps::refresh_in_background();
            brain::keep_warm(shared.cfg.clone());
            hotkey::start(app.handle().clone(), shared.clone());
            // macOS asks once for what Tandem needs: Accessibility (reading and pressing controls)
            // and Screen Recording (screenshots, window titles). Input Monitoring is asked by the hotkey.
            #[cfg(target_os = "macos")]
            {
                let _ = mac_sys::ax_trusted(true);
                let _ = mac_sys::screen_trusted(true);
            }
            record::start(app.handle().clone());
            tools::health_check_in_background();
            sched::start(app.handle().clone(), shared.clone());
            telegram::start(app.handle().clone(), shared.clone());
            ears::start(app.handle().clone(), shared.clone());
            quick::start_map(shared.clone());
            chrome_setup::start(app.handle().clone(), shared.clone());
            chrome_debug::first_run(app.handle().clone(), shared.clone());
            // Public app: sign in (or pick up the saved sign-in) and report usage.
            auth::start(app.handle().clone());
            // Started by a tandem:// link (Tandem wasn't running yet).
            let args: Vec<String> = std::env::args().skip(1).filter(|a| a.starts_with("tandem://")).collect();
            if !args.is_empty() {
                opened(app.handle(), &args);
            }
            // A build made without its server settings can't work: say so once, where it can be seen.
            if !server::ready() {
                live::note(brain::NO_KEY);
                let h = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(3));
                    ui::pill(&h, "error", brain::NO_KEY, 0);
                });
            }
            // Closing the Agents window only hides it, so the tray can open it again.
            if let Some(w) = tauri::Manager::get_webview_window(app, "agents") {
                let w2 = w.clone();
                w.on_window_event(move |ev| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = ev {
                        api.prevent_close();
                        let _ = w2.hide();
                    }
                });
            }
            Ok(())
        })
        .run(tauri::generate_context!());
    if let Err(e) = result {
        eprintln!("Tandem could not start: {e}");
    }
}
