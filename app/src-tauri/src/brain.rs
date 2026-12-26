// Talks to Tandem's server (api/ in this repo). The server holds the AI and speech keys and
// does the thinking: transcribe, plan the job, and choose each agent's next action.
use crate::config::Config;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Whether the server's AI can see screenshots. Learned from the server's replies; until then we
/// assume it can. A text-only model never sees a picture, so taking and uploading one is wasted time.
pub static VISION: AtomicBool = AtomicBool::new(true);

/// Routine screenshots: only when the server's AI can see them AND "Include window images" is on
/// (Connections page, Desktop access). With it off, the planner and Decision 2 get no screenshot,
/// and an agent takes one only when the labels aren't enough to act (see agents.rs, want_shot).
pub fn vision() -> bool {
    VISION.load(Ordering::Relaxed) && crate::hover::pixels()
}

/// Whether the server's AI can see screenshots at all (for the screenshots an agent needs to act).
pub fn server_vision() -> bool {
    VISION.load(Ordering::Relaxed)
}

/// One shared client, so the secure connection to the server is reused instead of being set
/// up again for every request (that setup costs a few hundred milliseconds each time).
fn client() -> Result<&'static reqwest::blocking::Client, String> {
    static CLIENT: std::sync::OnceLock<reqwest::blocking::Client> = std::sync::OnceLock::new();
    if let Some(c) = CLIENT.get() {
        return Ok(c);
    }
    let c = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(90))
        .connect_timeout(Duration::from_secs(8))
        .tcp_nodelay(true)
        .pool_idle_timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| e.to_string())?;
    Ok(CLIENT.get_or_init(|| c))
}

static LAST_WARM: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// Wakes the server functions and opens the connection while you are still talking, so the
/// first real request doesn't pay for a cold start.
pub fn warm(cfg: &Config) {
    if let Ok(mut last) = LAST_WARM.lock() {
        if matches!(*last, Some(t) if t.elapsed() < Duration::from_secs(45)) {
            return;
        }
        *last = Some(std::time::Instant::now());
    }
    for path in ["/api/plan", "/api/step", "/api/transcribe", "/api/voice-token", "/api/memory", "/api/whisper"] {
        let Ok(u) = url(cfg, path) else { return };
        std::thread::spawn(move || {
            if let Ok(c) = client() {
                let _ = c
                    .post(u)
                    .header("x-warm", "1")
                    .body("{}")
                    .send();
            }
        });
    }
}

/// The date and time on this PC, like "Sunday 20 December 2026, 14:05".
pub fn local_now() -> String {
    #[cfg(windows)]
    {
        // SAFETY: GetLocalTime only fills in and returns a SYSTEMTIME.
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
        const MONTHS: [&str; 12] = [
            "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
        ];
        let day = DAYS.get(usize::from(t.wDayOfWeek)).copied().unwrap_or("");
        let month = MONTHS.get(usize::from(t.wMonth).saturating_sub(1)).copied().unwrap_or("");
        format!("{day} {} {month} {}, {:02}:{:02}", t.wDay, t.wYear, t.wHour, t.wMinute)
    }
    #[cfg(not(windows))]
    {
        let (year, month, day, wd, hour, minute) = crate::shell::local_tm();
        const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
        const MONTHS: [&str; 12] = [
            "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
        ];
        let d = DAYS.get(usize::from(wd)).copied().unwrap_or("");
        let m = MONTHS.get(usize::from(month).saturating_sub(1)).copied().unwrap_or("");
        format!("{d} {day} {m} {year}, {hour:02}:{minute:02}")
    }
}

/// Shown when this copy of the app was built without its server settings (see server.rs).
pub const NO_KEY: &str = "This copy of Tandem can't reach its server. Download Tandem again from the website and reinstall it.";

/// Shown while the public app is not signed in yet (auth.rs opens the sign-in page).
pub const SIGNED_OUT: &str = "Sign in to start: Tandem's window is open on the sign-in step.";

