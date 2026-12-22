//! Tandem's windows built from Hover's interface (MIT licence, Copyright (c) 2026 Prompt Advisers,
//! https://github.com/promptadvisers/hover, version 0.8.10). The page code lives in app/hover-ui and
//! is built into app/ui. This file is the bridge: the pages call `control` with Hover's operation
//! names, and Tandem's own jobs, listening and questions are sent back to them as Hover's "desk"
//! events. The overlay (Tandem's cursors) is unchanged.

use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WebviewWindow, WindowEvent};

use crate::state::Shared;

static APP: OnceLock<AppHandle> = OnceLock::new();
static STORE: Mutex<Option<Store>> = Mutex::new(None);
static SEQ: AtomicU64 = AtomicU64::new(1);
/// Set by a request typed in the command bar, so the job it starts uses the bar's own id.
static WIDGET_REQ: Mutex<Option<String>> = Mutex::new(None);
/// Tandem asked a yes/no question and the review card is waiting.
static REVIEW: Mutex<Option<Value>> = Mutex::new(None);
static RUNNING: AtomicBool = AtomicBool::new(false);
static LAST_STEP: Mutex<String> = Mutex::new(String::new());
/// How long the next review card waits (seconds): 45 before a sensitive step, longer for questions.
static ASK_SECS: AtomicU64 = AtomicU64::new(180);

const BAR: (f64, f64) = (424., 52.);
const PILL_HEIGHT: f64 = 72.;

#[derive(Default)]
struct Store {
    prefs: Value,
    mode: String,
    width: Option<u64>,
    chats: Vec<(i64, Vec<Value>)>,
    active: i64,
    journal: VecDeque<Value>,
    notes: Vec<Value>,
    /// Research tables, newest last (the last five, kept until Tandem quits, as in Hover).
    tables: Vec<Value>,
    serial: u64,
}

fn file() -> Option<std::path::PathBuf> {
    crate::config::path().map(|p| p.with_file_name("hover.json"))
}

fn default_prefs() -> Value {
    let mut v = json!({
        "vessel": "tandem", "voice": "tandem", "reflex": true, "local_only": false, "screen": true,
        "incognito_shield": true, "pixels": true, "thumbnails": false, "codex_profile": "",
        "claude_profile": "", "claude_use_token": false, "codex_model": "", "codex_preset": "standard",
        "claude_model": "", "openai_model": "gpt-4.1-mini", "anthropic_model": "claude-sonnet-4-6",
        "local_protocol": "chat", "compatible_protocol": "chat", "local_json": true, "compatible_json": true,
        "local_url": "http://127.0.0.1:11434/v1", "local_model": "qwen3:0.6b",
        "compatible_url": "https://openrouter.ai/api/v1", "compatible_model": "openai/gpt-4.1-mini",
        "agent_id": "", "fish_voice": "", "gemini_voice": "Aoede", "gemini_locale": "", "duplex_voice": "Fola",
        "mic": "", "direct_mic": false, "onboarded": false, "control_mode": "drive", "workspace": false,
        "embedding": false, "display_name": "", "timezone": "local", "budget": 1.0
    });
    // The user app's own settings. Only keys listed in the defaults are read back when Tandem
    // starts, so each one the app saves must be here, or it is forgotten on restart.
    if let Some(p) = v.as_object_mut() {
        for (k, d) in [("setup_done", json!(false)), ("eats", json!([])), ("heard_from", json!("")), ("language", json!("auto")),
            ("talk_back", json!(true)), ("hold_to_talk", json!(true)), ("remy_voice", json!("")), ("log", json!(false)),
            ("fast_mouse", json!(false))] {
            p.insert(k.to_string(), d);
        }
    }
    v
}

fn load() -> Store {
    let saved: Value = file()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or(Value::Null);
    let mut prefs = default_prefs();
    if let (Some(p), Some(s)) = (prefs.as_object_mut(), saved["prefs"].as_object()) {
        for (k, v) in s {
            if p.contains_key(k) {
                p.insert(k.clone(), v.clone());
            }
        }
    }
    let mut chats: Vec<(i64, Vec<Value>)> = saved["chats"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|c| Some((c["id"].as_i64()?, c["turns"].as_array().cloned().unwrap_or_default())))
                .collect()
        })
        .unwrap_or_default();
    if chats.is_empty() {
        chats.push((1, vec![]));
    }
    let active = saved["active"]
        .as_i64()
        .filter(|a| chats.iter().any(|c| c.0 == *a))
        .unwrap_or(chats[0].0);
    Store {
        prefs,
        mode: saved["mode"].as_str().filter(|m| matches!(*m, "drive" | "yolo")).unwrap_or("drive").to_string(),
        width: saved["width"].as_u64(),
        chats,
        active,
        journal: saved["journal"].as_array().map(|a| a.iter().cloned().collect()).unwrap_or_default(),
        notes: saved["notes"].as_array().cloned().unwrap_or_default(),
        tables: Vec::new(),
        serial: 0,
    }
}

fn with<T>(f: impl FnOnce(&mut Store) -> T) -> T {
    let mut g = STORE.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        *g = Some(load());
    }
    f(g.as_mut().unwrap())
}

fn save() {
    let body = with(|s| {
        json!({
            "prefs": s.prefs, "mode": s.mode, "width": s.width, "active": s.active,
            "chats": s.chats.iter().map(|(id, t)| json!({"id": id, "turns": t})).collect::<Vec<_>>(),
            "journal": s.journal.iter().collect::<Vec<_>>(), "notes": s.notes,
        })
    });
    if let Some(p) = file() {
        let _ = std::fs::create_dir_all(p.parent().unwrap_or(std::path::Path::new(".")));
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, body.to_string()).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}

/// The execution model picked in the console: "tandem" (DeepSeek on the Tandem server), "claude" or
/// "codex" (your own plan, see plans.rs).
pub fn vessel() -> String {
    // The public app only ever uses Tandem's own server; plan and model choices are admin-only.
    if !cfg!(feature = "admin") {
        return "tandem".into();
    }
    with(|s| s.prefs["vessel"].as_str().unwrap_or("tandem").to_string())
}

/// The model name typed for Claude Code or Codex (empty = the tool's own default).
pub fn model_for(name: &str) -> String {
    if !cfg!(feature = "admin") {
        return String::new();
    }
    with(|s| s.prefs[if name == "claude" { "claude_model" } else { "codex_model" }].as_str().unwrap_or("").trim().to_string())
}

/// Incognito shield: skip private browser windows (Connections > Desktop access; on by default).
/// Google Decision 2 on (the Connections page switch). It also needs GOOGLE_API_KEY on the server.
pub fn reflex() -> bool {
    with(|s| s.prefs["reflex"].as_bool().unwrap_or(true))
}

/// "Include window images" (and Desktop access itself) on the Connections page: whether screenshots
/// may be taken and sent. See brain::vision.
pub fn pixels() -> bool {
    with(|s| s.prefs["screen"].as_bool().unwrap_or(true) && s.prefs["pixels"].as_bool().unwrap_or(true))
}

pub fn incognito_shield() -> bool {
    with(|s| s.prefs["incognito_shield"].as_bool().unwrap_or(true))
}

