// Talks to Tandem's server (api/ in this repo). The server holds the AI and speech keys and
// does the thinking: transcribe, plan the job, and choose each agent's next action.
use crate::config::Config;
use serde::{Deserialize, Serialize};
use std::time::Duration;

fn client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(90))
        .build()
        .map_err(|e| e.to_string())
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

#[derive(Serialize)]
pub struct PlanRequest {
    pub transcript: String,
    pub foreground: String,
    pub windows: Vec<String>,
    pub ui_tree: String,
    pub screenshot_jpeg_b64: Option<String>,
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
    #[serde(default)]
    pub agents: Vec<AgentSpec>,
}

pub fn plan(cfg: &Config, req: &PlanRequest) -> Result<Plan, String> {
    let r = client()?
        .post(url(cfg, "/api/plan")?)
        .header("x-tandem-key", &cfg.api_key)
        .json(req)
        .send()
        .map_err(|e| e.to_string())?;
    check(r)?.json().map_err(|e| e.to_string())
}

#[derive(Serialize)]
pub struct StepRequest<'a> {
    pub agent: &'a str,
    pub goal: &'a str,
    pub window_title: &'a str,
    pub ui_tree: &'a str,
    pub history: &'a [String],
    pub screenshot_jpeg_b64: Option<String>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct Action {
    /// invoke | type | key | focus | look | wait | done | ask | fail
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
}

pub fn step(cfg: &Config, req: &StepRequest) -> Result<Action, String> {
    let r = client()?
        .post(url(cfg, "/api/step")?)
        .header("x-tandem-key", &cfg.api_key)
        .json(req)
        .send()
        .map_err(|e| e.to_string())?;
    check(r)?.json().map_err(|e| e.to_string())
}