/// The full address for a server path. The address comes from server.rs, so a domain move the
/// server announced is followed right away.
fn url(_cfg: &Config, path: &str) -> Result<String, String> {
    if !crate::server::ready() {
        return Err(NO_KEY.into());
    }
    if !crate::auth::signed_in() {
        crate::auth::need_sign_in();
        return Err(SIGNED_OUT.into());
    }
    Ok(format!("{}{}", crate::server::base(), path))
}

fn check(r: reqwest::blocking::Response) -> Result<reqwest::blocking::Response, String> {
    if r.status().is_success() {
        Ok(r)
    } else {
        let code = r.status();
        let path = r.url().path().to_string();
        let body: String = r.text().unwrap_or_default().chars().take(300).collect();
        crate::auth::on_status(code.as_u16(), &body);
        // The server's own words go into tandem.log, so the real cause can be read afterwards.
        crate::live::note(&format!("server error on {path}: {code}: {body}"));
        Err(format!("server said {code}: {body}"))
    }
}

/// A failure worth trying again: the connection dropped or timed out, or the server or its AI had a
/// passing problem (a 5xx or 429 answer, a dropped model connection, an answer that was not JSON).
fn transient(e: &str) -> bool {
    let e = e.to_lowercase();
    e.starts_with("timed out")
        || e.starts_with("could not connect")
        || e.starts_with("request failed")
        || e.contains("server said 5")
        || e.contains("server said 429")
        || e.contains("connection")
        || e.contains("dns error")
        || e.contains("no such host")
        || e.contains("fetch failed")
        || e.contains("did not answer")
        || e.contains("error decoding response body")
}

/// Runs a server call, and tries it again (up to `tries` times in all, with a short pause) when it
/// failed for a passing reason, instead of ending the whole run on one dropped connection.
fn retry<T>(what: &str, tries: usize, mut call: impl FnMut() -> Result<T, String>) -> Result<T, String> {
    let mut n = 0;
    loop {
        n += 1;
        match call() {
            Ok(v) => {
                if n > 1 {
                    crate::live::note(&format!("{what} worked on try {n}"));
                }
                return Ok(v);
            }
            Err(e) if n < tries && transient(&e) => {
                crate::live::note(&format!(
                    "{what} failed ({}), trying again ({} of {tries})",
                    e.chars().take(200).collect::<String>(),
                    n + 1
                ));
                std::thread::sleep(Duration::from_millis(1200 * n as u64));
            }
            Err(e) => {
                crate::live::note(&format!("{what} failed: {}", e.chars().take(300).collect::<String>()));
                return Err(e);
            }
        }
    }
}

#[derive(Deserialize)]
struct Heard {
    #[serde(default)]
    text: String,
}

pub fn transcribe(cfg: &Config, wav: Vec<u8>) -> Result<String, String> {
    let r = client()?
        .post(url(cfg, "/api/transcribe")?)
        .headers(crate::auth::headers())
        .header("content-type", "audio/wav")
        .body(wav)
        .send()
        .map_err(|e| e.to_string())?;
    let h: Heard = check(r)?.json().map_err(|e| e.to_string())?;
    Ok(h.text.trim().to_string())
}

/// The careful final listen: Whisper on the server hears one stretch of speech again. `prompt`
/// lists words to expect (the wake word, app names). Errors when the server has no Whisper key.
pub fn whisper(cfg: &Config, wav: Vec<u8>, prompt: &str) -> Result<String, String> {
    let prompt: String = prompt
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | ',' | '.' | '\'' | '-'))
        .take(500)
        .collect();
    let r = client()?
        .post(url(cfg, "/api/whisper")?)
        .headers(crate::auth::headers())
        .header("content-type", "audio/wav")
        .header("x-tandem-prompt", prompt)
        .timeout(Duration::from_secs(6))
        .body(wav)
        .send()
        .map_err(|e| why(&e))?;
    let h: Heard = check(r)?.json().map_err(|e| e.to_string())?;
    Ok(h.text.trim().to_string())
}

#[derive(Deserialize)]
struct VoiceToken {
    #[serde(default)]
    token: String,
}

