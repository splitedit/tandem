// What happens from the moment you hold the Windows key to the moment the agents finish.
//
// You don't have to finish talking first. Every pause in your speech hands the phrase you just
// said straight to the planner while the microphone keeps listening, and you can ask for more
// while earlier requests are still running (they run side by side).
use crate::hotkey::Key;
use crate::state::Shared;
use crate::{agents, brain, input, screen, ui, voice};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tauri::AppHandle;

/// How long you pause before what you said so far is acted on.
const PAUSE_MS: u64 = 600;

pub fn on_key(app: &AppHandle, shared: &Arc<Shared>, k: Key) {
    match k {
        Key::Press => start_listening(app, shared),
        Key::Release => {
            let rec = shared.recorder.lock().ok().and_then(|mut r| r.take());
            if let Some(rec) = rec {
                // Ends the pause watcher.
                shared.listen.fetch_add(1, Ordering::SeqCst);
                let spoke = shared.vad.spoke();
                shared.vad.clear_spoke();
                let app = app.clone();
                let shared = shared.clone();
                std::thread::spawn(move || match rec.stop() {
                    Ok(w) if spoke && voice::seconds(&w) >= 0.3 => job(&app, &shared, w),
                    _ => settle(&app, &shared),
                });
            }
        }
        Key::Cancel => {
            shared.listen.fetch_add(1, Ordering::SeqCst);
            if let Some(rec) = shared.recorder.lock().ok().and_then(|mut r| r.take()) {
                let _ = rec.stop();
            }
            shared.vad.clear_spoke();
            settle(app, shared);
        }
        Key::Escape => {
            if shared.busy.load(Ordering::SeqCst) {
                stop_all(app, shared);
            }
        }
    }
}

/// The key is held and the microphone is open.
fn listening(shared: &Shared) -> bool {
    shared
        .recorder
        .lock()
        .map(|r| r.is_some())
        .unwrap_or(false)
}

/// Pill after listening ends: hidden when nothing is running, otherwise "working".
fn settle(app: &AppHandle, shared: &Shared) {
    let n = shared.jobs.load(Ordering::SeqCst);
    if n == 0 {
        ui::pill(app, "idle", "", 0);
    } else {
        ui::pill(app, "agents", "Working…", n);
    }
}

fn start_listening(app: &AppHandle, shared: &Arc<Shared>) {
    // Talking while it works is fine: new requests run next to the old ones. Esc stops all.
    shared
        .foreground
        .store(input::foreground(), Ordering::SeqCst);
    shared.vad.reset();
    let session = shared.listen.fetch_add(1, Ordering::SeqCst) + 1;

    // Read the list of installed apps while you talk, so "open CapCut" is instant.
    crate::apps::refresh_in_background();

    // Wake the server and open the connection while you are still talking.
    {
        let sh = shared.clone();
        std::thread::spawn(move || brain::warm(&sh.cfg));
    }

    let a = app.clone();
    let sh = shared.clone();
    match voice::Recorder::start(move |v| {
        ui::level(&a, v);
        sh.vad.feed(v);
    }) {
        Ok(r) => {
            if let Ok(mut slot) = shared.recorder.lock() {
                *slot = Some(r);
            }
            ui::pill(app, "listening", "Listening…", 0);
            let app = app.clone();
            let shared = shared.clone();
            std::thread::spawn(move || pause_watcher(app, shared, session));
        }
        Err(e) => ui::pill(app, "error", format!("Microphone: {e}"), 0),
    }
}

/// While the key is held: whenever you pause after speaking, hand that phrase over right away.
fn pause_watcher(app: AppHandle, shared: Arc<Shared>, session: u64) {
    loop {
        std::thread::sleep(Duration::from_millis(40));
        if shared.listen.load(Ordering::SeqCst) != session {
            return;
        }
        if !shared.vad.paused(PAUSE_MS) {
            continue;
        }
        let wav = match shared.recorder.lock() {
            Ok(g) => match g.as_ref() {
                Some(r) => r.take_wav(),
                None => return,
            },
            Err(_) => return,
        };
        shared.vad.clear_spoke();
        if let Some(w) = wav {
            if voice::seconds(&w) >= 0.3 {
                let app = app.clone();
                let shared = shared.clone();
                std::thread::spawn(move || job(&app, &shared, w));
            }
        }
    }
}

