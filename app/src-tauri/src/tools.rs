// The two helper programs Tandem drives apps with, bundled next to Tandem.exe:
//   agent-desktop (Apache-2.0, vercel-labs/agent-desktop): reads any Windows app's controls as a
//     list of numbered refs and clicks, types and sets values on them without moving your mouse.
//   agent-browser (Apache-2.0, vercel-labs/agent-browser): drives Chrome pages through the
//     DevTools protocol, with refs for every link, button and box on the page.
// Both answer every command with one JSON object. Nothing here ever shows a console window.
// When a helper is missing or fails its start-up check, Tandem keeps using its own screenshot and
// mouse loop, so nothing that worked before stops working.
use serde_json::Value;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const DESKTOP: &str = "agent-desktop";
pub const BROWSER: &str = "agent-browser";
pub const DESKTOP_VERSION: &str = "1.4.1";
pub const BROWSER_VERSION: &str = "0.45.1";

static DESKTOP_OK: AtomicBool = AtomicBool::new(false);
static BROWSER_OK: AtomicBool = AtomicBool::new(false);

/// True once agent-desktop answered the start-up check and can read this desktop.
pub fn desktop_ready() -> bool {
    DESKTOP_OK.load(Ordering::SeqCst)
}

/// True once agent-browser answered the start-up check.
pub fn browser_ready() -> bool {
    BROWSER_OK.load(Ordering::SeqCst)
}

/// Where a helper is: next to Tandem.exe in an installed copy, or in src-tauri/binaries in a dev build.
pub fn path_of(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();
    // A Mac app keeps it in Contents/MacOS next to Tandem, a Linux package in the same bin folder.
    #[cfg(not(windows))]
    let triple = format!("{name}-{}", env!("TANDEM_TARGET"));
    #[cfg(not(windows))]
    let candidates = [dir.join(name), dir.join(&triple), dir.join("..").join("..").join("binaries").join(&triple)];
    #[cfg(windows)]
    let triple = format!("{name}-x86_64-pc-windows-msvc.exe");
    #[cfg(windows)]
    let candidates = [
        dir.join(format!("{name}.exe")),
        dir.join(&triple),
        dir.join("..").join("..").join("binaries").join(&triple),
    ];
    candidates.into_iter().find(|p| p.exists())
}

/// What a finished helper run printed.
pub struct Out {
    pub stdout: String,
    pub stderr: String,
    pub code: Option<i32>,
}

/// Runs a helper with no window, feeds it `stdin` (then closes it), and kills it after `timeout`.
pub fn exec(name: &str, args: &[String], stdin: Option<&str>, timeout: Duration) -> Result<Out, String> {
    let Some(path) = path_of(name) else {
        return Err(format!("{name} is not installed next to Tandem"));
    };
    let mut cmd = Command::new(path);
    cmd.args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() });
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| format!("couldn't start {name}: {e}"))?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let _ = pipe.write_all(text.as_bytes());
        drop(pipe);
    }
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let out_t = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(p) = out_pipe.as_mut() {
            let _ = p.read_to_string(&mut s);
        }
        s
    });
    let err_t = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(p) = err_pipe.as_mut() {
            let _ = p.read_to_string(&mut s);
        }
        s
    });
    let start = Instant::now();
    let code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) => {
                if start.elapsed() > timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("{name} took longer than {} s and was stopped", timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(e) => return Err(format!("{name}: {e}")),
        }
    };
    Ok(Out {
        stdout: out_t.join().unwrap_or_default(),
        stderr: err_t.join().unwrap_or_default(),
        code,
    })
}

/// The last JSON object a helper printed (some print a progress line first).
fn last_json(stdout: &str) -> Option<Value> {
    if let Ok(v) = serde_json::from_str::<Value>(stdout.trim()) {
        return Some(v);
    }
    stdout
        .lines()
        .rev()
        .find_map(|l| serde_json::from_str::<Value>(l.trim()).ok().filter(|v| v.is_object()))
}

/// An agent-desktop refusal, with what it says about trying again.
#[derive(Debug, Clone, Default)]
pub struct DeskErr {
    pub code: String,
    pub message: String,
    pub suggestion: String,
    /// agent-desktop says nothing reached the app and the same command may be sent again.
    pub retry_safe: bool,
    /// not_delivered, delivered_unverified, ...
    pub delivery: String,
}

impl DeskErr {
    fn local(code: &str, message: String) -> Self {
        DeskErr { code: code.into(), message, ..Default::default() }
    }
    /// One line for the log and the model: code, message and agent-desktop's own suggestion.
    pub fn line(&self) -> String {
        let mut s = format!("{}: {}", self.code, self.message);
        if !self.suggestion.is_empty() {
            s.push_str(&format!(" ({})", self.suggestion));
        }
        s
    }
}

