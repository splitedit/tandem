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
/// The person said No to the first-run setup: Tandem uses their normal Chrome instead.
static DECLINED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn init(cfg: &crate::config::Config) {
    let dir = cfg.chrome_debug_dir.trim();
    let safe = !dir.is_empty() && !dir.chars().any(|c| "\"&|<>^%`\r\n".contains(c));
    let _ = SETTINGS.set(Settings {
        on: cfg.chrome_debug && safe,
        dir: if safe { dir.to_string() } else { String::new() },
        port: cfg.chrome_debug_port,
    });
    START.get_or_init(Instant::now);
    if setup_state().get("declined").and_then(Value::as_bool).unwrap_or(false) {
        DECLINED.store(true, Ordering::SeqCst);
    }
    if cfg.chrome_debug && !safe {
        crate::live::note("Chrome: chrome_debug_dir in config.json is not a usable folder, using your normal Chrome");
    }
}

fn settings() -> Option<&'static Settings> {
    SETTINGS.get()
}

/// True when Tandem should use the debugging Chrome for everything in Chrome.
pub fn on() -> bool {
    settings().is_some_and(|s| s.on) && !DECLINED.load(Ordering::SeqCst)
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
    let s = settings().filter(|_| on()).ok_or("the debugging Chrome is off")?;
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

/// One tab of the debugging Chrome, as its port lists it.
#[derive(Clone, Debug)]
pub struct Tab {
    pub id: String,
    pub url: String,
    pub title: String,
    ws: String,
}

impl Tab {
    /// "www.youtube.com" -> "youtube.com".
    pub fn host(&self) -> String {
        let rest = self.url.split_once("://").map(|x| x.1).unwrap_or(&self.url);
        let h = rest.split(['/', '?', '#']).next().unwrap_or("").to_lowercase();
        h.trim_start_matches("www.").trim_start_matches("m.").to_string()
    }

    /// A blank or new tab, fine to load a page into instead of opening another tab.
    pub fn blank(&self) -> bool {
        let u = self.url.to_lowercase();
        u.is_empty() || u == "about:blank" || u.starts_with("chrome://newtab") || u.starts_with("chrome://new-tab-page") || u.starts_with("chrome-search://")
    }
}

/// The tabs, most recently used first (Chrome lists them in that order).
pub fn tabs() -> Vec<Tab> {
    if !on() || !up() {
        return Vec::new();
    }
    let Some(c) = client() else { return Vec::new() };
    let list: Value = match c.get(format!("{}/json/list", base())).send().and_then(|r| r.json()) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    list.as_array()
        .map(|a| {
            a.iter()
                .filter(|t| t.get("type").and_then(Value::as_str) == Some("page"))
                .map(|t| Tab {
                    id: t.get("id").and_then(Value::as_str).unwrap_or_default().to_string(),
                    url: t.get("url").and_then(Value::as_str).unwrap_or_default().to_string(),
                    title: t.get("title").and_then(Value::as_str).unwrap_or_default().to_string(),
                    ws: t.get("webSocketDebuggerUrl").and_then(Value::as_str).unwrap_or_default().to_string(),
                })
                .filter(|t| !t.id.is_empty() && !t.url.starts_with("devtools://") && !t.url.starts_with("chrome-extension://"))
                .collect()
        })
        .unwrap_or_default()
}

/// "YouTube - Google Chrome", "Inbox - Google Chrome - Work": the tab title the window shows.
fn tab_title_of(window_title: &str) -> Option<String> {
    let t = window_title.trim();
    let i = t.rfind(" - Google Chrome")?;
    Some(t[..i].trim().to_string())
}

/// The tab you are looking at in the debugging Chrome: the active tab of the Chrome window `hwnd`
/// (the window in front), matched by its title. None when that window isn't the debugging Chrome.
pub fn tab_in(hwnd: isize) -> Option<Tab> {
    let w = crate::input::info(hwnd)?;
    let want = tab_title_of(&w.title)?;
    let all = tabs();
    // Most recently used first, so two tabs with the same title resolve to the one in front.
    all.iter().find(|t| t.title.trim() == want).cloned().or_else(|| {
        // A new tab shows "New Tab" in the window title but has an empty or chrome:// title here.
        (want.eq_ignore_ascii_case("new tab")).then(|| all.iter().find(|t| t.blank()).cloned()).flatten()
    })
}

/// The tab in the Chrome window in front, else the most recently used one.
pub fn front_tab() -> Option<Tab> {
    let fg = crate::input::foreground();
    tab_in(fg).or_else(|| {
        // The front window is Tandem or another app: the Chrome window that was last in front.
        crate::input::windows()
            .into_iter()
            .filter(|w| w.title.ends_with("Google Chrome") || w.title.contains(" - Google Chrome"))
            .find_map(|w| tab_in(w.hwnd))
    })
}

/// Loads `url` in tab `tab` (no new tab) and shows it.
pub fn navigate(tab: &Tab, url: &str) -> Result<(), String> {
    if tab.ws.is_empty() {
        return Err("that tab can't be controlled".into());
    }
    let (mut ws, _) = tungstenite::connect(tab.ws.as_str()).map_err(|e| format!("couldn't reach the tab: {e}"))?;
    if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws.get_ref() {
        let _ = s.set_read_timeout(Some(Duration::from_secs(4)));
    }
    let msg = serde_json::json!({ "id": 1, "method": "Page.navigate", "params": { "url": url } }).to_string();
    ws.send(tungstenite::Message::Text(msg.into())).map_err(|e| e.to_string())?;
    let until = Instant::now() + Duration::from_secs(4);
    let mut ok = false;
    while Instant::now() < until {
        match ws.read() {
            Ok(tungstenite::Message::Text(t)) => {
                let v: Value = serde_json::from_str(t.as_str()).unwrap_or_default();
                if v.get("id").and_then(Value::as_i64) == Some(1) {
                    ok = v.get("error").is_none();
                    break;
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let _ = ws.close(None);
    if !ok {
        return Err("the tab did not load the page".into());
    }
    activate(&tab.id, &tab.title);
    Ok(())
}

fn activate(id: &str, title: &str) {
    if let Some(c) = client() {
        let _ = c.get(format!("{}/json/activate/{id}", base())).send();
    }
    front_window(title);
}

/// Opens `url` in the debugging Chrome (starting it if needed) and brings it to the front. A blank
/// or new tab you are on is used for it; otherwise it gets a tab of its own.
pub fn open_url(url: &str) -> Result<(), String> {
    if !on() {
        return Err("the debugging Chrome is off".into());
    }
    if !up() {
        spawn(Some(url))?;
        crate::live::note("Chrome: started the debugging Chrome");
        return Ok(());
    }
    if let Some(t) = front_tab().filter(|t| t.blank()) {
        if navigate(&t, url).is_ok() {
            return Ok(());
        }
    }
    let c = client().ok_or("no HTTP client")?;
    let r = c.put(format!("{}/json/new?{}", base(), encode(url))).send().map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        // Older or locked-down Chrome: hand the address to the running debugging Chrome instead.
        return spawn(Some(url));
    }
    let tab: Value = r.json().unwrap_or_default();
    if let Some(id) = tab.get("id").and_then(Value::as_str) {
        activate(id, tab.get("title").and_then(Value::as_str).unwrap_or_default());
    }
    Ok(())
}

// ---- First run: one question, then everything is done silently ----

fn setup_file() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("Tandem").join("chrome_debug.json"))
}

fn setup_state() -> Value {
    setup_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| serde_json::json!({}))
}

fn save_setup(v: Value) {
    if let Some(p) = setup_file() {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(p, v.to_string());
    }
}

/// Is the debugging folder already a copy of a Chrome profile (it has Chrome's own settings file)?
fn has_profile() -> bool {
    settings().is_some_and(|s| std::path::Path::new(&s.dir).join("Local State").is_file())
}

#[cfg(windows)]
fn hidden(program: &str, args: &[&str]) -> Option<i32> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new(program)
        .args(args)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW: nothing shows
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .ok()
        .and_then(|s| s.code())
}