/// A short-lived key for streaming the microphone straight to the speech service.
/// A request error with its real cause ("timed out", "dns error"...), not just "error sending request".
fn why(e: &reqwest::Error) -> String {
    use std::error::Error;
    let mut out = if e.is_timeout() {
        "timed out".to_string()
    } else if e.is_connect() {
        "could not connect".to_string()
    } else {
        "request failed".to_string()
    };
    let mut src = e.source();
    while let Some(s) = src {
        out.push_str(&format!(": {s}"));
        src = s.source();
    }
    out
}

/// A live two-way voice session from the Tandem server (api/_live.js): the service, its address
/// with a one-use pass, and the setup to send. Err with the server's reason when it is off.
pub fn live_voice(cfg: &Config) -> Result<serde_json::Value, String> {
    let r = client()?
        .post(url(cfg, "/api/live-voice")?)
        .headers(crate::auth::headers())
        .timeout(Duration::from_secs(15))
        .body("{}")
        .send()
        .map_err(|e| why(&e))?;
    let status = r.status().as_u16();
    let v: serde_json::Value = r.json().unwrap_or(serde_json::Value::Null);
    if status == 404 {
        return Err("the Tandem server doesn't have live voice yet (it updates when main is pushed)".into());
    }
    if !(200..300).contains(&status) {
        return Err(v["error"].as_str().unwrap_or("the server said no").to_string());
    }
    Ok(v)
}

pub fn voice_token(cfg: &Config) -> Result<String, String> {
    let r = client()?
        .post(url(cfg, "/api/voice-token")?)
        .headers(crate::auth::headers())
        .timeout(Duration::from_secs(8))
        .body("{}")
        .send()
        .map_err(|e| why(&e))?;
    let t: VoiceToken = check(r)?.json().map_err(|e| e.to_string())?;
    if t.token.is_empty() {
        return Err("no voice token".into());
    }
    Ok(t.token)
}

