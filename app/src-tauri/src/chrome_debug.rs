//! The debugging Chrome: Tandem's own Chrome window, started with remote debugging on a fixed port
//! and its own profile folder (C:\ChromeDebug by default, a copy of your Chrome profiles). Chrome 136
//! and newer refuse remote debugging on your everyday profile folder, so this separate folder is
//! what lets Tandem work in Chrome directly, which is much faster than screenshots.
//!
//! When "chrome_debug" is on (the default), everything Tandem does in Chrome goes here: "open
//! Chrome", web addresses, searches and browser agents. If that Chrome isn't running, Tandem starts
//! it. Set "chrome_debug": false in config.json to go back to your normal Chrome.
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

struct Settings {
    on: bool,
    dir: String,
    port: u16,
}

static SETTINGS: OnceLock<Settings> = OnceLock::new();
/// When the port last answered (ms since start), so a run of browser commands checks it only once.
static LAST_UP: AtomicU64 = AtomicU64::new(0);
static START: OnceLock<Instant> = OnceLock::new();

pub fn init(cfg: &crate::config::Config) {
    let dir = cfg.chrome_debug_dir.trim();
    let safe = !dir.is_empty() && !dir.chars().any(|c| "\"&|<>^%`\r\n".contains(c));
    let _ = SETTINGS.set(Settings {
        on: cfg.chrome_debug && safe,
        dir: if safe { dir.to_string() } else { String::new() },
        port: cfg.chrome_debug_port,
    });
    START.get_or_init(Instant::now);
    if cfg.chrome_debug && !safe {
        crate::live::note("Chrome: chrome_debug_dir in config.json is not a usable folder, using your normal Chrome");
    }
}

fn settings() -> Option<&'static Settings> {
    SETTINGS.get()
}

/// True when Tandem should use the debugging Chrome for everything in Chrome.
pub fn on() -> bool {
    settings().is_some_and(|s| s.on)
}

fn port() -> u16 {
    settings().map(|s| s.port).unwrap_or(9222)
}

fn base() -> String {
    format!("http://127.0.0.1:{}", port())
}

fn now_ms() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn client() -> Option<&'static reqwest::blocking::Client> {
    static C: OnceLock<Option<reqwest::blocking::Client>> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::blocking::Client::builder()
            .timeout(Duration::from_millis(1500))
            .connect_timeout(Duration::from_millis(400))
            .no_proxy()
            .build()
            .ok()
    })
    .as_ref()
}

/// Is the debugging Chrome answering on its port right now?
pub fn up() -> bool {
    let t = now_ms();
    let last = LAST_UP.load(Ordering::SeqCst);
    if last > 0 && t.saturating_sub(last) < 3000 {
        return true;
    }
    let ok = client()
        .and_then(|c| c.get(format!("{}/json/version", base())).send().ok())
        .is_some_and(|r| r.status().is_success());
    LAST_UP.store(if ok { t.max(1) } else { 0 }, Ordering::SeqCst);
    ok
}

#[cfg(windows)]
fn chrome_exe() -> Option<std::path::PathBuf> {
    ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().find_map(|var| {
        let p = std::path::PathBuf::from(std::env::var(var).ok()?).join("Google\\Chrome\\Application\\chrome.exe");
        p.is_file().then_some(p)
    })
}

#[cfg(not(windows))]
fn chrome_exe() -> Option<std::path::PathBuf> {
    None
}

/// The profile last used in the debugging folder, so Chrome skips "Who's using Chrome?".
fn last_profile(dir: &str) -> Option<String> {
    let text = std::fs::read_to_string(std::path::Path::new(dir).join("Local State")).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let p = v.get("profile")?.get("last_used")?.as_str()?.trim().to_string();
    let ok = !p.is_empty() && p.len() < 40 && p.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '_' || c == '-');
    ok.then_some(p)
}

/// Starts the debugging Chrome (on `url` if given). Doesn't wait.
fn spawn(url: Option<&str>) -> Result<(), String> {
    let s = settings().filter(|s| s.on).ok_or("the debugging Chrome is off")?;
    let exe = chrome_exe().ok_or("Chrome is not installed")?;
    if !std::path::Path::new(&s.dir).is_dir() {
        crate::live::note(&format!(
            "Chrome: {} does not exist yet, so the debugging Chrome starts with a new, empty profile. Copy your Chrome profiles there to keep your sign-ins.",
            s.dir
        ));
    }
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(format!("--remote-debugging-port={}", s.port)).arg(format!("--user-data-dir={}", s.dir));
    if let Some(p) = last_profile(&s.dir) {
        cmd.arg(format!("--profile-directory={p}"));
    }
    if let Some(u) = url {
        cmd.arg(u);
    }
    cmd.spawn().map(|_| ()).map_err(|e| format!("couldn't start the debugging Chrome: {e}"))
}