/// YOLO mode: the person said not to ask before sensitive steps.
pub fn yolo() -> bool {
    with(|s| s.mode == "yolo")
}

/// Before a sensitive step (send, buy, delete, replace a file). Safety mode: the review card asks
/// and waits 45 seconds; no answer means no. YOLO mode: the step goes ahead without asking.
/// True while Remy is doing a job (spoken, typed, from Telegram or a schedule).
pub fn working() -> bool {
    RUNNING.load(Ordering::SeqCst)
}

/// "Hold the Windows key to talk" (Settings in the user app). On unless switched off.
pub fn hold_to_talk() -> bool {
    with(|s| s.prefs["hold_to_talk"].as_bool().unwrap_or(true))
}

/// A text setting ("" when not set), e.g. the chosen microphone or Remy's voice.
pub fn pref_str(key: &str) -> String {
    with(|s| s.prefs[key].as_str().unwrap_or("").to_string())
}

/// "Remy talks back" (Settings in the user app). On unless switched off.
pub fn talk_back() -> bool {
    with(|s| s.prefs["talk_back"].as_bool().unwrap_or(true))
}

/// True once Tandem may work: always in the admin app; in the public app only after signing in and
/// finishing the setup screens. Until then floating Remy, the cursors, listening, the hotkeys, Telegram
/// and scheduled agents all stay off.
pub fn ready() -> bool {
    if cfg!(feature = "admin") {
        return true;
    }
    if !crate::auth::signed_in() {
        return false;
    }
    // The account decides once it has been read; until then (starting offline), what this PC remembers.
    crate::auth::setup_known().unwrap_or_else(setup_done_here)
}

/// Setup was finished on this PC (the account may also say so, see auth::setup_done).
pub fn setup_done_here() -> bool {
    with(|s| s.prefs["setup_done"].as_bool().unwrap_or(false))
}

static SHOWN: AtomicBool = AtomicBool::new(false);

/// Shows or hides what only works after setup: floating Remy and the cursor overlay.
pub fn apply_ready(app: &AppHandle) {
    crate::input::FAST_MOUSE.store(with(|s| s.prefs["fast_mouse"].as_bool().unwrap_or(false)), Ordering::Relaxed);
    let ok = ready();
    if ok == SHOWN.load(Ordering::SeqCst) {
        return;
    }
    SHOWN.store(ok, Ordering::SeqCst);
    if let Some(w) = app.get_webview_window("widget") {
        if ok {
            let _ = resize_widget(app, "rest", None, None, true);
            let _ = w.show();
            desk(app, "widget", "focus", json!({"view": "rest"}));
        } else {
            let _ = w.hide();
        }
    }
    if let Some(o) = app.get_webview_window("overlay") {
        if ok {
            let _ = o.show();
        } else {
            let _ = o.hide();
        }
    }
    if !ok {
        close_review(app);
    }
}

/// The app, once started.
pub fn app() -> Option<AppHandle> {
    APP.get().cloned()
}

/// The sign-in changed: the app's screens update.
pub fn account_changed(app: &AppHandle) {
    // The account says whether setup is finished: this PC keeps a copy for starting offline.
    if !cfg!(feature = "admin") && crate::auth::signed_in() {
        if let Some(done) = crate::auth::setup_known() {
            if done != setup_done_here() {
                with(|s| {
                    if let Some(p) = s.prefs.as_object_mut() {
                        p.insert("setup_done".into(), json!(done));
                        p.insert("onboarded".into(), json!(done));
                    }
                });
                save();
            }
        }
    }
    apply_ready(app);
    both(app, "account", crate::auth::account());
    if let Some(sh) = app.try_state::<Arc<Shared>>() {
        both(app, "settings", snapshot(&sh));
    }
}

/// Opens Tandem's window on the setup screens (signing in comes first there).
pub fn show_setup(app: &AppHandle) {
    show_console(app, Some("setup"));
}

pub fn approve(app: &AppHandle, shared: &Shared, run_id: u64, question: String) -> bool {
    if yolo() {
        crate::live::note(&format!("YOLO mode: went ahead without asking: {question}"));
        if let Some(req) = CURRENT.lock().ok().and_then(|c| c.as_ref().map(|j| j.id.clone())) {
            let r = receipt(&req, "verified", &format!("Went ahead (YOLO): {question}"), "");
            both(app, "step", r);
        }
        return true;
    }
    ASK_SECS.store(45, Ordering::SeqCst);
    crate::ui::pill(app, "ask", question, 0);
    shared.wait_answer(run_id, std::time::Duration::from_secs(45)).unwrap_or(false)
}

/// A request from an MCP client on this PC (see bridge.rs): always shown on the review card and done
/// only after Approve, even in YOLO mode, because the request isn't the person's own.
pub fn approve_client(app: &AppHandle, shared: &Shared, request: &str) -> bool {
    ASK_SECS.store(60, Ordering::SeqCst);
    let run_id = shared.run.load(Ordering::SeqCst);
    crate::ui::pill(app, "ask", format!("An app on this PC (MCP client) asks Tandem to: {request}. Allow it?"), 0);
    match shared.wait_answer(run_id, std::time::Duration::from_secs(60)) {
        Some(yes) => yes,
        None => {
            close_review(app);
            false
        }
    }
}

/// Everything stopped from outside the console (the bridge's stop).
pub fn halt(app: &AppHandle) {
    close_review(app);
    both(app, "halt", json!({"end_voice": false}));
}

fn now() -> String {
    // RFC 3339 in UTC, without pulling in a date library.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

fn new_id() -> String {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("t{:x}-{}", t, SEQ.fetch_add(1, Ordering::SeqCst))
}

/// Sends one of Hover's interface events to one window.
fn desk(app: &AppHandle, target: &str, kind: &str, payload: Value) {
    let _ = app.emit_to(target, "desk", json!({ "kind": kind, "payload": payload }));
}

/// Tells Tandem's window about something (the Telegram link result, say).
pub fn tell_console(app: &AppHandle, kind: &str, payload: Value) {
    desk(app, "console", kind, payload);
}

fn both(app: &AppHandle, kind: &str, payload: Value) {
    desk(app, "widget", kind, payload.clone());
    desk(app, "console", kind, payload);
}

fn state_name() -> &'static str {
    if REVIEW.lock().map(|r| r.is_some()).unwrap_or(false) {
        "review"
    } else if RUNNING.load(Ordering::SeqCst) {
        "running"
    } else {
        "idle"
    }
}

fn set_state(app: &AppHandle) {
    both(app, "state", json!({ "state": state_name() }));
}