#[derive(Serialize)]
pub struct PlanRequest {
    pub transcript: String,
    pub foreground: String,
    pub windows: Vec<String>,
    pub ui_tree: String,
    pub screenshot_jpeg_b64: Option<String>,
    /// The last few lines of the conversation, oldest first.
    pub previous: Vec<String>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct AgentSpec {
    #[serde(default)]
    pub name: String,
    /// Part of the title of the window this agent works in.
    #[serde(default)]
    pub window: String,
    /// What to start if that window isn't open (e.g. "notepad", "https://...").
    #[serde(default)]
    pub launch: Option<String>,
    #[serde(default)]
    pub goal: String,
    /// quick | standard | deep for a research agent (the goal starts with "RESEARCH:").
    #[serde(default)]
    pub mode: Option<String>,
    /// The name of the agent this one waits for; it starts after that one and gets its result.
    #[serde(default)]
    pub depends_on: Option<String>,
    /// The person's corrections and past playbooks that match this job, from memory.
    #[serde(default)]
    pub guide: Option<String>,
    /// The playbooks in `guide`, so the run's result can be credited to them.
    #[serde(default)]
    pub playbook_ids: Vec<i64>,
    /// The agent's first move, chosen by the planner when it needs no control from the list (a
    /// shortcut, or typing into the box that has the focus), so it is done with no extra AI call.
    #[serde(default)]
    pub first: Option<Action>,
    /// A research job the server does itself (search and read on the server, no browser).
    #[serde(default)]
    pub server: bool,
    /// The how-to question the planner had searched on the web before this agent started, and how it
    /// went: "web" (steps found now, in `guide`), "saved" (steps from an earlier search), "none".
    #[serde(default)]
    pub lookup: Option<String>,
    #[serde(default)]
    pub looked_up: Option<String>,
    /// Text handed over by the agent this one waited for (the research summary). Set by the app,
    /// or by the server when it did the research itself.
    #[serde(default, skip_serializing)]
    pub attached: Option<String>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct Plan {
    /// A short spoken/text reply shown in the pill.
    #[serde(default)]
    pub say: String,
    /// Something to open right away (a website, program or file), no agent needed.
    #[serde(default)]
    pub open: Option<String>,
    #[serde(default)]
    pub agents: Vec<AgentSpec>,
    /// Can the server's AI see screenshots?
    #[serde(default)]
    pub vision: Option<bool>,
    /// How long the AI itself took to plan, as the server measured it.
    #[serde(default)]
    pub model_ms: Option<u64>,
}

pub fn plan(cfg: &Config, req: &PlanRequest) -> Result<Plan, String> {
    // A plan normally comes back in 1 to 4 seconds; one that hangs is dropped and asked again
    // (the timing log once showed a 43 second wait). Web research answers take longer.
    let secs = 30;
    // Three tries: a dropped connection or a name lookup that fails once (seen as "dns error" on the
    // first job after the PC woke) gets a second and third chance a moment later.
    let p: Plan = retry("planning", 3, || post_json(cfg, "/api/plan", &with_about(req), secs)?.json().map_err(|e| e.to_string()))?;
    if let Some(v) = p.vision {
        VISION.store(v, Ordering::Relaxed);
    }
    Ok(p)
}

/// The system this copy of Tandem runs on, like "Windows 11, version 24H2 (OS build 26100.2605)",
/// "macOS 15.2 on Apple silicon" or "Ubuntu 24.04 LTS (GNOME, wayland)". Read once and sent with every
/// plan, step and how-to lookup, so web searches and moves fit this system (Windows 10 and 11 differ,
/// and a Mac uses Cmd where Windows uses Ctrl).
pub fn system_name() -> String {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(read_system).clone()
}

fn read_system() -> String {
    #[cfg(windows)]
    {
        crate::direct::read_version().unwrap_or_else(|| "Windows".into())
    }
    #[cfg(target_os = "macos")]
    {
        let v = std::process::Command::new("sw_vers")
            .arg("-productVersion")
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|v| !v.is_empty());
        let chip = if std::env::consts::ARCH == "aarch64" { "Apple silicon" } else { "Intel" };
        match v {
            Some(v) => format!("macOS {v} on {chip}"),
            None => format!("macOS on {chip}"),
        }
    }
    #[cfg(target_os = "linux")]
    {
        let name = std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|t| {
                t.lines()
                    .find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_string()))
            })
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Linux".into());
        let desk = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
        let extra: Vec<String> = [desk, session].into_iter().filter(|s| !s.trim().is_empty()).collect();
        if extra.is_empty() {
            name
        } else {
            format!("{name} ({})", extra.join(", "))
        }
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        std::env::consts::OS.to_string()
    }
}

/// The request with the person's own notes ("about you") added, read fresh for every call so an
/// edit in the Agents window counts at once.
fn with_about<T: Serialize>(req: &T) -> serde_json::Value {
    let mut v = serde_json::to_value(req).unwrap_or(serde_json::Value::Null);
    // The PC's own date and time, so "today's date" is never guessed by the AI.
    if let Some(o) = v.as_object_mut() {
        o.insert("now".into(), serde_json::Value::String(local_now()));
        o.insert("os".into(), serde_json::Value::String(system_name()));
    }
    if let (Some(o), Some(a)) = (v.as_object_mut(), crate::sched::about_text()) {
        o.insert("about".into(), serde_json::Value::String(a));
    }
    v
}

