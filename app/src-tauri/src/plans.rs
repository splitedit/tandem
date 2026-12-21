//! Your own Claude or ChatGPT plan (from Hover): instead of the Tandem server's model, each model
//! request runs on this PC through Claude Code (`claude`, signed in with your Claude plan) or Codex
//! (`codex`, signed in with your ChatGPT plan). Both tools run unchanged, with their own sign-in;
//! Tandem never reads their login files. Tools, web search and memory in them are switched off: they
//! only answer the request. The server still prepares every request (see api/_lib.js, clientAnswer).

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// "claude" or "codex" when the person picked their own plan in the console.
pub fn mode() -> Option<&'static str> {
    match crate::hover::vessel().as_str() {
        "claude" => Some("claude"),
        "codex" => Some("codex"),
        _ => None,
    }
}

/// Where the command line tool is installed, if it is.
pub fn find(name: &str) -> Option<PathBuf> {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let mut tries: Vec<PathBuf> = Vec::new();
    if let Some(h) = env("USERPROFILE") {
        tries.push(h.join(".local").join("bin").join(format!("{name}.exe")));
    }
    if let Some(a) = env("APPDATA") {
        tries.push(a.join("npm").join(format!("{name}.cmd")));
    }
    if let Some(l) = env("LOCALAPPDATA") {
        tries.push(l.join("Programs").join(name).join(format!("{name}.exe")));
    }
    if let Some(found) = tries.into_iter().find(|p| p.is_file()) {
        return Some(found);
    }
    let mut c = Command::new("where.exe");
    c.arg(name).stdout(Stdio::piped()).stderr(Stdio::null());
    hide(&mut c);
    let out = c.output().ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| PathBuf::from(l.trim()))
        .find(|p| p.is_file() && p.extension().is_some_and(|e| e == "exe" || e == "cmd"))
}

fn hide(c: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x08000000);
    }
    #[cfg(not(windows))]
    let _ = c;
}

/// Opens the tool's own sign-in in a window and waits until you close it.
pub fn sign_in(name: &str) -> Result<(), String> {
    let path = find(name).ok_or_else(|| missing(name))?;
    let mut c = Command::new("cmd");
    c.arg("/C").arg("start").arg("/WAIT").arg(format!("Sign in to {}", if name == "claude" { "Claude" } else { "ChatGPT" })).arg("cmd").arg("/C").arg(path);
    if name == "codex" {
        c.arg("login");
    } else {
        c.args(["auth", "login"]);
    }
    hide(&mut c);
    c.status().map(|_| ()).map_err(|e| e.to_string())
}

/// Whether the tool is installed and signed in with a plan, in Hover's words: subscription,
/// signed_out, api_key, missing or unavailable.
pub fn state(name: &str) -> &'static str {
    let Some(path) = find(name) else { return "missing" };
    let mut c = Command::new(path);
    if name == "codex" {
        c.args(["login", "status"]);
    } else {
        c.args(["auth", "status"]);
    }
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    hide(&mut c);
    let Ok(mut child) = c.spawn() else { return "unavailable" };
    let t0 = Instant::now();
    let ok = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.success(),
            Ok(None) if t0.elapsed() < Duration::from_secs(10) => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                return "unavailable";
            }
        }
    };
    let mut text = String::new();
    if let Some(mut o) = child.stdout.take() {
        let _ = o.read_to_string(&mut text);
    }
    if let Some(mut e) = child.stderr.take() {
        let _ = e.read_to_string(&mut text);
    }
    let t = text.to_lowercase();
    if t.contains("api key") || t.contains("api_key") {
        "api_key"
    } else if ok
        && !t.contains("not logged in")
        && !t.contains("not signed in")
        && !t.contains("logged out")
        && !t.replace(' ', "").contains("\"loggedin\":false")
    {
        "subscription"
    } else {
        "signed_out"
    }
}

pub fn missing(name: &str) -> String {
    if name == "claude" {
        "Claude Code isn't installed. Install it from claude.com/download, sign in with your Claude plan, then pick it again.".into()
    } else {
        "Codex isn't installed. Install it (npm install -g @openai/codex), sign in with your ChatGPT plan, then pick it again.".into()
    }
}