fn snapshot(_shared: &Shared) -> Value {
    let (prefs, mode, width) = with(|s| (s.prefs.clone(), s.mode.clone(), s.width));
    let vessel = vessel();
    let needs = if !crate::server::ready() {
        "Download Tandem again from the website and reinstall it"
    } else if !crate::auth::signed_in() {
        "Sign in to start: finish signing in on the page that opened in your browser"
    } else if vessel == "claude" && crate::plans::find("claude").is_none() {
        "Install Claude Code, or choose another model in Connections"
    } else if vessel == "codex" && crate::plans::find("codex").is_none() {
        "Install the Codex command line tool, or choose another model in Connections"
    } else {
        ""
    };
    let executor = match vessel.as_str() {
        "claude" => format!("{}Claude Code · your Claude plan", model_prefix(&prefs["claude_model"])),
        "codex" => format!("{}Codex · your ChatGPT plan", model_prefix(&prefs["codex_model"])),
        _ if !cfg!(feature = "admin") => "Remy".to_string(),
        _ => "DeepSeek · Tandem server".to_string(),
    };
    let id = format!("{:x}", fxhash(&prefs.to_string()));
    // The public app never sends model or plan settings to its screens.
    let mut prefs = prefs;
    if !cfg!(feature = "admin") {
        if let Some(p) = prefs.as_object_mut() {
            for k in ["vessel", "codex_profile", "claude_profile", "claude_use_token", "codex_model", "codex_preset", "claude_model"] {
                p.remove(k);
            }
        }
    }
    json!({
        "edition": if cfg!(feature = "admin") { "admin" } else { "user" },
        "prefs": prefs, "executor": executor, "settings_id": id,
        "keys": {"google": crate::decide::available(), "fish": false, "firecrawl": false, "anthropic": false, "openai": false, "compatible": false},
        "sources": {}, "router_key": false, "mode": mode, "state": state_name(),
        "permissions": {"capture": true, "accessibility": true, "monitor": true, "monitor_allowed": true, "microphone": true},
        "cost": 0.0, "claude_token": false, "needs": needs, "shortcut": "Ctrl+Alt+Space",
        "widget_width": width.unwrap_or(BAR.0 as u64).clamp(316, 640), "native_glass": false,
        "supports": {"platform": "windows", "desktop_control": true, "takeover_monitor": false, "screen_capture": true,
            "tab_batches": true, "displays": true, "window_actions": true, "system_commands": true,
            "grok_composer": false, "credential_store": true, "global_shortcut": true},
        "isolated_profile": false, "smoke": false, "voice_active": !crate::ears::paused(),
        "account": crate::auth::account(), "chrome_fast": crate::chrome_debug::fast_ready(), "chrome_dir": crate::chrome_debug::folder(), "teaching": crate::teach::active(),
        "telegram": crate::telegram::linked(), "version": env!("CARGO_PKG_VERSION"),
    })
}

fn model_prefix(v: &Value) -> String {
    v.as_str().map(str::trim).filter(|m| !m.is_empty()).map(|m| format!("{m} · ")).unwrap_or_default()
}

fn fxhash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

fn chat_index() -> Value {
    with(|s| {
        let chats: Vec<Value> = s
            .chats
            .iter()
            .rev()
            .filter(|(id, t)| *id == s.active || !t.is_empty())
            .map(|(id, t)| {
                let title = t
                    .first()
                    .and_then(|x| x["goal"].as_str())
                    .map(|g| g.chars().take(90).collect::<String>())
                    .filter(|g| !g.trim().is_empty());
                json!({"id": id, "filled": title.is_some(), "title": title.unwrap_or_else(|| "Current chat".into())})
            })
            .collect();
        json!({"active": s.active, "chats": chats})
    })
}

fn receipt(req_id: &str, phase: &str, message: &str, reason: &str) -> Value {
    let mode = with(|s| s.mode.clone());
    let r = json!({
        "req_id": req_id, "sequence": SEQ.fetch_add(1, Ordering::SeqCst), "step": 0, "at": now(),
        "mode": mode, "phase": phase, "message": message, "reason": reason, "elapsed_ms": 0.0,
        "clocks": {"capture": 0.0, "ax_scan": 0.0, "decision": 0.0, "safety": 0.0, "dispatch": 0.0, "feedback": 0.0},
        "pick": null, "rect": null, "source": "Tandem",
    });
    with(|s| {
        s.journal.push_back(r.clone());
        while s.journal.len() > 120 {
            s.journal.pop_front();
        }
    });
    r
}

struct Job {
    id: String,
    goal: String,
    from_bar: bool,
}

static CURRENT: Mutex<Option<Job>> = Mutex::new(None);

/// A job starts (spoken, typed in the bar, from Telegram or a schedule).
pub fn job_start(goal: &str) {
    let Some(app) = APP.get() else { return };
    let bar = WIDGET_REQ.lock().ok().and_then(|mut g| g.take());
    let from_bar = bar.is_some();
    let id = bar.unwrap_or_else(new_id);
    RUNNING.store(true, Ordering::SeqCst);
    if let Ok(mut s) = LAST_STEP.lock() {
        s.clear();
    }
    let payload = json!({"req_id": id, "goal": goal, "widget": true});
    if from_bar {
        desk(app, "console", "request", payload);
    } else {
        both(app, "request", payload);
    }
    if let Ok(mut c) = CURRENT.lock() {
        *c = Some(Job { id, goal: goal.to_string(), from_bar });
    }
    set_state(app);
}

/// A job ends with what Tandem said.
pub fn job_end(outcome: &str, message: &str) {
    let Some(app) = APP.get() else { return };
    let job = CURRENT.lock().ok().and_then(|mut c| c.take());
    RUNNING.store(false, Ordering::SeqCst);
    let Some(job) = job else {
        set_state(app);
        return;
    };
    let error = matches!(outcome, "error" | "stopped");
    let text = if message.trim().is_empty() {
        if outcome == "idle" { "Nothing to do.".to_string() } else { "Done".to_string() }
    } else {
        message.to_string()
    };
    let phase = match outcome {
        "stopped" => "stopped",
        "error" => "blocked",
        _ => "complete",
    };
    let r = receipt(&job.id, phase, &text, "");
    both(app, "step", r);
    if !job.goal.trim().is_empty() {
        let turn = json!({"id": job.id, "goal": job.goal, "text": text.chars().take(6000).collect::<String>(),
            "at": now(), "error": error, "via": "", "trace": [], "route": ""});
        with(|s| {
            let active = s.active;
            if let Some(c) = s.chats.iter_mut().find(|c| c.0 == active) {
                c.1.push(turn);
                let extra = c.1.len().saturating_sub(30);
                c.1.drain(..extra);
            }
        });
    }
    save();
    // The bar gets its answer from the request it sent; everyone else hears it here.
    let result = if error {
        None
    } else {
        Some(json!({"req_id": job.id, "answer": text}))
    };
    match (&result, job.from_bar) {
        (Some(r), true) => desk(app, "console", "result", r.clone()),
        (Some(r), false) => both(app, "result", r.clone()),
        (None, true) => desk(app, "console", "run_error", json!({"req_id": job.id, "message": text})),
        (None, false) => both(app, "run_error", json!({"req_id": job.id, "message": text})),
    }
    both(app, "settled", json!({"req_id": job.id}));
    both(app, "turn_saved", json!({}));
    set_state(app);
}

/// A short note in the command bar.
pub fn notice(app: &AppHandle, message: &str) {
    desk(app, "widget", "notice", json!({"message": message, "error": false}));
}