#[derive(Serialize)]
pub struct StepRequest<'a> {
    pub agent: &'a str,
    pub goal: &'a str,
    pub window_title: &'a str,
    pub ui_tree: &'a str,
    pub history: &'a [String],
    pub screenshot_jpeg_b64: Option<String>,
    pub steps_left: usize,
    /// quick | standard | deep when researching.
    pub mode: Option<&'a str>,
    /// Research progress: sources read, the target, what is covered.
    pub research: Option<String>,
    /// Corrections and playbooks from memory.
    pub guide: Option<&'a str>,
    /// The agent's own checklist, with which items are done.
    pub checklist: Option<String>,
    /// Text handed over by an earlier agent, typed with "{{ATTACHED}}".
    pub attached: Option<&'a str>,    /// "desktop" when the controls are agent-desktop references, "browser" for agent-browser.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub driver: Option<&'a str>,
    /// Names of saved secrets the agent may type with {{secret:NAME}} (never their values).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secrets: Option<String>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct Action {
    /// invoke | click | double_click | right_click | scroll | type | key | focus | point | drag | os | look | wait | done | ask | fail
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub id: Option<usize>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub keys: Option<String>,
    /// Sending, paying, deleting, publishing, installing: ask the person first.
    #[serde(default)]
    pub risky: bool,
    /// Short label shown next to the agent's cursor ("typing the title").
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub question: Option<String>,
    /// A point in the screenshot (for clicks and scrolls on things with no control id).
    #[serde(default)]
    pub x: Option<i32>,
    #[serde(default)]
    pub y: Option<i32>,
    /// up | down | left | right, for scroll.
    #[serde(default)]
    pub direction: Option<String>,
    /// How many wheel notches to scroll.
    #[serde(default)]
    pub amount: Option<i32>,
    /// Where a drag ends: a control, or a point.
    #[serde(default)]
    pub to_id: Option<usize>,
    #[serde(default)]
    pub x2: Option<i32>,
    #[serde(default)]
    pub y2: Option<i32>,
    /// Follow-up actions that run straight after this one without looking again (key, type,
    /// scroll, wait), so a whole "go to the address bar, type it, press enter" is one step.
    #[serde(default)]
    pub then: Vec<Action>,
    /// When this move (with its follow-ups) certainly completes the goal: one sentence on what is
    /// then on screen. Tandem does the move, checks the screen changed and ends the job there,
    /// with no extra round trip to the AI just to say "done".
    #[serde(default)]
    pub finish: Option<String>,
    /// The agent's own short running note (what it is looking for, what it found or ruled out).
    #[serde(default)]
    pub note: Option<String>,
    /// On the first step: the separate parts of the goal, kept as the agent's checklist.
    #[serde(default)]
    pub subtasks: Vec<String>,
    /// The number (from 1) of a checklist item just finished.
    #[serde(default)]
    pub subtask_done: Option<usize>,
    /// Can the server's AI see screenshots?
    #[serde(default)]
    pub vision: Option<bool>,
    /// For kind "os": the computer job (make_folder, make_file, rename, move, copy, list, open,
    /// open_app, sysinfo), done silently with PowerShell.
    #[serde(default)]
    pub op: Option<String>,
    /// For kind "os": the file, folder or app it works on.
    #[serde(default)]
    pub path: Option<String>,
    /// For kind "os": the new name (rename) or where it goes (move, copy).
    #[serde(default)]
    pub dest: Option<String>,
    /// The control to act on, as an agent-desktop or agent-browser reference ("@s8f3:e8", "@e3").
    #[serde(default, rename = "ref")]
    pub ref_id: Option<String>,
    /// A value to set or select.
    #[serde(default)]
    pub value: Option<String>,
    /// A web address to open (browser driver).
    #[serde(default)]
    pub url: Option<String>,
    /// How long the AI itself took for this answer, as the server measured it.
    #[serde(default)]
    pub model_ms: Option<u64>,
}

/// A planned first move that is safe to do without reading the window's controls: a shortcut, with up
/// to three follow-ups that press keys, type into what has the focus or wait, nothing risky, no control id, point or reference.
pub fn first_ok(a: &Action) -> bool {
    let plain = |x: &Action| {
        matches!(x.kind.as_str(), "key" | "type" | "wait")
            && !x.risky
            && x.id.is_none()
            && x.x.is_none()
            && x.y.is_none()
            && x.to_id.is_none()
            && x.ref_id.is_none()
            && (x.kind != "key" || x.keys.as_deref().is_some_and(|k| !k.trim().is_empty()))
            && (x.kind != "type" || x.text.as_deref().is_some_and(|t| !t.is_empty()))
    };
    // The whole simple job in one answer: a key or typing first, then up to 8 more keys, typing and
    // waits, all done back to back with no AI call in between.
    plain(a) && matches!(a.kind.as_str(), "key" | "type") && a.then.len() <= 8 && a.then.iter().all(|t| plain(t) && t.then.is_empty())
}

