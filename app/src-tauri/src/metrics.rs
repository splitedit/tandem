//! Timing for every job and agent step, written on this PC only, to
//! %APPDATA%\Tandem\metrics.jsonl (one JSON line each). It shows where the seconds go: reading the
//! screen, waiting for the server, the AI's own thinking time, and doing the action, plus why a step
//! or a job failed. Nothing here is sent anywhere.
use serde_json::{json, Value};
use std::io::Write;
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

static FILE: Mutex<()> = Mutex::new(());

/// Over this size the file is moved to metrics.old.jsonl and a new one is started.
const MAX_BYTES: u64 = 20_000_000;

pub fn path() -> Option<std::path::PathBuf> {
    Some(crate::config::path()?.parent()?.join("metrics.jsonl"))
}

/// Milliseconds since 1970, so lines from different parts of the app line up.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Milliseconds since `t`.
pub fn ms(t: Instant) -> u64 {
    t.elapsed().as_millis() as u64
}

/// Appends one line: {"t": ..., "kind": ..., ...fields}.
pub fn write(kind: &str, mut v: Value) {
    if !v.is_object() {
        v = json!({ "value": v });
    }
    if let Some(o) = v.as_object_mut() {
        o.insert("t".into(), Value::from(now_ms()));
        o.insert("kind".into(), Value::from(kind));
    }
    let Some(p) = path() else { return };
    let _lock = FILE.lock();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::metadata(&p).map(|m| m.len() > MAX_BYTES).unwrap_or(false) {
        let _ = std::fs::rename(&p, p.with_file_name("metrics.old.jsonl"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{}", scrub_values(v));
    }
}

/// Every text value in the line, passed through server::scrub (the JSON itself stays valid).
fn scrub_values(v: Value) -> Value {
    match v {
        Value::String(s) => Value::String(crate::server::scrub(&s)),
        Value::Array(a) => Value::Array(a.into_iter().map(scrub_values).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, scrub_values(v))).collect()),
        other => other,
    }
}

/// A short tag for why something failed, from its error text.
pub fn cause(err: &str) -> &'static str {
    let e = err.to_lowercase();
    if e == "stopped" || e.starts_with("stopped") || e.contains("pressed esc") {
        "stopped_by_you"
    } else if e.contains("no server key") || e.contains("can't reach its server") || e.contains("401") || e.contains("403") {
        "server_key"
    } else if e.contains("did not answer in json") || e.contains("answered in words") {
        "model_reply_not_json"
    } else if e.contains("timed out") || e.contains("timeout") || e.contains("fetch failed") || e.contains("connect") || e.contains("network") || e.contains(" 50") {
        "network_or_server"
    } else if e.contains("nothing changed") || e.contains("kept doing") || e.contains("kept asking") || e.contains("same step") {
        "loop"
    } else if e.contains("ran out of steps") {
        "ran_out_of_steps"
    } else if e.contains("no such control") || e.contains("no such element") || e.contains("not found") || e.contains("stale") {
        "wrong_or_stale_control"
    } else if e.starts_with("fallback:") || e.contains("refused agent-desktop") || e.contains("could not see the window") || e.contains("couldn't find a window") {
        "app_limit"
    } else if e.contains("gave up") {
        "agent_gave_up"
    } else {
        "other"
    }
}

/// One agent step. Written when it goes out of scope, so a step that ends the agent (done, fail)
/// or is skipped (refused, repeated) is recorded too.
pub struct StepRec {
    pub agent: String,
    pub driver: &'static str,
    pub step: usize,
    pub kind: String,
    /// Reading the window (snapshot) before asking the AI.
    pub snap_ms: u64,
    /// Asking the server for the next step, from the app's side (network + server + AI).
    pub ask_ms: u64,
    /// The AI's own time, as the server measured it.
    pub model_ms: Option<u64>,
    /// When the action itself started (None: the step was skipped before acting).
    pub act_start: Option<Instant>,
    /// How long the action took, fixed when it ends (before any waiting after it).
    pub act_ms: Option<u64>,
    pub error: Option<String>,
}

impl StepRec {
    pub fn new(agent: &str, driver: &'static str, step: usize, kind: &str, snap_ms: u64, ask_ms: u64, model_ms: Option<u64>) -> Self {
        Self {
            agent: agent.to_string(),
            driver,
            step,
            kind: kind.to_string(),
            snap_ms,
            ask_ms,
            model_ms,
            act_start: None,
            act_ms: None,
            error: None,
        }
    }

    /// The action has ended: keeps its time and its error, if any.
    pub fn finish(&mut self, error: Option<String>) {
        self.act_ms = self.act_start.map(ms);
        self.error = error;
    }
}

impl Drop for StepRec {
    fn drop(&mut self) {
        let act_ms = self.act_ms.or(self.act_start.map(ms));
        write(
            "step",
            json!({
                "agent": self.agent,
                "driver": self.driver,
                "step": self.step,
                "action": self.kind,
                "snap_ms": self.snap_ms,
                "ask_ms": self.ask_ms,
                "model_ms": self.model_ms,
                "net_ms": self.model_ms.map(|m| self.ask_ms.saturating_sub(m)),
                "act_ms": act_ms,
                "skipped": act_ms.is_none(),
                "ok": self.error.is_none(),
                "cause": self.error.as_deref().map(cause),
                "error": self.error.as_deref().map(|e| e.chars().take(160).collect::<String>()),
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::cause;

    #[test]
    fn tags_failures() {
        assert_eq!(cause("stopped"), "stopped_by_you");
        assert_eq!(cause("FALLBACK: agent-desktop could not see the window"), "app_limit");
        assert_eq!(cause("Notepad kept doing \"click\" and nothing changed, so it stopped"), "loop");
        assert_eq!(cause("500 model did not answer in JSON"), "model_reply_not_json");
        assert_eq!(cause("Writer ran out of steps"), "ran_out_of_steps");
    }
}
