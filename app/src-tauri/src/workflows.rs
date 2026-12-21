//! Saved workflows (from Hover), kept in Supabase through the Tandem server so they work on every PC.
//! After the same kind of job works twice, Tandem offers to save it. "Save this workflow as Morning
//! news" saves the newest job that worked. Saying the workflow's name later ("run morning news") does
//! its saved moves again with no AI when its app is open and the controls are still there; otherwise
//! the planner gets the saved steps as a guide (see api/_workflows.js).

use crate::config::Config;
use crate::replay::Step;
use std::sync::Mutex;

/// The moves of the newest job that worked and could be kept (from replay.rs): (words, app, moves).
static LAST: Mutex<Option<(String, String, Vec<Step>)>> = Mutex::new(None);

pub fn remember(said: &str, app: &str, steps: &[Step]) {
    if let Ok(mut g) = LAST.lock() {
        *g = Some((said.to_string(), app.to_string(), steps.to_vec()));
    }
}

fn call(cfg: &Config, body: serde_json::Value, secs: u64) -> Result<serde_json::Value, String> {
    crate::brain::workflows(cfg, &body, secs)
}

/// A job worked: count it on the server, and after the second time offer to save it.
pub fn job_done(app: &tauri::AppHandle, cfg: &Config, said: &str) {
    if said.trim().is_empty() || command(said).is_some() {
        return;
    }
    let key = crate::quick::norm(said);
    let (window, steps) = LAST
        .lock()
        .ok()
        .and_then(|mut g| g.take())
        .filter(|(s, _, _)| *s == key)
        .map(|(_, a, st)| (a, st))
        .unwrap_or_default();
    let (cfg, said, app) = (cfg.clone(), said.to_string(), app.clone());
    std::thread::spawn(move || {
        let body = serde_json::json!({"op": "seen", "said": said, "app": window, "steps": steps});
        if let Ok(v) = call(&cfg, body, 8) {
            if v["offer"] == true {
                let name = v["name"].as_str().unwrap_or("this task");
                let msg = format!("That worked twice. Say \"save this workflow as {name}\" to reuse it on any PC.");
                crate::ui::say(&app, "done", &msg);
                crate::hover::notice(&app, &msg);
            }
        }
    });
}

pub enum Cmd {
    Save(String),
    Delete(String),
}

/// "save this workflow as X", "remember how you did that as X", "delete workflow X".
pub fn command(text: &str) -> Option<Cmd> {
    let t = text.trim().trim_end_matches(['.', '!', '?']).trim();
    let low = t.to_lowercase();
    for p in [
        "save this workflow as ", "save that workflow as ", "save the workflow as ", "save this as a workflow called ",
        "save this as a workflow named ", "save that as a workflow called ", "save this as workflow ", "save it as a workflow called ",
        "remember how you did that as ", "remember how you did this as ", "remember this workflow as ", "save workflow as ",
    ] {
        if let Some(i) = low.find(p) {
            let from = if low.len() == t.len() && t.is_char_boundary(i + p.len()) { t } else { low.as_str() };
            let name = from[i + p.len()..].trim().trim_matches(['"', '\'', '“', '”']).trim();
            if !name.is_empty() {
                return Some(Cmd::Save(name.chars().take(60).collect()));
            }
        }
    }
    for p in ["delete workflow ", "delete the workflow ", "forget workflow ", "forget the workflow "] {
        if let Some(rest) = low.strip_prefix(p) {
            let name = rest.trim().trim_matches(['"', '\'']).trim();
            if !name.is_empty() {
                return Some(Cmd::Delete(name.to_string()));
            }
        }
    }
    None
}

pub fn run_command(cfg: &Config, cmd: Cmd) -> Result<String, String> {
    match cmd {
        Cmd::Save(name) => {
            let v = call(cfg, serde_json::json!({"op": "save", "name": name}), 10)?;
            if let Ok(mut g) = NAMES.lock() {
                *g = None;
            }
            let moves = v["moves"].as_u64().unwrap_or(0);
            Ok(if moves > 0 {
                format!("Saved \"{name}\". Say \"run {name}\" any time, on any PC. I'll repeat its {moves} moves with no AI when the screen matches.")
            } else {
                format!("Saved \"{name}\". Say \"run {name}\" any time, on any PC, and I'll follow the same steps.")
            })
        }
        Cmd::Delete(name) => {
            call(cfg, serde_json::json!({"op": "delete", "name": name}), 8)?;
            Ok(format!("Deleted the workflow \"{name}\"."))
        }
    }
}

/// Names of the saved workflows, refreshed at most once a minute, so most requests never wait for
/// the server here.
static NAMES: Mutex<Option<(std::time::Instant, Vec<String>)>> = Mutex::new(None);

fn names(cfg: &Config) -> Vec<String> {
    if let Some((at, n)) = NAMES.lock().ok().and_then(|g| g.clone()) {
        if at.elapsed().as_secs() < 60 {
            return n;
        }
    }
    let n: Vec<String> = call(cfg, serde_json::json!({"op": "list"}), 3)
        .ok()
        .and_then(|v| v["workflows"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|w| w["name"].as_str().map(|s| s.to_lowercase()))
        .filter(|s| !s.is_empty())
        .collect();
    if let Ok(mut g) = NAMES.lock() {
        *g = Some((std::time::Instant::now(), n.clone()));
    }
    n
}

/// The saved workflow this request names, with its app and moves (None: none, or no moves to repeat).
pub fn find(cfg: &Config, text: &str) -> Option<(String, String, Vec<Step>)> {
    let low = text.to_lowercase();
    if !["run ", "do ", "start ", "play ", "workflow"].iter().any(|w| low.contains(w)) {
        return None;
    }
    if !names(cfg).iter().any(|n| low.contains(n.as_str())) {
        return None;
    }
    let v = call(cfg, serde_json::json!({"op": "match", "text": text}), 4).ok()?;
    let w = v.get("workflow").filter(|w| !w.is_null())?;
    let steps: Vec<Step> = serde_json::from_value(w["steps"].clone()).ok()?;
    if steps.is_empty() {
        return None;
    }
    Some((w["name"].as_str().unwrap_or("").to_string(), w["app"].as_str().unwrap_or("").to_string(), steps))
}

/// For the console's Workflows list.
pub fn list(cfg: &Config) -> serde_json::Value {
    call(cfg, serde_json::json!({"op": "list"}), 6)
        .map(|v| v["workflows"].clone())
        .unwrap_or_else(|_| serde_json::json!([]))
}