pub fn step(cfg: &Config, req: &StepRequest) -> Result<Action, String> {
    let a: Action = retry(&format!("{}: asking the AI for the next step", req.agent), 3, || {
        // A step takes 1 to 3 seconds; one that hangs is dropped and asked again.
        post_json(cfg, "/api/step", &with_about(req), 25)?.json().map_err(|e| e.to_string())
    })?;
    if let Some(v) = a.vision {
        VISION.store(v, Ordering::Relaxed);
    }
    Ok(a)
}

/// Saves a finished job to the server's memory database. Fire and forget: if there is no database,
/// or the server is slow, the person never notices.
/// The spoken reply as it arrives (raw 16-bit mono audio at 24 kHz), to be played while it comes.
pub fn speech_stream(cfg: &Config, text: &str) -> Result<reqwest::blocking::Response, String> {
    let r = client()?
        .post(url(cfg, "/api/speak")?)
        .headers(crate::auth::headers())
        .timeout(Duration::from_secs(30))
        .json(&serde_json::json!({ "text": text, "voice": crate::hover::pref_str("remy_voice") }))
        .send()
        .map_err(|e| why(&e))?;
    check(r)
}

/// What any Tandem PC already learned about an app (menus, shortcuts, help tips), from the shared
/// table in Supabase. None when nobody has, or the server can't say within a few seconds.
pub fn app_knowledge(cfg: &Config, app: &str, version: &str, lang: &str) -> Option<serde_json::Value> {
    let body = serde_json::json!({ "op": "app_get", "app": app, "version": version, "lang": lang, "install_id": cfg.install_id });
    let v: serde_json::Value = post_json(cfg, "/api/memory", &body, 4).ok()?.json().ok()?;
    if v.get("found").and_then(|f| f.as_bool()) == Some(true) {
        v.get("knowledge").cloned()
    } else {
        None
    }
}

pub fn remember(cfg: &Config, record: serde_json::Value) {
    // A finished run is also turned into a playbook on the server, which takes a model call.
    log(cfg, "run", record, 40);
}

/// Sends one record to the memory database without waiting (op: run, step, tasks, app, feedback,
/// correction). The install id is added. If there is no database, or the server is slow, nobody notices.
pub fn log(cfg: &Config, op: &str, mut record: serde_json::Value, secs: u64) {
    let Ok(u) = url(cfg, "/api/memory") else { return };
    if let Some(o) = record.as_object_mut() {
        o.insert("op".into(), serde_json::Value::from(op));
        o.insert("install_id".into(), serde_json::Value::from(cfg.install_id.clone()));
    }
    let auth = crate::auth::headers();
    let op = op.to_string();
    std::thread::spawn(move || {
        let Ok(c) = client() else { return };
        // Still fire and forget, but a save that did not work is written to tandem.log with the
        // server's reason, so a missing key or a database error is not silent any more.
        match c.post(u).headers(auth).timeout(Duration::from_secs(secs)).json(&record).send() {
            Ok(r) if r.status().is_success() => {
                let body = r.text().unwrap_or_default();
                if body.contains("\"stored\":false") {
                    crate::live::note(&format!("memory save ({op}) not stored: {}", body.chars().take(200).collect::<String>()));
                }
            }
            Ok(r) => {
                let code = r.status();
                let body: String = r.text().unwrap_or_default().chars().take(300).collect();
                crate::live::note(&format!("memory save ({op}) failed: server said {code}: {body}"));
            }
            Err(e) => crate::live::note(&format!("memory save ({op}) failed: {}", why(&e))),
        }
    });
}

/// One research source and the notes taken from it.
#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct Source {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub notes: Vec<String>,
    /// high | low | none: how much was new compared with the notes already taken.
    #[serde(default)]
    pub new_info: String,
    /// Set by the server for a page that can never be a source, such as a search results page.
    #[serde(default, skip_serializing)]
    pub not_source: bool,
    /// What to tell the agent about such a page.
    #[serde(default, skip_serializing)]
    pub say: String,
}

