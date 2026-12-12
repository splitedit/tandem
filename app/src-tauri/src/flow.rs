// What happens from the moment you hold the Windows key to the moment the agents finish.
use crate::hotkey::Key;
use crate::state::Shared;
use crate::{agents, brain, input, screen, ui, voice};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::AppHandle;

pub fn on_key(app: &AppHandle, shared: &Arc<Shared>, k: Key) {
    match k {
        Key::Press => start_listening(app, shared),
        Key::Release => {
            let rec = shared.recorder.lock().ok().and_then(|mut r| r.take());
            if let Some(rec) = rec {
                let app = app.clone();
                let shared = shared.clone();
                std::thread::spawn(move || job(&app, &shared, rec));
            }
        }
        Key::Cancel => {
            if let Some(rec) = shared.recorder.lock().ok().and_then(|mut r| r.take()) {
                let _ = rec.stop();
            }
            if !shared.busy.load(Ordering::SeqCst) {
                ui::pill(app, "idle", "", 0);
            }
        }
        Key::Escape => {
            if shared.busy.load(Ordering::SeqCst) {
                stop_all(app, shared);
            }
        }
    }
}

fn start_listening(app: &AppHandle, shared: &Arc<Shared>) {
    if shared.busy.load(Ordering::SeqCst) {
        // Talking while agents work = stop them and take the new request.
        stop_all(app, shared);
    }
    shared
        .foreground
        .store(input::foreground(), Ordering::SeqCst);
    let a = app.clone();
    match voice::Recorder::start(move |v| ui::level(&a, v)) {
        Ok(r) => {
            if let Ok(mut slot) = shared.recorder.lock() {
                *slot = Some(r);
            }
            ui::pill(app, "listening", "Listening…", 0);
        }
        Err(e) => ui::pill(app, "error", format!("Microphone: {e}"), 0),
    }
}

fn job(app: &AppHandle, shared: &Arc<Shared>, rec: voice::Recorder) {
    let run_id = shared.run_id();
    shared.busy.store(true, Ordering::SeqCst);
    let r = job_inner(app, shared, rec, run_id);
    if shared.cancelled(run_id) {
        // Stop already reset the screen.
    } else {
        match r {
            Ok(Some(msg)) => {
                ui::pill(app, "done", msg, 0);
                std::thread::sleep(std::time::Duration::from_secs(5));
                if !shared.cancelled(run_id) {
                    ui::clear_agents(app);
                    ui::pill(app, "idle", "", 0);
                }
            }
            Ok(None) => ui::pill(app, "idle", "", 0),
            Err(e) => {
                ui::pill(app, "error", e, 0);
                std::thread::sleep(std::time::Duration::from_secs(6));
                if !shared.cancelled(run_id) {
                    ui::clear_agents(app);
                    ui::pill(app, "idle", "", 0);
                }
            }
        }
    }
    if !shared.cancelled(run_id) {
        shared.busy.store(false, Ordering::SeqCst);
    }
}

fn job_inner(
    app: &AppHandle,
    shared: &Arc<Shared>,
    rec: voice::Recorder,
    run_id: u64,
) -> Result<Option<String>, String> {
    let wav = rec.stop()?;
    if voice::seconds(&wav) < 0.4 {
        return Ok(None);
    }
    ui::pill(app, "thinking", "Thinking…", 0);
    let text = brain::transcribe(&shared.cfg, wav)?;
    if text.is_empty() {
        return Ok(None);
    }
    if shared.cancelled(run_id) {
        return Ok(None);
    }
    ui::pill(app, "thinking", format!("“{text}”"), 0);

    // What's on screen: the window you were in, every open window, its controls, a screenshot.
    let fg = shared.foreground.load(Ordering::SeqCst);
    let fg_info = input::info(fg);
    let windows: Vec<String> = input::windows()
        .into_iter()
        .map(|w| w.title)
        .take(30)
        .collect();
    let ui_tree = std::thread::spawn(move || {
        crate::uia::Uia::new()
            .and_then(|u| u.snapshot(fg))
            .map(|s| s.text)
            .unwrap_or_default()
    })
    .join()
    .unwrap_or_default();
    let plan = brain::plan(
        &shared.cfg,
        &brain::PlanRequest {
            transcript: text,
            foreground: fg_info.map(|w| w.title).unwrap_or_default(),
            windows,
            ui_tree,
            screenshot_jpeg_b64: screen::capture_jpeg_b64().ok(),
        },
    )?;
    if shared.cancelled(run_id) {
        return Ok(None);
    }
    if plan.agents.is_empty() {
        return Ok(Some(if plan.say.is_empty() {
            "Done.".into()
        } else {
            plan.say
        }));
    }
    let n = plan.agents.len().min(ui::COLORS.len());
    ui::pill(app, "agents", plan.say.clone(), n);
    let (ok, total) = agents::run(app, shared, run_id, plan.agents);
    if shared.cancelled(run_id) {
        return Ok(None);
    }
    Ok(Some(if ok == total {
        format!("All {total} agents finished.")
    } else {
        format!("{ok} of {total} agents finished.")
    }))
}

/// Esc, the Stop button, or talking again: every agent quits at its next step.
pub fn stop_all(app: &AppHandle, shared: &Shared) {
    shared.run.fetch_add(1, Ordering::SeqCst);
    shared.answer(false);
    shared.busy.store(false, Ordering::SeqCst);
    ui::clear_agents(app);
    ui::pill(app, "idle", "", 0);
}
