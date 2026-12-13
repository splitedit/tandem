// Tandem (working name): hold the Windows key, say what you want, and a crew of agents
// works across your apps, each with its own cursor.
//
// Windows: the always-on overlay (click-through, never focused) draws the buddy cursor that
// follows your mouse plus every agent's cursor and "working" bar; the pill at the top of the
// screen shows listening / thinking / agents and holds Stop.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agents;
mod apps;
mod brain;
mod config;
mod flow;
mod hotkey;
mod input;
mod live;
mod record;
mod screen;
mod speak;
mod state;
mod ui;
mod uia;
mod voice;
mod web;

use std::sync::Arc;

#[tauri::command]
fn stop_all(app: tauri::AppHandle, shared: tauri::State<'_, Arc<state::Shared>>) {
    flow::stop_all(&app, &shared);
}

#[tauri::command]
fn answer(yes: bool, shared: tauri::State<'_, Arc<state::Shared>>) {
    shared.answer(yes);
}

fn main() {
    let shared = Arc::new(state::Shared::new(config::load()));
    let result = tauri::Builder::default()
        .manage(shared.clone())
        .invoke_handler(tauri::generate_handler![stop_all, answer])
        .setup(move |app| {
            ui::place_windows(app.handle());
            ui::tray(app.handle())?;
            ui::follow_mouse(app.handle().clone());
            apps::refresh_in_background();
            brain::keep_warm(shared.cfg.clone());
            hotkey::start(app.handle().clone(), shared.clone());
            record::start(app.handle().clone());
            Ok(())
        })
        .run(tauri::generate_context!());
    if let Err(e) = result {
        eprintln!("Tandem could not start: {e}");
    }
}