/// A page address without tracking parts (utm_*, srsltid, gclid and the like, and #:~:text=), so
/// the same page reached by two links counts as one source. Mirrors cleanUrl on the server.
pub fn clean_url(u: &str) -> String {
    const DROP: &[&str] = &[
        "srsltid", "gs_lcrp", "gs_lp", "gs_ssp", "oq", "aqs", "sourceid", "ie", "ved", "ei", "sei", "sca_esv",
        "sca_upv", "fbclid", "gclid", "gclsrc", "dclid", "gbraid", "wbraid", "msclkid", "yclid", "mc_cid",
        "mc_eid", "_hsenc", "_hsmi", "mkt_tok", "igshid", "si", "ref_src", "ref_url", "spm", "cmpid", "rlz",
        "uact", "iflsig",
    ];
    let (rest, frag) = match u.split_once('#') {
        Some((a, f)) if !f.starts_with(":~:") => (a, Some(f)),
        Some((a, _)) => (a, None),
        None => (u, None),
    };
    let mut out = match rest.split_once('?') {
        Some((base, q)) => {
            let keep: Vec<&str> = q
                .split('&')
                .filter(|p| {
                    let k = p.split('=').next().unwrap_or("").to_lowercase();
                    !k.is_empty() && !k.starts_with("utm_") && !DROP.contains(&k.as_str())
                })
                .collect();
            if keep.is_empty() { base.to_string() } else { format!("{base}?{}", keep.join("&")) }
        }
        None => rest.to_string(),
    };
    if let Some(f) = frag {
        out.push('#');
        out.push_str(f);
    }
    out
}

#[derive(Deserialize, Default)]
struct Notes {
    #[serde(default)]
    notes: Vec<Source>,
}

/// Saved workflows on the server (Supabase).
pub fn workflows(cfg: &Config, body: &serde_json::Value, secs: u64) -> Result<serde_json::Value, String> {
    let r = client()?
        .post(url(cfg, "/api/workflows")?)
        .headers(crate::auth::headers())
        .timeout(Duration::from_secs(secs))
        .json(body)
        .send()
        .map_err(|e| why(&e))?;
    let status = r.status();
    let v: serde_json::Value = r.json().map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(v["error"].as_str().unwrap_or("workflows failed").to_string());
    }
    Ok(v)
}

/// The Research tab in the console: rows from the web for a query or a public page.
pub fn collect(cfg: &Config, body: &serde_json::Value) -> Result<serde_json::Value, String> {
    let r = post_json(cfg, "/api/collect", body, 58)?;
    let status = r.status();
    let v: serde_json::Value = r.json().map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(v["error"].as_str().unwrap_or("research failed").to_string());
    }
    Ok(v)
}

/// Google Decision 2 on the Tandem server (api/decide.js). Err("no_key") when the server has no
/// Google key (or is older than this app).
pub fn decide(cfg: &Config, body: &serde_json::Value) -> Result<serde_json::Value, String> {
    let r = client()?
        .post(url(cfg, "/api/decide")?)
        .headers(crate::auth::headers())
        .timeout(Duration::from_secs(10))
        .json(body)
        .send()
        .map_err(|e| why(&e))?;
    let status = r.status().as_u16();
    let v: serde_json::Value = r.json().unwrap_or(serde_json::Value::Null);
    if status == 501 || status == 404 {
        return Err("no_key".into());
    }
    if !(200..300).contains(&status) {
        return Err(v["error"].as_str().unwrap_or("Decision 2 failed").to_string());
    }
    Ok(v)
}