/// Everything Tandem used to show in the pill comes here too.
pub fn pill(app: &AppHandle, state: &str, text: &str) {
    let req = CURRENT.lock().ok().and_then(|c| c.as_ref().map(|j| j.id.clone())).unwrap_or_default();
    match state {
        "thinking" | "agents" => {
            let t = text.trim();
            if t.is_empty() || t == "Working…" {
                return;
            }
            let fresh = LAST_STEP.lock().map(|mut l| {
                let new = *l != t;
                *l = t.to_string();
                new
            });
            if fresh.unwrap_or(true) && !req.is_empty() {
                let r = receipt(&req, "dispatched", t, "");
                both(app, "step", r);
            }
        }
        "ask" => {
            let card = json!({
                "nonce": new_id(), "req_id": req, "label": text, "context": "Tandem is waiting for your answer.",
                "reason": "Tandem asks before this step.", "details": "", "probability": 0.5,
                "rect": {"x": 0, "y": 0, "w": 0, "h": 0},
                "expires": (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0))
                    + 1000 * ASK_SECS.swap(180, Ordering::SeqCst) as i64,
            });
            if let Ok(mut r) = REVIEW.lock() {
                *r = Some(card.clone());
            }
            show_confirm(app);
            desk(app, "confirm", "review", card);
            set_state(app);
        }
        "idle" => {
            close_review(app);
            both(app, "hearing", json!({"text": "", "on": false}));
        }
        "listening" => {
            both(app, "hearing", json!({"text": text, "on": true}));
        }
        "done" | "error" => {
            // Replies outside a job (listening paused, "Stopped.", setup notes) show as a notice.
            if req.is_empty() && !text.trim().is_empty() {
                desk(app, "widget", "notice", json!({"message": text, "error": state == "error"}));
            }
        }
        _ => {}
    }
}

fn close_review(app: &AppHandle) {
    let had = REVIEW.lock().map(|mut r| r.take().is_some()).unwrap_or(false);
    if had {
        if let Some(w) = app.get_webview_window("confirm") {
            let _ = w.hide();
        }
        set_state(app);
    }
}

fn show_confirm(app: &AppHandle) {
    let Some(w) = app.get_webview_window("confirm") else { return };
    if let Ok(Some(m)) = w.primary_monitor() {
        let s = m.scale_factor();
        let size = LogicalSize::new(424., 226.).to_physical::<u32>(s);
        let area = m.work_area();
        let x = area.position.x + (area.size.width as i32 - size.width as i32) / 2;
        let y = area.position.y + area.size.height as i32 - size.height as i32 - (24. * s) as i32;
        let _ = w.set_size(size);
        let _ = w.set_position(PhysicalPosition::new(x, y));
    }
    let _ = w.show();
    let _ = w.set_focus();
}

fn widget_size(view: &str, content_width: Option<u64>) -> Result<(f64, f64), String> {
    Ok(match view {
        "compact" => (content_width.unwrap_or(184).clamp(100, 332) as f64, PILL_HEIGHT),
        "compose" => BAR,
        "rest" => (254., 42.),
        "pebble" => (44., 44.),
        "welcome" => (472., 130.),
        "controls" => (472., 232.),
        "setup" => (472., 204.),
        "expanded" => (472., 368.),
        _ => return Err("Unknown widget size".into()),
    })
}

/// Hover's own sizing of the command bar: centred near the top of the screen, never off it.
fn resize_widget(app: &AppHandle, view: &str, content_width: Option<u64>, draft_height: Option<u64>, anchor: bool) -> Result<(), String> {
    if !cfg!(feature = "admin") {
        // The user app's floating Remy has its own sizes (remy.html).
        let v = match view {
            "compose" | "welcome" => "cmd",
            "expanded" | "controls" | "setup" => "med",
            other => other,
        };
        return remy_resize(app, v);
    }
    let w = app.get_webview_window("widget").ok_or("Controls unavailable")?;
    let (mut width, mut height) = widget_size(view, content_width)?;
    if view == "compose" {
        height = draft_height.unwrap_or(52).clamp(52, 208) as f64;
    }
    if let Some(size) = with(|s| s.width) {
        let size = size.clamp(316, 640) as f64;
        if view == "compose" {
            width = size;
        }
        if matches!(view, "expanded" | "controls" | "setup") {
            width = width.max(size);
        }
    }
    if let Some(requested) = content_width.filter(|_| view == "compose") {
        width = width.max(requested.clamp(316, 680) as f64);
    }
    let e = |e: tauri::Error| e.to_string();
    let prev = w.outer_size().map_err(e)?;
    let pos = w.outer_position().map_err(e)?;
    let screen = if anchor {
        let p = app.cursor_position().map_err(e)?;
        app.monitor_from_point(p.x, p.y).map_err(e)?.or(w.current_monitor().map_err(e)?)
    } else {
        w.current_monitor().map_err(e)?
    };
    let scale = screen.as_ref().map(|s| s.scale_factor()).unwrap_or(w.scale_factor().map_err(e)?);
    let size = LogicalSize::new(width, height).to_physical::<u32>(scale);
    if size != prev {
        w.set_size(size).map_err(e)?;
    }
    if let Some(screen) = screen {
        let area = screen.work_area();
        let clamp = |n: i32, low: i32, span: u32, length: u32| n.clamp(low, low + span.saturating_sub(length) as i32);
        let (x, y) = if anchor {
            (area.position.x + (area.size.width as i32 - size.width as i32) / 2, area.position.y + (5. * scale) as i32)
        } else {
            (pos.x + (prev.width as i32 - size.width as i32) / 2, pos.y)
        };
        let next = PhysicalPosition::new(
            clamp(x, area.position.x, area.size.width, size.width),
            clamp(y, area.position.y, area.size.height, size.height),
        );
        if next != pos {
            w.set_position(next).map_err(e)?;
        }
    }
    Ok(())
}

fn move_widget(app: &AppHandle, x: f64, y: f64) -> Result<(), String> {
    let w = app.get_webview_window("widget").ok_or("Controls unavailable")?;
    if !(0.0..=800.).contains(&x) || !(0.0..=600.).contains(&y) {
        return Err("Invalid drag point".into());
    }
    let e = |e: tauri::Error| e.to_string();
    let mouse = app.cursor_position().map_err(e)?;
    let screen = app.monitor_from_point(mouse.x, mouse.y).map_err(e)?.ok_or("No display")?;
    let area = screen.work_area();
    let size = w.outer_size().map_err(e)?;
    let k = screen.scale_factor();
    let left = ((mouse.x - x * k) as i32).clamp(area.position.x, area.position.x + area.size.width.saturating_sub(size.width) as i32);
    let top = ((mouse.y - y * k) as i32).clamp(area.position.y, area.position.y + area.size.height.saturating_sub(size.height) as i32);
    w.set_position(PhysicalPosition::new(left, top)).map_err(e)?;
    if VIEW.lock().map(|v| v.as_str() != "cmd").unwrap_or(true) {
        if let Ok(mut c) = CORNER.lock() {
            *c = Some((left + size.width as i32, top + size.height as i32));
        }
    }
    Ok(())
}

/// Where floating Remy's bottom-right corner sits (physical pixels), so he stays where he was put.
static CORNER: Mutex<Option<(i32, i32)>> = Mutex::new(None);
/// Floating Remy's current view: mini, hint, med or cmd.
static VIEW: Mutex<String> = Mutex::new(String::new());