/// Runs one agent-desktop command and returns its `data`, or its error with the retry advice.
pub fn desktop(args: &[String], stdin: Option<&str>, timeout: Duration) -> Result<Value, DeskErr> {
    let out = exec(DESKTOP, args, stdin, timeout).map_err(|e| DeskErr::local("NOT_RUN", e))?;
    let Some(env) = last_json(&out.stdout) else {
        let why = if out.stderr.trim().is_empty() { out.stdout.clone() } else { out.stderr.clone() };
        return Err(DeskErr::local("NO_JSON", format!("exit {:?}: {}", out.code, short(&why, 300))));
    };
    if env.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(env.get("data").cloned().unwrap_or(Value::Null));
    }
    let e = env.get("error").cloned().unwrap_or(Value::Null);
    let s = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let disp = e.get("disposition").cloned().unwrap_or(Value::Null);
    Err(DeskErr {
        code: if s("code").is_empty() { "FAILED".into() } else { s("code") },
        message: s("message"),
        suggestion: s("suggestion"),
        retry_safe: disp.get("retry").and_then(Value::as_str) == Some("safe"),
        delivery: disp.get("delivery").and_then(Value::as_str).unwrap_or("").to_string(),
    })
}

/// Runs one agent-browser command with --json and returns its `data`, or its error text.
pub fn browser(args: &[String], stdin: Option<&str>, timeout: Duration) -> Result<Value, String> {
    let mut all = args.to_vec();
    if !all.iter().any(|a| a == "--json") {
        all.insert(0, "--json".into());
    }
    let out = exec(BROWSER, &all, stdin, timeout)?;
    let Some(env) = last_json(&out.stdout) else {
        let why = if out.stderr.trim().is_empty() { out.stdout.clone() } else { out.stderr.clone() };
        return Err(format!("agent-browser exit {:?}: {}", out.code, short(&why, 300)));
    };
    if env.get("success").and_then(Value::as_bool) == Some(true) {
        return Ok(env.get("data").cloned().unwrap_or(Value::Null));
    }
    let err = match env.get("error") {
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
        None => "agent-browser failed".into(),
    };
    Err(err)
}

/// Words on a button that always need the person's OK before an agent presses it, whatever the AI
/// says: buying, paying, sending, deleting, publishing. `extra` comes from confirm_words in
/// config.json.
pub fn needs_ok(label: &str, extra: &[String]) -> bool {
    const WORDS: &[&str] = &[
        "buy", "pay", "pay now", "purchase", "checkout", "check out", "place order", "order now", "send", "send now",
        "delete", "delete forever", "remove account", "publish", "post", "tweet", "reply all", "transfer", "withdraw",
        "subscribe", "donate", "book now", "reserve", "confirm purchase", "confirm order", "confirm payment", "empty trash",
        // Signing a document, never "Sign in", "Sign up" or "Sign out".
        "sign document", "sign contract", "sign agreement", "sign here", "sign now", "sign and submit", "e sign", "esign",
        "add signature", "adopt and sign",
    ];
    let l = label.to_lowercase();
    let words: Vec<String> = l.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect();
    let joined = format!(" {} ", words.join(" "));
    WORDS.iter().map(|w| w.to_string()).chain(extra.iter().map(|w| w.to_lowercase()))
        .any(|w| !w.trim().is_empty() && joined.contains(&format!(" {} ", w.trim())))
}

/// Enter in a message, reply, comment or post box sends it, so it waits for the person's OK the same
/// way a Send button does. `keys` is what the agent presses; `box_name` is the box it last typed
/// into or clicked.
pub fn enter_sends(keys: &str, box_name: &str) -> bool {
    let k = keys.to_lowercase();
    let enter = k.split(|c: char| c.is_whitespace() || c == '+').any(|p| p == "enter" || p == "return");
    if !enter {
        return false;
    }
    let b = format!(" {} ", box_name.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "));
    [
        " message ", " messages ", " reply ", " comment ", " chat ", " tweet ", " post ", " compose ", " send ",
        " write a message ", " type a message ", " whatsapp ", " dm ", " email ", " review ",
    ]
    .iter()
    .any(|w| b.contains(w))
}

pub fn short(s: &str, n: usize) -> String {
    let t: String = s.chars().take(n).collect();
    if s.chars().count() > n { format!("{t}...") } else { t }
}

/// Makes a list of plain strings out of &str parts.
pub fn args(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

/// Checks both helpers once, a few seconds after start, and writes what it found to tandem.log.
pub fn health_check_in_background() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(3));
        check_desktop();
        check_browser();
    });
}