fn post_json(cfg: &Config, path: &str, body: &serde_json::Value, secs: u64) -> Result<reqwest::blocking::Response, String> {
    let Some(tool) = crate::plans::mode() else {
        let r = client()?
            .post(url(cfg, path)?)
            .headers(crate::auth::headers())
            .timeout(Duration::from_secs(secs))
            .json(body)
            .send()
            .map_err(|e| why(&e))?;
        return check(r);
    };
    // Your own plan: the server answers 409 with the model request, Claude Code or Codex answers it
    // here, and the request goes again with the answers so far.
    let mut answers: Vec<String> = Vec::new();
    for _ in 0..6 {
        let mut b = body.clone();
        if let Some(o) = b.as_object_mut() {
            o.insert("__llm_answers".into(), serde_json::json!(answers));
        }
        let r = client()?
            .post(url(cfg, path)?)
            .headers(crate::auth::headers())
            .header("x-tandem-llm", "client")
            .timeout(Duration::from_secs(secs))
            .json(&b)
            .send()
            .map_err(|e| why(&e))?;
        if r.status().as_u16() != 409 {
            return check(r);
        }
        let v: serde_json::Value = r.json().map_err(|e| e.to_string())?;
        let q = &v["llm_request"];
        let answer = crate::plans::run(tool, q["system"].as_str().unwrap_or(""), q["text"].as_str().unwrap_or(""), q["image"].as_str())?;
        answers.push(answer);
    }
    Err("too many model requests for one step".into())
}

/// Reads the page the browser shows and returns the notes taken from it (saved with the source).
pub fn read_page(cfg: &Config, mut body: serde_json::Value) -> Result<Source, String> {
    if let Some(o) = body.as_object_mut() {
        o.insert("op".into(), "read".into());
        o.insert("install_id".into(), cfg.install_id.clone().into());
    }
    retry("reading the page", 3, || post_json(cfg, "/api/read", &body, 45)?.json().map_err(|e| e.to_string()))
}

/// Notes from an unfinished research on the same topic in the last day, to carry on from.
pub fn resume_notes(cfg: &Config, topic: &str) -> Vec<Source> {
    post_json(cfg, "/api/read", &serde_json::json!({ "op": "resume", "topic": topic }), 8)
        .and_then(|r| r.json::<Notes>().map_err(|e| e.to_string()))
        .map(|n| n.notes)
        .unwrap_or_default()
}

#[allow(dead_code)] // kept for logs
#[derive(Deserialize, Default)]
pub struct Summary {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub text: String,
}

/// The whole research done on the server: searched, read and written up in one call.
pub fn server_research(cfg: &Config, topic: &str, mode: &str) -> Result<Summary, String> {
    let body = serde_json::json!({ "op": "research", "topic": topic, "mode": mode });
    retry("researching on the server", 2, || post_json(cfg, "/api/synthesize", &body, 80)?.json().map_err(|e| e.to_string()))
}

/// Writes the research summary from the notes.
pub fn synthesize(cfg: &Config, topic: &str, mode: &str, sources: &[Source]) -> Result<Summary, String> {
    let body = serde_json::json!({ "topic": topic, "mode": mode, "sources": sources });
    retry("writing the summary", 2, || post_json(cfg, "/api/synthesize", &body, 80)?.json().map_err(|e| e.to_string()))
}

#[allow(dead_code)] // kept for logs
#[derive(Deserialize, Default)]
pub struct HowTo {
    #[serde(default)]
    pub found: bool,
    #[serde(default)]
    pub steps: Vec<String>,
    #[serde(default)]
    pub tips: Vec<String>,
    #[serde(default)]
    pub cached: bool,
}

/// A silent how-to lookup on the web (cached on the server as a playbook).
pub fn lookup(cfg: &Config, app: &str, window: &str, question: &str, goal: &str) -> Result<HowTo, String> {
    let body = serde_json::json!({
        "app": app, "window": window, "question": question, "goal": goal, "install_id": cfg.install_id,
        "os": system_name(),
    });
    post_json(cfg, "/api/lookup", &body, 40)?.json().map_err(|e| e.to_string())
}

/// While the app is open, pings the server every couple of minutes so its functions stay warm and
/// the first request after a quiet spell doesn't wait for a cold start.
pub fn keep_warm(cfg: Config) {
    std::thread::spawn(move || {
        warm(&cfg);
        loop {
            std::thread::sleep(Duration::from_secs(150));
            warm(&cfg);
        }
    });
}