/// Floating Remy (the user app): small Remy, Remy with a note beside him, the opened card, or the
/// command bar. Small, note and card keep his bottom-right corner where it was; the command bar
/// opens at the top centre of the screen, and closing it puts Remy back.
fn remy_resize(app: &AppHandle, view: &str) -> Result<(), String> {
    let w = app.get_webview_window("widget").ok_or("Controls unavailable")?;
    let (width, height) = match view {
        "mini" | "rest" | "pebble" | "compact" => (104., 82.),
        "hint" => (360., 150.),
        "med" => (400., 458.),
        "cmd" => (640., 300.),
        _ => return Err("Unknown size".into()),
    };
    let view = if matches!(view, "rest" | "pebble" | "compact") { "mini" } else { view };
    let e = |e: tauri::Error| e.to_string();
    let prev_view = VIEW.lock().map(|v| v.clone()).unwrap_or_default();
    let pos = w.outer_position().map_err(e)?;
    let prev = w.outer_size().map_err(e)?;
    if prev_view != "cmd" && !prev_view.is_empty() {
        if let Ok(mut c) = CORNER.lock() {
            *c = Some((pos.x + prev.width as i32, pos.y + prev.height as i32));
        }
    }
    let screen = if view == "cmd" {
        let p = app.cursor_position().map_err(e)?;
        app.monitor_from_point(p.x, p.y).map_err(e)?.or(w.current_monitor().map_err(e)?)
    } else {
        w.current_monitor().map_err(e)?.or(w.primary_monitor().map_err(e)?)
    };
    let Some(screen) = screen else { return Ok(()) };
    let scale = screen.scale_factor();
    let size = LogicalSize::new(width, height).to_physical::<u32>(scale);
    let area = screen.work_area();
    let (ax, ay, aw, ah) = (area.position.x, area.position.y, area.size.width as i32, area.size.height as i32);
    let (x, y) = if view == "cmd" {
        (ax + (aw - size.width as i32) / 2, ay + (ah as f64 * 0.12) as i32)
    } else {
        let (cx, cy) = CORNER
            .lock()
            .ok()
            .and_then(|c| *c)
            .unwrap_or((ax + aw - (20. * scale) as i32, ay + ah - (16. * scale) as i32));
        (cx - size.width as i32, cy - size.height as i32)
    };
    let x = x.clamp(ax, ax + (aw - size.width as i32).max(0));
    let y = y.clamp(ay, ay + (ah - size.height as i32).max(0));
    w.set_size(size).map_err(e)?;
    w.set_position(PhysicalPosition::new(x, y)).map_err(e)?;
    if let Ok(mut v) = VIEW.lock() {
        *v = view.to_string();
    }
    desk(app, "widget", "view", json!({"view": view}));
    Ok(())
}

/// Opens the command bar ready to type (Ctrl+Alt+Space, the tray, or "Command bar" in the console).
pub fn reveal(app: &AppHandle) {
    if !ready() {
        show_setup(app);
        return;
    }
    let view = if RUNNING.load(Ordering::SeqCst) {
        "compact"
    } else if !with(|s| s.prefs["onboarded"].as_bool().unwrap_or(false)) {
        "welcome"
    } else {
        "compose"
    };
    let _ = resize_widget(app, view, None, None, true);
    if let Some(w) = app.get_webview_window("widget") {
        let _ = w.unminimize();
        let _ = w.show();
        #[cfg(windows)]
        if let Ok(h) = w.hwnd() {
            let _ = crate::input::bring_to_front(h.0 as isize);
        }
        let _ = w.set_focus();
    }
    desk(app, "widget", "focus", json!({"view": view}));
}

pub fn show_console(app: &AppHandle, tab: Option<&str>) {
    if let Some(w) = app.get_webview_window("console") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
    if let Some(tab) = tab {
        desk(app, "console", "navigate", json!({"tab": tab}));
    }
}

/// Before an agent clicks: if the command bar covers that point, it moves to the other end of the
/// screen first (Hover's "uncover").
pub fn uncover(x: i32, y: i32) {
    let Some(app) = APP.get() else { return };
    let Some(w) = app.get_webview_window("widget") else { return };
    if !w.is_visible().unwrap_or(false) {
        return;
    }
    let (Ok(pos), Ok(size), Ok(Some(screen))) = (w.outer_position(), w.outer_size(), w.current_monitor()) else {
        return;
    };
    let pad = (12. * screen.scale_factor()) as i32;
    let inside = x >= pos.x - pad && x <= pos.x + size.width as i32 + pad && y >= pos.y - pad && y <= pos.y + size.height as i32 + pad;
    if !inside {
        return;
    }
    let area = screen.work_area();
    let min = area.position.y + pad;
    let max = (area.position.y + area.size.height as i32 - size.height as i32 - pad).max(min);
    let dest = if y < (min + max) / 2 + size.height as i32 / 2 { max } else { min };
    let _ = w.set_position(PhysicalPosition::new(pos.x, dest));
    std::thread::sleep(std::time::Duration::from_millis(120));
}

/// Opens the windows and wires their events.
pub fn start(app: &AppHandle) {
    let _ = APP.set(app.clone());
    // A live conversation never restarts by itself when Tandem starts (it streams the microphone).
    with(|s| {
        // Builds 103 to 108 saved "Include window images" as off without it doing anything; screenshots
        // were sent anyway. Now the switch is real, so it starts on (as Tandem has always worked) until
        // you choose for yourself.
        if s.prefs.get("pixels_chosen").is_none() {
            s.prefs["pixels"] = json!(true);
            s.prefs["pixels_chosen"] = json!(false);
        }
        if s.prefs["voice"].as_str() == Some("live") {
            s.prefs["voice"] = json!("tandem");
        }
    });
    if let Some(w) = app.get_webview_window("widget") {
        let app2 = app.clone();
        w.on_window_event(move |ev| {
            if let WindowEvent::Focused(false) = ev {
                desk(&app2, "widget", "widget_blur", json!({}));
            }
        });
        let _ = w.hide();
    }
    // Floating Remy and the cursors appear once setup is finished (and straight away for someone
    // already set up).
    apply_ready(app);
    for label in ["console", "confirm"] {
        if let Some(w) = app.get_webview_window(label) {
            let w2: WebviewWindow = w.clone();
            let label = label.to_string();
            let app2 = app.clone();
            w.on_window_event(move |ev| {
                if let WindowEvent::CloseRequested { api, .. } = ev {
                    api.prevent_close();
                    let _ = w2.hide();
                    if label == "confirm" {
                        if let Some(s) = app2.try_state::<Arc<Shared>>() {
                            s.answer(false);
                        }
                        close_review(&app2);
                    }
                }
            });
        }
    }
}