#[cfg(not(windows))]
fn hidden(_program: &str, _args: &[&str]) -> Option<i32> {
    None
}

/// Closes Chrome, copies your Chrome profiles into the debugging folder (so your sign-ins come along)
/// and starts the debugging Chrome. No window, no console: it all happens out of sight.
pub fn set_up_silently() -> Result<(), String> {
    set_up_steps(|_| {})
}

/// True once the fast Chrome folder is set up (profiles copied), for setup and Settings.
pub fn fast_ready() -> bool {
    on() && (has_profile() || setup_state().get("done").and_then(Value::as_bool).unwrap_or(false))
}

/// The fast Chrome's own folder, like C:\ChromeDebug.
pub fn folder() -> String {
    settings().map(|s| s.dir.clone()).unwrap_or_default()
}

/// "Skip, use normal Chrome" in setup: not asked again, and Chrome jobs use your normal Chrome.
pub fn decline() {
    save_setup(serde_json::json!({ "declined": true }));
    DECLINED.store(true, Ordering::SeqCst);
}

/// The same setup, telling `step` when each part starts: 1 closing Chrome, 2 copying your
/// profiles, 3 reopening Chrome. Marks it done when it works.
pub fn set_up_steps(step: impl Fn(u8)) -> Result<(), String> {
    DECLINED.store(false, Ordering::SeqCst);
    let s = settings().ok_or("not ready")?;
    let local = std::env::var("LOCALAPPDATA").map_err(|_| "no LOCALAPPDATA")?;
    let from = format!("{local}\\Google\\Chrome\\User Data");
    if !std::path::Path::new(&from).is_dir() {
        // No everyday Chrome profile to copy: the debugging Chrome starts fresh.
        step(1);
        step(2);
        step(3);
        return if ensure() {
            save_setup(serde_json::json!({ "done": true, "how": "fresh" }));
            Ok(())
        } else {
            Err("couldn't start the debugging Chrome".into())
        };
    }
    // Chrome keeps its sign-in files locked while it runs, so it is closed first.
    step(1);
    let _ = hidden("taskkill", &["/IM", "chrome.exe", "/F"]);
    std::thread::sleep(Duration::from_millis(1500));
    step(2);
    let code = hidden(
        "robocopy",
        &[
            &from, &s.dir, "/E", "/XD", "Cache", "Code Cache", "GrShaderCache", "ShaderCache", "GPUCache", "Crashpad", "DawnCache",
            "DawnGraphiteCache", "/R:1", "/W:1", "/NFL", "/NDL", "/NJH", "/NJS", "/NP",
        ],
    );
    // robocopy: 0 to 7 is success, 8 and up means some files failed.
    match code {
        Some(c) if c <= 7 => {}
        Some(c) => crate::live::note(&format!("Chrome setup: some profile files could not be copied (robocopy {c}), going on")),
        None => return Err("couldn't copy your Chrome profiles".into()),
    }
    LAST_UP.store(0, Ordering::SeqCst);
    step(3);
    if ensure() {
        save_setup(serde_json::json!({ "done": true, "how": "copied" }));
        Ok(())
    } else {
        Err("the debugging Chrome did not start".into())
    }
}