/// Runs one model request through the tool and returns its answer (the server expects JSON).
pub fn run(name: &str, system: &str, text: &str, image: Option<&str>) -> Result<String, String> {
    let path = find(name).ok_or_else(|| missing(name))?;
    let work = std::env::temp_dir().join(format!("tandem-plan-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&work);
    let prompt = format!("{system}\n\n{text}");
    let model = crate::hover::model_for(name);
    let mut c = Command::new(&path);
    c.current_dir(&work).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // Your plan, not an API key that happens to be set on this PC.
    c.env_remove("ANTHROPIC_API_KEY").env_remove("OPENAI_API_KEY");
    hide(&mut c);
    let mut stdin_text = prompt.clone();
    let mut stream = false;
    if name == "codex" {
        c.args(["exec", "--ignore-user-config", "--skip-git-repo-check", "--sandbox", "read-only", "-c", "web_search=disabled", "--ephemeral"]);
        if !model.is_empty() {
            c.args(["--model", model.as_str()]);
        }
        for f in ["shell_tool", "unified_exec", "computer_use", "apps", "plugins", "multi_agent", "memories"] {
            c.args(["--disable", f]);
        }
        if let Some(data) = image {
            use base64::Engine;
            if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) {
                if std::fs::write(work.join("context.jpg"), bytes).is_ok() {
                    c.args(["--image", "context.jpg"]);
                }
            }
        }
        c.arg("-");
    } else {
        c.args([
            "-p", "--no-session-persistence", "--strict-mcp-config", "--setting-sources", "", "--tools", "",
            "--disable-slash-commands", "--permission-mode", "dontAsk", "--max-turns", "1",
        ]);
        if !model.is_empty() {
            c.args(["--model", model.as_str()]);
        }
        if let Some(data) = image {
            c.args(["--input-format", "stream-json", "--output-format", "stream-json", "--verbose"]);
            let msg = serde_json::json!({"type": "user", "message": {"role": "user", "content": [
                {"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": data}},
                {"type": "text", "text": prompt}]}});
            stdin_text = format!("{msg}\n");
            stream = true;
        }
    }
    let t0 = Instant::now();
    let mut child = c.spawn().map_err(|e| format!("{name} didn't start: {e}"))?;
    if let Some(mut si) = child.stdin.take() {
        let _ = si.write_all(stdin_text.as_bytes());
    }
    let mut so = child.stdout.take().ok_or("no output")?;
    let mut se = child.stderr.take().ok_or("no output")?;
    let out = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = so.read_to_string(&mut s);
        s
    });
    let err = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = se.read_to_string(&mut s);
        s
    });
    let status = loop {
        if let Ok(Some(st)) = child.try_wait() {
            break st;
        }
        if t0.elapsed() > Duration::from_secs(120) {
            let _ = child.kill();
            return Err(format!("{name} took longer than 2 minutes"));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let out = out.join().unwrap_or_default();
    let err = err.join().unwrap_or_default();
    crate::metrics::write("plan_cli", serde_json::json!({"tool": name, "ms": t0.elapsed().as_millis() as u64, "ok": status.success()}));
    if !status.success() {
        let why: String = err.trim().chars().rev().take(300).collect::<Vec<_>>().into_iter().rev().collect();
        let lower = why.to_lowercase();
        if lower.contains("login") || lower.contains("log in") || lower.contains("sign in") || lower.contains("auth") {
            return Err(format!("{name} needs you to sign in with your plan: open Tandem > Connections and press Sign in. ({why})"));
        }
        return Err(format!("{name} failed: {why}"));
    }
    if stream {
        return out
            .lines()
            .rev()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .find(|m| m["type"] == "result" && m["is_error"] != true)
            .and_then(|m| m["result"].as_str().map(str::to_owned))
            .ok_or_else(|| "No answer from Claude".to_string());
    }
    Ok(out)
}