fn job(app: &AppHandle, shared: &Arc<Shared>, wav: Vec<u8>) {
    let run_id = shared.run_id();
    shared.busy.store(true, Ordering::SeqCst);
    shared.jobs.fetch_add(1, Ordering::SeqCst);
    let r = job_inner(app, shared, wav, run_id);
    if shared.cancelled(run_id) {
        // Stop already reset the screen and the counters.
        return;
    }
    let left = shared.jobs.fetch_sub(1, Ordering::SeqCst).saturating_sub(1);
    if left == 0 {
        shared.busy.store(false, Ordering::SeqCst);
    }
    let (state, msg, wait) = match r {
        Ok(Some(m)) => ("done", m, 5),
        Ok(None) => ("idle", String::new(), 0),
        Err(e) => ("error", e, 6),
    };
    if state == "idle" {
        if left == 0 && !listening(shared) {
            ui::pill(app, "idle", "", 0);
        }
        return;
    }
    if listening(shared) {
        ui::say(app, state, &msg);
    } else {
        ui::pill(app, state, msg, 0);
    }
    if left == 0 {
        std::thread::sleep(Duration::from_secs(wait));
        if shared.jobs.load(Ordering::SeqCst) == 0 && !shared.cancelled(run_id) && !listening(shared)
        {
            ui::clear_agents(app);
            ui::pill(app, "idle", "", 0);
        }
    }
}

/// Only look at the screen for requests that are about it. "Open GitHub" doesn't need it, and
/// skipping the screenshot and the controls list saves most of a second.
fn needs_screen(text: &str) -> bool {
    let t = text.to_lowercase();
    [
        "screen", "this", "these", "here", "selected", "summar", "explain", "read ", "what's on",
        "whats on", "look at", "that ", "page", "window", "tab",
    ]
    .iter()
    .any(|w| t.contains(w))
}

fn job_inner(
    app: &AppHandle,
    shared: &Arc<Shared>,
    wav: Vec<u8>,
    run_id: u64,
) -> Result<Option<String>, String> {
    if voice::seconds(&wav) < 0.3 {
        return Ok(None);
    }
    let text = brain::transcribe(&shared.cfg, wav)?;
    if text.is_empty() || shared.cancelled(run_id) {
        return Ok(None);
    }
    if listening(shared) {
        ui::pill(app, "listening", format!("“{text}”"), 0);
    } else {
        ui::pill(app, "thinking", format!("“{text}”"), 0);
    }
    let previous = shared.talk_snapshot();
    shared.talk_push(format!("Person: {text}"));

    let fg = shared.foreground.load(Ordering::SeqCst);
    let fg_info = input::info(fg);
    let windows: Vec<String> = input::windows()
        .into_iter()
        .map(|w| w.title)
        .take(30)
        .collect();
    let (ui_tree, shot) = if needs_screen(&text) {
        let tree = std::thread::spawn(move || {
            crate::uia::Uia::new()
                .and_then(|u| u.snapshot(fg))
                .map(|s| s.text)
                .unwrap_or_default()
        })
        .join()
        .unwrap_or_default();
        (tree, screen::capture_jpeg_b64().ok())
    } else {
        (String::new(), None)
    };
    let plan = brain::plan(
        &shared.cfg,
        &brain::PlanRequest {
            transcript: text,
            foreground: fg_info.map(|w| w.title).unwrap_or_default(),
            windows,
            ui_tree,
            screenshot_jpeg_b64: shot,
            previous,
        },
    )?;
    if shared.cancelled(run_id) {
        return Ok(None);
    }
    if !plan.say.is_empty() {
        shared.talk_push(format!("Tandem: {}", plan.say));
        // Never talk while the microphone is open, or it would hear itself.
        if !listening(shared) {
            input::speak(&plan.say);
        }
    }
    let mut opened = false;
    if let Some(target) = plan
        .open
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        agents::open(target)?;
        opened = true;
    }
    if plan.agents.is_empty() {
        return Ok(Some(if !plan.say.is_empty() {
            plan.say
        } else if opened {
            "Opened.".into()
        } else {
            "Done.".into()
        }));
    }
    let n = plan.agents.len().min(ui::COLORS.len());
    if listening(shared) {
        ui::say(app, "agents", &plan.say);
    } else {
        ui::pill(app, "agents", plan.say.clone(), n);
    }
    let (ok, total) = agents::run(app, shared, run_id, plan.agents);
    if shared.cancelled(run_id) {
        return Ok(None);
    }
    Ok(Some(if total == 1 && ok == 1 {
        "Done.".to_string()
    } else if ok == total {
        format!("All {total} agents finished.")
    } else {
        format!("{ok} of {total} agents finished.")
    }))
}

/// Esc, the Stop button: every agent quits at its next step.
pub fn stop_all(app: &AppHandle, shared: &Shared) {
    shared.run.fetch_add(1, Ordering::SeqCst);
    shared.answer(false);
    shared.busy.store(false, Ordering::SeqCst);
    shared.jobs.store(0, Ordering::SeqCst);
    ui::clear_agents(app);
    ui::pill(app, "idle", "", 0);
}