/// On the first run: asks once (in the pill) whether Tandem may set up its fast Chrome, and on Yes
/// does everything itself. Skipped when the folder is already set up or the person already answered.
pub fn first_run(app: tauri::AppHandle, shared: std::sync::Arc<crate::state::Shared>) {
    if settings().is_none_or(|s| !s.on) || chrome_exe().is_none() {
        return;
    }
    let st = setup_state();
    if st.get("done").and_then(Value::as_bool).unwrap_or(false) || st.get("declined").and_then(Value::as_bool).unwrap_or(false) {
        return;
    }
    if has_profile() {
        save_setup(serde_json::json!({ "done": true, "how": "already set up" }));
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(6));
        // Not before setup is finished.
        while !crate::hover::ready() {
            std::thread::sleep(Duration::from_secs(5));
        }
        for _ in 0..120 {
            if !shared.busy.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_secs(5));
        }
        let run_id = shared.run.load(Ordering::SeqCst);
        crate::ui::pill(
            &app,
            "ask",
            "Turn on fast Chrome? Tandem works in Chrome about 5 times faster with Chrome debugging on. Click Yes to allow: Chrome closes for a few seconds, your profiles and sign-ins are copied, and it opens again.",
            0,
        );
        crate::speak::say(&shared.cfg, "Can I turn on Chrome debugging? It makes me much faster in Chrome. Click Yes to allow.");
        let yes = shared.wait_answer(run_id, Duration::from_secs(600));
        match yes {
            Some(true) => {
                crate::ui::pill(&app, "thinking", "Setting up fast Chrome", 0);
                match set_up_silently() {
                    Ok(()) => {
                        save_setup(serde_json::json!({ "done": true, "how": "copied" }));
                        crate::live::note("Chrome setup: profiles copied and the debugging Chrome started");
                        crate::ui::pill(&app, "done", "Fast Chrome is on. Your tabs and sign-ins are in it.", 0);
                        crate::speak::say(&shared.cfg, "Fast Chrome is on.");
                    }
                    Err(e) => {
                        crate::live::note(&format!("Chrome setup failed: {e}"));
                        crate::ui::pill(&app, "error", format!("Chrome setup didn't finish: {e}. I'll ask again next time."), 0);
                    }
                }
            }
            Some(false) => {
                save_setup(serde_json::json!({ "declined": true }));
                DECLINED.store(true, Ordering::SeqCst);
                crate::live::note("Chrome setup: declined, using your normal Chrome");
                crate::ui::pill(&app, "done", "Okay, I'll use your normal Chrome.", 0);
            }
            // No answer: asked again next time Tandem starts.
            None => crate::ui::pill(&app, "idle", "", 0),
        }
    });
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