fn check_desktop() {
    match desktop(&args(&["version"]), None, Duration::from_secs(15)) {
        Ok(v) => {
            let ver = v.get("version").and_then(Value::as_str).unwrap_or("?").to_string();
            match desktop(&args(&["status"]), None, Duration::from_secs(20)) {
                Ok(st) => {
                    let acc = st
                        .pointer("/permissions/accessibility/state")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                        .to_string();
                    let ok = acc != "denied";
                    DESKTOP_OK.store(ok, Ordering::SeqCst);
                    crate::live::note(&format!(
                        "tools: agent-desktop {ver} {} (UI Automation: {acc})",
                        if ok { "ready" } else { "can't read this desktop, using the old way" }
                    ));
                }
                Err(e) => crate::live::note(&format!("tools: agent-desktop {ver} status failed, using the old way: {}", e.line())),
            }
        }
        Err(e) => crate::live::note(&format!("tools: agent-desktop not available, using the old way: {}", e.line())),
    }
}

fn check_browser() {
    match exec(BROWSER, &args(&["--version"]), None, Duration::from_secs(15)) {
        Ok(out) if out.code == Some(0) => {
            BROWSER_OK.store(true, Ordering::SeqCst);
            crate::live::note(&format!("tools: {} ready", out.stdout.trim()));
        }
        Ok(out) => crate::live::note(&format!(
            "tools: agent-browser did not start (exit {:?}): {}",
            out.code,
            short(out.stderr.trim(), 200)
        )),
        Err(e) => crate::live::note(&format!("tools: agent-browser not available, using the old way: {e}")),
    }
}

#[cfg(test)]
mod confirm_tests {
    use super::*;

    #[test]
    fn sign_in_is_not_signing() {
        assert!(!needs_ok("Sign in", &[]));
        assert!(!needs_ok("Sign up for free", &[]));
        assert!(!needs_ok("Sign out", &[]));
        assert!(needs_ok("Sign document", &[]));
        assert!(needs_ok("E-sign", &[]));
        assert!(needs_ok("Send", &[]));
        assert!(needs_ok("Place order", &[]));
    }

    #[test]
    fn enter_in_a_message_box_needs_ok() {
        assert!(enter_sends("enter", "Type a message"));
        assert!(enter_sends("ctrl+enter", "Reply"));
        assert!(enter_sends("Enter", "Add a comment..."));
        assert!(!enter_sends("enter", "Search"));
        assert!(!enter_sends("enter", "Address and search bar"));
        assert!(!enter_sends("tab", "Type a message"));
    }
}

/// Spots a move that flips something open and shut over and over (Gmail's compose box, a menu, a
/// panel): the same move made again from the same screen. The screen changes after each try, so the
/// "nothing changed" check alone misses it.
#[derive(Default)]
pub struct Cycle {
    seen: std::collections::VecDeque<(u64, String)>,
}

impl Cycle {
    /// Notes a move about to be made on this screen. True when the same move was already made twice
    /// from this same screen.
    pub fn repeat(&mut self, screen: u64, key: &str) -> bool {
        let n = self.seen.iter().filter(|(s, k)| *s == screen && k == key).count();
        self.seen.push_back((screen, key.to_string()));
        if self.seen.len() > 12 {
            self.seen.pop_front();
        }
        n >= 2
    }
}

/// A fingerprint of what a controls list shows, ignoring the references that change with every look
/// (@s8f3k2p9:e8, @e8, [12]).
pub fn screen_key(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for w in text.split_whitespace() {
        let id = w.starts_with('@') || (w.starts_with('[') && w.ends_with(']') && w[1..w.len() - 1].chars().all(|c| c.is_ascii_digit()));
        if !id {
            w.hash(&mut h);
        }
    }
    h.finish()
}

/// The words for a refused flip-flop move.
pub fn cycle_note(step: usize, label: &str) -> String {
    format!(
        "{step}. REFUSED: \"{label}\" was already done twice from this same screen; it only opens and closes the same thing. Leave it as it is now and do the next part of the job."
    )
}

#[cfg(test)]
mod cycle_tests {
    #[test]
    fn flip_flop() {
        let mut c = super::Cycle::default();
        let a = super::screen_key("@s1:e8 button \"Compose\"");
        let a2 = super::screen_key("@s2:e9 button \"Compose\"");
        assert_eq!(a, a2);
        assert!(!c.repeat(a, "click|Compose"));
        assert!(!c.repeat(9, "click|Close"));
        assert!(!c.repeat(a, "click|Compose"));
        assert!(!c.repeat(9, "click|Close"));
        assert!(c.repeat(a, "click|Compose"));
    }
}
