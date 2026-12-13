// Talks to Tandem's server (api/ in this repo). The server holds the AI and speech keys and
// does the thinking: transcribe, plan the job, and choose each agent's next action.
use crate::config::Config;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Whether the server's AI can see screenshots. Learned from the server's replies; until then we
/// assume it can. A text-only model never sees a picture, so taking and uploading one is wasted time.
pub static VISION: AtomicBool = AtomicBool::new(true);

pub fn vision() -> bool {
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
    for path in ["/api/plan", "/api/step", "/api/transcribe", "/api/voice-token"] {
        let Ok(u) = url(cfg, path) else { return };
        let key = cfg.api_key.clone();
        std::thread::spawn(move || {
            if let Ok(c) = client() {
                let _ = c
                    .post(u)
                    .header("x-tandem-key", key)
                    .header("x-warm", "1")
                    .body("{}")
                    .send();
            }
        });
    }
}

fn url(cfg: &Config, path: &str) -> Result<String, String> {
    if cfg.api_base.is_empty() {
        return Err(
            "Tandem has no server set. Add api_base to %APPDATA%\\Tandem\\config.json".into(),
        );
    }
    Ok(format!("{}{}", cfg.api_base, path))
}

fn check(r: reqwest::blocking::Response) -> Result<reqwest::blocking::Response, String> {
    if r.status().is_success() {
        Ok(r)
    } else {
        let code = r.status();
        let body: String = r.text().unwrap_or_default().chars().take(300).collect();
        Err(format!("server said {code}: {body}"))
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
        .header("x-tandem-key", &cfg.api_key)
        .header("content-type", "audio/wav")
        .body(wav)
        .send()
        .map_err(|e| e.to_string())?;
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

pub fn voice_token(cfg: &Config) -> Result<String, String> {
    let r = client()?
        .post(url(cfg, "/api/voice-token")?)
        .header("x-tandem-key", &cfg.api_key)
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
}

pub fn plan(cfg: &Config, req: &PlanRequest) -> Result<Plan, String> {
    let r = client()?
        .post(url(cfg, "/api/plan")?)
        .header("x-tandem-key", &cfg.api_key)
        .json(req)
        .send()
        .map_err(|e| e.to_string())?;
    let p: Plan = check(r)?.json().map_err(|e| e.to_string())?;
    if let Some(v) = p.vision {
        VISION.store(v, Ordering::Relaxed);
    }
    Ok(p)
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
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct Action {
    /// invoke | click | double_click | right_click | scroll | type | key | focus | point | drag | look | wait | done | ask | fail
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
    /// The agent's own short running note (what it is looking for, what it found or ruled out).
    #[serde(default)]
    pub note: Option<String>,
    /// Can the server's AI see screenshots?
    #[serde(default)]
    pub vision: Option<bool>,
}

pub fn step(cfg: &Config, req: &StepRequest) -> Result<Action, String> {
    let r = client()?
        .post(url(cfg, "/api/step")?)
        .header("x-tandem-key", &cfg.api_key)
        .json(req)
        .send()
        .map_err(|e| e.to_string())?;
    let a: Action = check(r)?.json().map_err(|e| e.to_string())?;
    if let Some(v) = a.vision {
        VISION.store(v, Ordering::Relaxed);
    }
    Ok(a)
}

/// Saves a finished job to the server's memory database. Fire and forget: if there is no database,
/// or the server is slow, the person never notices.
/// Raw 16-bit mono audio at 24 kHz of `text` being spoken.
pub fn speech(cfg: &Config, text: &str) -> Result<Vec<u8>, String> {
    let r = client()?
        .post(url(cfg, "/api/speak")?)
        .header("x-tandem-key", &cfg.api_key)
        .timeout(Duration::from_secs(20))
        .json(&serde_json::json!({ "text": text }))
        .send()
        .map_err(|e| why(&e))?;
    let bytes = check(r)?.bytes().map_err(|e| e.to_string())?;
    Ok(bytes.to_vec())
}

pub fn remember(cfg: &Config, record: serde_json::Value) {
    let Ok(u) = url(cfg, "/api/memory") else { return };
    let key = cfg.api_key.clone();
    std::thread::spawn(move || {
        if let Ok(c) = client() {
            let _ = c
                .post(u)
                .header("x-tandem-key", key)
                .timeout(Duration::from_secs(10))
                .json(&record)
                .send();
        }
    });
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