/// Makes sure the debugging Chrome is running, starting it if needed. True once its port answers.
pub fn ensure() -> bool {
    if !on() {
        return false;
    }
    if up() {
        return true;
    }
    if let Err(e) = spawn(None) {
        crate::live::note(&format!("Chrome: {e}"));
        return false;
    }
    crate::live::note("Chrome: started the debugging Chrome");
    wait_up(Duration::from_secs(8))
}

fn wait_up(max: Duration) -> bool {
    let until = Instant::now() + max;
    while Instant::now() < until {
        std::thread::sleep(Duration::from_millis(150));
        if up() {
            return true;
        }
    }
    false
}

/// What agent-browser is told to attach to: the debugging Chrome's port when it's in use, else the
/// old auto-connect to your normal Chrome.
pub fn target_args() -> Vec<String> {
    if on() && ensure() {
        vec!["--cdp".into(), port().to_string()]
    } else {
        vec!["--auto-connect".into()]
    }
}

/// Every character outside the plain URL set becomes %XX, so Chrome's /json/new reads the address
/// back exactly (it unescapes its query once).
fn encode(url: &str) -> String {
    let mut out = String::new();
    for b in url.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Brings the Chrome window showing `title` to the front.
fn front_window(title: &str) {
    let t = title.trim().to_lowercase();
    let wins = crate::input::windows();
    let hit = wins
        .iter()
        .find(|w| crate::input::is_browser_title(&w.title) && !t.is_empty() && w.title.to_lowercase().starts_with(&t))
        .or_else(|| wins.iter().find(|w| w.title.to_lowercase().contains("google chrome")));
    if let Some(w) = hit {
        crate::input::bring_to_front(w.hwnd);
    }
}

/// Shows the debugging Chrome's current tab in front, starting Chrome if it isn't running.
pub fn show() -> Result<(), String> {
    if !on() {
        return Err("the debugging Chrome is off".into());
    }
    if !up() {
        spawn(None)?;
        crate::live::note("Chrome: started the debugging Chrome");
        return Ok(());
    }
    let c = client().ok_or("no HTTP client")?;
    let list: Value = c.get(format!("{}/json/list", base())).send().and_then(|r| r.json()).map_err(|e| e.to_string())?;
    let page = list.as_array().and_then(|a| a.iter().find(|t| t.get("type").and_then(Value::as_str) == Some("page")).cloned());
    match page {
        Some(p) => {
            let id = p.get("id").and_then(Value::as_str).unwrap_or_default();
            let _ = c.get(format!("{}/json/activate/{id}", base())).send();
            front_window(p.get("title").and_then(Value::as_str).unwrap_or_default());
        }
        // Running with no window open: a new window.
        None => spawn(None)?,
    }
    Ok(())
}

/// Opens `url` in a new tab of the debugging Chrome (starting it if needed) and brings it to the front.
pub fn open_url(url: &str) -> Result<(), String> {
    if !on() {
        return Err("the debugging Chrome is off".into());
    }
    if !up() {
        spawn(Some(url))?;
        crate::live::note("Chrome: started the debugging Chrome");
        return Ok(());
    }
    let c = client().ok_or("no HTTP client")?;
    let r = c.put(format!("{}/json/new?{}", base(), encode(url))).send().map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        // Older or locked-down Chrome: hand the address to the running debugging Chrome instead.
        return spawn(Some(url));
    }
    let tab: Value = r.json().unwrap_or_default();
    if let Some(id) = tab.get("id").and_then(Value::as_str) {
        let _ = c.get(format!("{}/json/activate/{id}", base())).send();
    }
    front_window(tab.get("title").and_then(Value::as_str).unwrap_or_default());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_every_special_character() {
        assert_eq!(encode("https://a.com/s?q=lofi%20beats&x=1"), "https%3A%2F%2Fa.com%2Fs%3Fq%3Dlofi%2520beats%26x%3D1");
        assert_eq!(encode("abc-._~"), "abc-._~");
    }
}