/// A research table as CSV, TSV, JSON or JSON Lines.
fn table_text(t: &Value, format: &str) -> Result<String, String> {
    let rows = t["rows"].as_array().cloned().unwrap_or_default();
    let mut cols: Vec<String> = Vec::new();
    for r in &rows {
        if let Some(o) = r.as_object() {
            for k in o.keys() {
                if !cols.contains(k) {
                    cols.push(k.clone());
                }
            }
        }
    }
    let cell = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        o => o.to_string(),
    };
    Ok(match format {
        "json" => serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())?,
        "ndjson" | "jsonl" => rows.iter().map(|r| r.to_string()).collect::<Vec<_>>().join("\n"),
        "csv" | "tsv" => {
            let sep = if format == "csv" { "," } else { "\t" };
            let esc = |s: String| {
                if format == "csv" && (s.contains(',') || s.contains('"') || s.contains('\n')) {
                    format!("\"{}\"", s.replace('"', "\"\""))
                } else if format == "tsv" {
                    s.replace(['\t', '\n'], " ")
                } else {
                    s
                }
            };
            let mut out = cols.iter().map(|c| esc(c.clone())).collect::<Vec<_>>().join(sep);
            for r in &rows {
                out.push('\n');
                out.push_str(&cols.iter().map(|c| esc(cell(&r[c.as_str()]))).collect::<Vec<_>>().join(sep));
            }
            out
        }
        _ => return Err("Choose CSV, TSV, JSON or JSON Lines".into()),
    })
}

fn arg<'a>(data: &'a Value, key: &str) -> Result<&'a str, String> {
    data[key].as_str().ok_or_else(|| format!("Missing {key}"))
}

/// The voice choice: "tandem" (always-on command listening), "live" (a live two-way conversation,
/// talk.rs) or "text" (no listening).
pub fn set_voice(app: &AppHandle, shared: &Arc<Shared>, choice: &str) {
    with(|s| s.prefs["voice"] = json!(choice));
    match choice {
        "live" => crate::talk::start(app.clone(), shared.clone()),
        "text" => {
            crate::talk::stop();
            if !crate::ears::paused() {
                crate::ears::set_paused(app, true);
            }
        }
        _ => {
            crate::talk::stop();
            if crate::ears::paused() {
                crate::ears::set_paused(app, false);
            }
        }
    }
    prefs_changed(app, shared);
}

/// Learn mode went on or off (from Settings or by voice): the floating Remy shows a red dot while
/// it is on, and Settings shows Stop or Start.
pub fn teach_changed(app: &AppHandle, shared: &Shared) {
    desk(app, "widget", "teach", json!({ "on": crate::teach::active() }));
    both(app, "settings", snapshot(shared));
}

fn prefs_changed(app: &AppHandle, shared: &Shared) {
    save();
    apply_ready(app);
    both(app, "settings", snapshot(shared));
}

#[tauri::command]
pub async fn control(
    window: WebviewWindow,
    app: AppHandle,
    shared: tauri::State<'_, Arc<Shared>>,
    op: String,
    data: Value,
) -> Result<Value, String> {
    let label = window.label().to_string();
    let shared: Arc<Shared> = shared.inner().clone();
    let ok = Ok(json!({}));
    match op.as_str() {
        "snapshot" => Ok(snapshot(&shared)),
        "smoke_ready" | "ui_ack" | "ack" => Ok(json!({"acked": true})),
        "card" => Ok(REVIEW.lock().map(|r| r.clone().unwrap_or(Value::Null)).unwrap_or(Value::Null)),
        "review" => {
            let nonce = arg(&data, "nonce")?;
            let allow = data["allow"] == true;
            let matches = REVIEW.lock().map(|r| r.as_ref().map(|c| c["nonce"] == nonce).unwrap_or(false)).unwrap_or(false);
            if !matches {
                return Err("Approval expired or incorrect".into());
            }
            shared.answer(allow);
            close_review(&app);
            ok
        }
        "show" => {
            let surface = arg(&data, "surface")?;
            match surface {
                "widget" => reveal(&app),
                "console" => show_console(&app, data["tab"].as_str()),
                _ => return Err("Invalid surface".into()),
            }
            ok
        }
        "hide" => {
            window.hide().map_err(|e| e.to_string())?;
            ok
        }
        "quit" => {
            app.exit(0);
            ok
        }
        "stop" => {
            crate::flow::stop_all(&app, &shared);
            close_review(&app);
            both(&app, "halt", json!({"end_voice": false}));
            ok
        }
        "resume" => Err("There is no paused run".into()),
        "mode" => {
            let m = arg(&data, "mode")?;
            if !matches!(m, "drive" | "yolo") {
                return Err("Choose Safety or YOLO".into());
            }
            with(|s| {
                s.mode = m.to_string();
                s.prefs["control_mode"] = json!(m);
                if data["setup"] == true {
                    s.prefs["onboarded"] = json!(true);
                }
            });
            prefs_changed(&app, &shared);
            ok
        }
        "dismiss_intro" => {
            with(|s| s.prefs["onboarded"] = json!(true));
            prefs_changed(&app, &shared);
            ok
        }
        "enable_screen" => {
            with(|s| s.prefs["screen"] = json!(data["screen"].as_bool().unwrap_or(true)));
            prefs_changed(&app, &shared);
            ok
        }
        "select_model" => {
            let field = arg(&data, "field")?;
            let choice = arg(&data, "choice")?;
            if !cfg!(feature = "admin") && field != "voice" {
                return Err("That setting isn't available.".into());
            }
            match (field, choice) {
                ("vessel", "tandem" | "claude" | "codex") => {
                    if choice != "tandem" && crate::plans::find(choice).is_none() {
                        return Err(crate::plans::missing(choice));
                    }
                    with(|s| s.prefs["vessel"] = json!(choice));
                }
                ("codex_model", m) | ("claude_model", m) => {
                    let m = m.trim().to_string();
                    if m.len() > 80 || m.chars().any(|c| !(c.is_ascii_alphanumeric() || "-._:/[]".contains(c))) {
                        return Err("Enter a valid model name".into());
                    }
                    with(|s| s.prefs[field] = json!(m));
                }
                ("voice", "tandem" | "text" | "live") => {
                    set_voice(&app, &shared, choice);
                    return ok;
                }
                _ => return Err("That choice isn't in Tandem yet".into()),
            }
            prefs_changed(&app, &shared);
            ok
        }
        "prefs" => {
            let draft = data["draft"].as_object().ok_or("Missing settings")?.clone();
            with(|s| {
                if let Some(p) = s.prefs.as_object_mut() {
                    let keys: &[&str] = if cfg!(feature = "admin") {
                        &["screen", "incognito_shield", "pixels", "thumbnails", "display_name", "timezone", "onboarded", "claude_model", "codex_model", "reflex", "fast_mouse"]
                    } else {
                        &["screen", "incognito_shield", "pixels", "thumbnails", "display_name", "timezone", "onboarded", "reflex",
                          "setup_done", "eats", "heard_from", "language", "talk_back", "hold_to_talk", "remy_voice", "mic", "log", "fast_mouse"]
                    };
                    for k in keys.iter().copied() {
                        if let Some(v) = draft.get(k) {
                            p.insert(k.to_string(), v.clone());
                        }
                    }
                    if !cfg!(feature = "admin") && draft.get("setup_done").and_then(Value::as_bool) == Some(true) {
                        crate::auth::save_setup_done();
                    }
                    if draft.contains_key("pixels") {
                        p.insert("pixels_chosen".into(), json!(true));
                    }
                    if let Some(v) = draft.get("vessel").and_then(|v| v.as_str()).filter(|v| cfg!(feature = "admin") && matches!(*v, "tandem" | "claude" | "codex")) {
                        p.insert("vessel".into(), json!(v));
                    }
                }
            });
            prefs_changed(&app, &shared);
            ok
        }
        // A short line Remy says aloud on the setup screens (after signing in; talk_back is respected).
        "say" => {
            let text: String = data["text"].as_str().unwrap_or("").chars().take(200).collect();
            if !text.trim().is_empty() && crate::auth::signed_in() {
                crate::speak::say(&shared.cfg, &text);
            }
            ok
        }
        // Learn mode (teach.rs): on while the person clicks through an app; not kept across restarts.
        "teach" => {
            let on = data["on"].as_bool().unwrap_or(!crate::teach::active());
            let said = crate::teach::set(on);
            crate::ui::pill(&app, if on { "agents" } else { "done" }, &said, if on { 1 } else { 0 });
            teach_changed(&app, &shared);
            Ok(json!({ "on": crate::teach::active(), "said": said }))
        }
        "ears_toggle" => {
            if crate::talk::active() {
                set_voice(&app, &shared, "tandem");
                return Ok(json!({"listening": true}));
            }
            let pause = !crate::ears::paused();
            crate::ears::set_paused(&app, pause);
            with(|s| s.prefs["voice"] = json!(if pause { "text" } else { "tandem" }));
            prefs_changed(&app, &shared);
            Ok(json!({"listening": !pause}))
        }
        "run" => {
            let id = arg(&data, "id")?.to_string();
            let goal = arg(&data, "goal")?.trim().to_string();
            if goal.is_empty() {
                return Err("Type a request".into());
            }
            if let Ok(mut g) = WIDGET_REQ.lock() {
                *g = Some(id.clone());
            }
            crate::vocab::learn_typed(&goal);
            // The bar folds to its small pill before the first screenshot.
            if label == "widget" {
                let _ = resize_widget(&app, "compact", None, None, false);
            }
            let (app2, shared2) = (app.clone(), shared.clone());
            let (outcome, msg) = tauri::async_runtime::spawn_blocking(move || {
                std::thread::sleep(std::time::Duration::from_millis(150));
                crate::flow::job_text_outcome(&app2, &shared2, goal)
            })
            .await
            .map_err(|e| e.to_string())?;
            match outcome {
                "error" => Err(msg),
                "stopped" => Err("Stopped".into()),
                _ => Ok(json!({"answer": if msg.trim().is_empty() { "Done".to_string() } else { msg }, "req_id": id})),
            }
        }
        "conversation" => Ok(with(|s| {
            json!(s.chats.iter().find(|c| c.0 == s.active).map(|c| c.1.clone()).unwrap_or_default())
        })),
        "chat_index" => Ok(chat_index()),
        "new_chat" | "switch_chat" | "clear_chat" => {
            if RUNNING.load(Ordering::SeqCst) {
                return Err("Finish the current task first".into());
            }
            with(|s| match op.as_str() {
                "new_chat" => {
                    let id = s.chats.iter().map(|c| c.0).max().unwrap_or(0) + 1;
                    let active = s.active;
                    s.chats.retain(|c| !c.1.is_empty() || c.0 == active);
                    s.chats.retain(|c| !c.1.is_empty());
                    s.chats.push((id, vec![]));
                    s.active = id;
                }
                "switch_chat" => {
                    if let Some(id) = data["id"].as_i64().filter(|id| s.chats.iter().any(|c| c.0 == *id)) {
                        s.active = id;
                        let active = s.active;
                        s.chats.retain(|c| !c.1.is_empty() || c.0 == active);
                    }
                }
                _ => {
                    let active = s.active;
                    if let Some(c) = s.chats.iter_mut().find(|c| c.0 == active) {
                        c.1.clear();
                    }
                }
            });
            save();
            let mut index = chat_index();
            index["action"] = json!(op);
            both(&app, "chat_changed", index);
            ok
        }
        "history" => Ok(with(|s| json!(s.journal.iter().collect::<Vec<_>>()))),
        "clear" => {
            with(|s| s.journal.clear());
            save();
            ok
        }
        "workflows" => {
            let cfg = shared.cfg.clone();
            tauri::async_runtime::spawn_blocking(move || crate::workflows::list(&cfg)).await.map_err(|e| e.to_string())
        }
        "datasets" => Ok(with(|s| json!(s.tables.clone()))),
        "forget_datasets" => {
            with(|s| s.tables.clear());
            Ok(json!({"cleared": true}))
        }
        "research" => {
            let body = json!({
                "query": arg(&data, "query")?, "mode": data["mode"].as_str().unwrap_or("auto"),
                "limit": data["limit"].as_u64().unwrap_or(5), "columns": data["columns"].as_str().unwrap_or(""),
            });
            let cfg = shared.cfg.clone();
            let v = tauri::async_runtime::spawn_blocking(move || crate::brain::collect(&cfg, &body))
                .await
                .map_err(|e| e.to_string())??;
            let rows = v["rows"].as_array().cloned().unwrap_or_default();
            if rows.is_empty() {
                return Err("No rows came back. Try other words or a public page.".into());
            }
            let table = with(|s| {
                s.serial += 1;
                let t = json!({
                    "id": format!("table-{}", s.serial), "serial": s.serial, "origin": "local",
                    "mode": v["mode"].as_str().unwrap_or("search"), "rows": rows, "pages": v["pages"],
                    "summary": v["summary"].as_str().unwrap_or(""), "query": data["query"],
                });
                s.tables.push(t.clone());
                let extra = s.tables.len().saturating_sub(5);
                s.tables.drain(..extra);
                t
            });
            desk(&app, "console", "dataset", table.clone());
            if let Some(sum) = table["summary"].as_str().filter(|x| !x.is_empty()) {
                desk(&app, "console", "research_summary", json!({"id": table["id"], "summary": sum}));
            }
            Ok(table)
        }
        "export" => {
            let format = arg(&data, "format")?;
            let (name, body) = if let Some(id) = data["id"].as_str() {
                let t = with(|s| s.tables.iter().find(|t| t["id"] == id).cloned()).ok_or("That table is gone")?;
                (format!("tandem-research-{}", t["serial"]), table_text(&t, format)?)
            } else if format == "jsonl" {
                let lines = with(|s| s.journal.iter().map(|r| r.to_string()).collect::<Vec<_>>().join("\n"));
                ("tandem-activity".to_string(), lines)
            } else {
                return Err("Choose a table to export".into());
            };
            let ext = match format { "csv" => "csv", "tsv" => "tsv", "json" => "json", _ => "jsonl" };
            let dir = std::env::var_os("USERPROFILE").map(|h| std::path::PathBuf::from(h).join("Downloads")).ok_or("No Downloads folder")?;
            let _ = std::fs::create_dir_all(&dir);
            let path = dir.join(format!("{name}-{}.{ext}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)));
            std::fs::write(&path, body).map_err(|e| e.to_string())?;
            Ok(json!({"path": path.to_string_lossy()}))
        }
        "memory" => {
            let q = arg(&data, "query")?.trim().to_string();
            if data["save"] == true {
                if q.is_empty() {
                    return Err("Write something to remember".into());
                }
                let id = with(|s| {
                    let id = s.notes.iter().filter_map(|n| n["id"].as_i64()).max().unwrap_or(0) + 1;
                    s.notes.push(json!({"id": id, "body": q, "at": now(), "score": 0.0}));
                    id
                });
                save();
                Ok(json!({"id": id, "saved": true}))
            } else {
                let ql = q.to_lowercase();
                let matches: Vec<Value> = with(|s| {
                    s.notes
                        .iter()
                        .rev()
                        .filter(|n| ql.is_empty() || n["body"].as_str().unwrap_or("").to_lowercase().contains(&ql))
                        .take(50)
                        .cloned()
                        .collect()
                });
                Ok(json!({"matches": matches}))
            }
        }
        "forget" => {
            let id = data["id"].as_i64().ok_or("Choose a note")?;
            with(|s| s.notes.retain(|n| n["id"].as_i64() != Some(id)));
            save();
            ok
        }
        "open_chat_link" => {
            let url = arg(&data, "url")?;
            if !(url.starts_with("https://") || url.starts_with("http://")) || url.len() > 2048 {
                return Err("Choose a web link".into());
            }
            crate::web::open_url(url)?;
            ok
        }
        "widget_size" => {
            with(|s| {
                if data["reset"] == true {
                    s.width = None;
                } else if let Some(wd) = data["width"].as_u64() {
                    s.width = Some(wd.clamp(316, 640));
                }
            });
            save();
            resize_widget(&app, "controls", None, None, data["reset"] == true)?;
            ok
        }
        "resize_widget" => {
            let height = data["height"].as_u64();
            if height.is_none() || !RUNNING.load(Ordering::SeqCst) {
                resize_widget(&app, arg(&data, "view")?, data["width"].as_u64(), height, false)?;
            }
            ok
        }
        "move_widget" => {
            move_widget(&app, data["x"].as_f64().ok_or("Missing x")?, data["y"].as_f64().ok_or("Missing y")?)?;
            ok
        }
        "focus_command" => {
            reveal(&app);
            ok
        }
        "permission" | "reveal_app" | "enable_screen_pixels" => ok,
        "sign_in" => {
            crate::auth::sign_in_web(data["with"].as_str() != Some("web"));
            ok
        }
        "email_code" => {
            let email = arg(&data, "email")?.to_string();
            tauri::async_runtime::spawn_blocking(move || crate::auth::email_send(&email)).await.map_err(|e| e.to_string())??;
            Ok(json!({"sent": true}))
        }
        "email_verify" => {
            let email = arg(&data, "email")?.to_string();
            let code = arg(&data, "code")?.to_string();
            tauri::async_runtime::spawn_blocking(move || crate::auth::email_verify(&email, &code)).await.map_err(|e| e.to_string())??;
            Ok(crate::auth::account())
        }
        "sign_out" => {
            crate::auth::sign_out();
            ok
        }
        "account" => Ok(crate::auth::account()),
        "open_site" => {
            // Only Tandem's own pages: plans, terms, privacy.
            let page = match arg(&data, "page")? {
                "plans" => "/plans",
                "terms" => "/terms",
                "privacy" => "/privacy",
                _ => return Err("Unknown page".into()),
            };
            crate::web::open_url(&format!("{}{}", crate::server::base(), page))?;
            ok
        }
        "chrome_setup" => {
            crate::chrome_setup::setup_now(&app);
            ok
        }
        // Setup's "Make Chrome fast": close Chrome, copy the profiles, reopen it, one step at a time.
        "chrome_fast_setup" => {
            let a = app.clone();
            std::thread::spawn(move || {
                let step = |n: u8| desk(&a, "console", "chrome_step", json!({ "step": n }));
                match crate::chrome_debug::set_up_steps(step) {
                    Ok(()) => desk(&a, "console", "chrome_step", json!({ "step": 4 })),
                    Err(e) => desk(&a, "console", "chrome_step", json!({ "step": 0, "error": e })),
                }
            });
            Ok(json!({ "started": true }))
        }
        "chrome_fast_skip" => {
            crate::chrome_debug::decline();
            ok
        }
        // Setup's volume check: the speaker level, and one click to set it to 50% (unmuted).
        "volume" => {
            let (pct, muted) = crate::audio::get()?;
            Ok(json!({ "pct": if muted { 0 } else { pct }, "muted": muted }))
        }
        "volume_set" => {
            let pct = data["pct"].as_u64().unwrap_or(50).min(100) as u8;
            crate::audio::set(pct)?;
            Ok(json!({ "pct": pct }))
        }
        // Setup's "tell me out loud": listens for a few seconds and returns what was said.
        "hear" => {
            let secs = data["seconds"].as_u64().unwrap_or(4).clamp(2, 8);
            let cfg = shared.cfg.clone();
            let text = tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
                let rec = crate::voice::Recorder::start(|_| {})?;
                std::thread::sleep(std::time::Duration::from_secs(secs));
                let wav = rec.stop()?;
                crate::brain::transcribe(&cfg, wav)
            })
            .await
            .map_err(|e| e.to_string())??;
            Ok(json!({ "text": text }))
        }
        "telegram_link" => {
            let token = arg(&data, "bot")?.trim().to_string();
            let (a, sh) = (app.clone(), shared.clone());
            tauri::async_runtime::spawn_blocking(move || crate::telegram::link(a, sh, &token)).await.map_err(|e| e.to_string())??;
            Ok(json!({"waiting": true}))
        }
        "remy_view" => {
            let view = arg(&data, "view")?.to_string();
            remy_resize(&app, &view)?;
            ok
        }
        "login_state" => Ok(json!({})),
        "auth_status" if !cfg!(feature = "admin") => Ok(json!({"accounts": {}, "profiles": {}, "offline": false})),
        "login" | "setup_guide" | "list_models" if !cfg!(feature = "admin") => Err("That setting isn't available.".into()),
        "auth_status" => {
            let accounts = tauri::async_runtime::spawn_blocking(|| {
                json!({"claude": {"state": crate::plans::state("claude")}, "codex": {"state": crate::plans::state("codex")}})
            })
            .await
            .map_err(|e| e.to_string())?;
            Ok(json!({"accounts": accounts, "profiles": {}, "offline": false}))
        }
        "login" => {
            let name = match arg(&data, "name")? {
                "claude" => "claude",
                "codex" => "codex",
                _ => return Err("Choose Claude or ChatGPT".into()),
            };
            tauri::async_runtime::spawn_blocking(move || crate::plans::sign_in(name))
                .await
                .map_err(|e| e.to_string())??;
            if crate::plans::state(name) != "subscription" {
                return Err("Sign-in didn't finish. Try again, and close the window when it says you're signed in.".into());
            }
            Ok(json!({"signed_in": true}))
        }
        "setup_guide" => {
            let url = match arg(&data, "name")? {
                "claude" => "https://code.claude.com/docs/en/setup",
                _ => "https://developers.openai.com/codex/cli",
            };
            crate::web::open_url(url)?;
            ok
        }
        "list_models" => Ok(json!({"models": []})),
        "bridge" => crate::bridge::set(&app, &shared, &data),
        "client_command" => {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            Ok(json!({"command": exe.to_string_lossy(), "args": ["mcp"]}))
        }
        o if o.starts_with("voice_") || o.starts_with("direct_") || o.contains("fish") || o == "list_voices" || o == "preview_voice" => {
            Err("Live voice isn't part of Tandem. Tandem listens with its own microphone.".into())
        }
        _ => Err(format!("{op} isn't in Tandem yet")),
    }
}
