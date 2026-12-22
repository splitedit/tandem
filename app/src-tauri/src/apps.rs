// Finds the apps installed on this PC by name, so "open CapCut" works for any app a person
// has, not just a few well-known ones. The Start menu already lists every desktop and Store app
// together with an id Windows can launch, so that is the source of truth.
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct App {
    pub name: String,
    /// The Start menu launch id. It works the same for classic programs and Store apps.
    pub id: String,
}

static CACHE: Mutex<Option<(Instant, Vec<App>)>> = Mutex::new(None);
/// The list is read again once a day, in the background. An app that isn't on it (one installed
/// since) makes Tandem read it again at once, at most once a minute.
const FRESH: Duration = Duration::from_secs(24 * 3600);
const MISS_RESCAN: Duration = Duration::from_secs(60);
static LAST_SCAN: Mutex<Option<Instant>> = Mutex::new(None);
static REFRESHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// %APPDATA%\Tandem\apps.json: the list saved on the first run after install, so every start loads
/// it in a moment instead of asking Windows again.
fn saved_file() -> Option<std::path::PathBuf> {
    let base = std::env::var("APPDATA").ok()?;
    Some(std::path::PathBuf::from(base).join("Tandem").join("apps.json"))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Saved {
    saved_ms: u64,
    apps: Vec<App>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn load_saved() -> Option<(Instant, Vec<App>)> {
    let text = std::fs::read_to_string(saved_file()?).ok()?;
    let s: Saved = serde_json::from_str(&text).ok()?;
    if s.apps.is_empty() {
        return None;
    }
    let age = Duration::from_millis(now_ms().saturating_sub(s.saved_ms));
    // An old list still loads at once; when it is past a day, it counts as stale and is read again
    // in the background.
    let at = Instant::now().checked_sub(age).unwrap_or_else(|| Instant::now().checked_sub(FRESH).unwrap_or_else(Instant::now));
    Some((at, s.apps))
}

fn save(v: &[App]) {
    let Some(f) = saved_file() else { return };
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(text) = serde_json::to_string(&Saved { saved_ms: now_ms(), apps: v.to_vec() }) {
        let tmp = f.with_extension("tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &f);
        }
    }
}

/// Asks Windows for the list now, keeps it and saves it. An empty answer keeps the old list.
fn rescan() -> Vec<App> {
    if let Ok(mut g) = LAST_SCAN.lock() {
        *g = Some(Instant::now());
    }
    let v = scan();
    if v.is_empty() {
        return CACHE.lock().ok().and_then(|g| g.as_ref().map(|(_, v)| v.clone())).unwrap_or_default();
    }
    if let Ok(mut g) = CACHE.lock() {
        *g = Some((Instant::now(), v.clone()));
    }
    save(&v);
    v
}

fn refresh_quietly() {
    if REFRESHING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        let _ = rescan();
        REFRESHING.store(false, std::sync::atomic::Ordering::SeqCst);
    });
}

/// The app wasn't found: an app installed since the last read. Read again at once (at most once
/// a minute) and say whether to look again.
fn rescan_on_miss() -> bool {
    let recent = LAST_SCAN.lock().ok().and_then(|g| *g).is_some_and(|t| t.elapsed() < MISS_RESCAN);
    if recent {
        return false;
    }
    !rescan().is_empty()
}

#[cfg(windows)]
fn scan() -> Vec<App> {
    use std::os::windows::process::CommandExt;
    let script = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-StartApps | ForEach-Object { $_.Name + \"`t\" + $_.AppID }";
    let Ok(out) = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", script])
        .stdin(std::process::Stdio::null())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW: never shows, never takes focus
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let (name, id) = l.split_once('\t')?;
            let (name, id) = (name.trim(), id.trim());
            if name.is_empty() || id.is_empty() {
                None
            } else {
                Some(App {
                    name: name.to_string(),
                    id: id.to_string(),
                })
            }
        })
        .collect()
}

/// Every app in the Applications folders (the id is the app's path).
#[cfg(target_os = "macos")]
fn scan() -> Vec<App> {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut out = Vec::new();
    for dir in [
        "/Applications".to_string(),
        "/Applications/Utilities".to_string(),
        "/System/Applications".to_string(),
        "/System/Applications/Utilities".to_string(),
        format!("{home}/Applications"),
    ] {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().map(|x| x == "app").unwrap_or(false) {
                if let Some(n) = p.file_stem() {
                    out.push(App { name: n.to_string_lossy().to_string(), id: p.to_string_lossy().to_string() });
                }
            }
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    out
}

/// Every app the desktop shows in its menu: the .desktop files (the id is the file's path).
#[cfg(target_os = "linux")]
fn scan() -> Vec<App> {
    let home = std::env::var("HOME").unwrap_or_default();
    let data_home = std::env::var("XDG_DATA_HOME").unwrap_or_else(|_| format!("{home}/.local/share"));
    let data_dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    let mut dirs: Vec<String> = vec![data_home];
    dirs.extend(data_dirs.split(':').filter(|d| !d.is_empty()).map(str::to_string));
    dirs.push("/var/lib/flatpak/exports/share".into());
    dirs.push(format!("{home}/.local/share/flatpak/exports/share"));
    dirs.push("/var/lib/snapd/desktop".into());
    let mut out = Vec::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(std::path::Path::new(&d).join("applications")) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().map(|x| x != "desktop").unwrap_or(true) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&p) else { continue };
            let mut in_entry = false;
            let (mut name, mut hidden, mut app) = (String::new(), false, false);
            for line in text.lines() {
                let l = line.trim();
                if l.starts_with('[') {
                    in_entry = l == "[Desktop Entry]";
                    continue;
                }
                if !in_entry {
                    continue;
                }
                if let Some(v) = l.strip_prefix("Name=") {
                    if name.is_empty() {
                        name = v.trim().to_string();
                    }
                } else if l == "NoDisplay=true" || l == "Hidden=true" {
                    hidden = true;
                } else if l == "Type=Application" {
                    app = true;
                }
            }
            if app && !hidden && !name.is_empty() {
                out.push(App { name, id: p.to_string_lossy().to_string() });
            }
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    out
}

#[cfg(not(windows))]
fn unix_launch(app: &App) -> Result<(), String> {
    use std::process::{Command, Stdio};
    #[cfg(target_os = "macos")]
    let r = Command::new("open").arg("-a").arg(&app.id).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(|_| ());
    #[cfg(not(target_os = "macos"))]
    let r = {
        let id = std::path::Path::new(&app.id);
        let stem = id.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let quiet = |c: &mut Command| {
            c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        };
        let mut gio = Command::new("gio");
        gio.arg("launch").arg(&app.id);
        quiet(&mut gio);
        let mut gtk = Command::new("gtk-launch");
        gtk.arg(&stem);
        quiet(&mut gtk);
        gio.spawn().or_else(|_| gtk.spawn()).map(|_| ()).or_else(|_| {
            // Neither helper is installed: run the file's Exec line ourselves.
            let text = std::fs::read_to_string(&app.id).map_err(|e| std::io::Error::other(e.to_string()))?;
            let exec = text
                .lines()
                .find_map(|l| l.trim().strip_prefix("Exec="))
                .ok_or_else(|| std::io::Error::other("no Exec line"))?;
            let exec: String = exec.split_whitespace().filter(|w| !w.starts_with('%')).collect::<Vec<_>>().join(" ");
            let mut sh = Command::new("sh");
            sh.arg("-c").arg(exec);
            quiet(&mut sh);
            sh.spawn().map(|_| ())
        })
    };
    r.map_err(|e| format!("couldn't open {}: {e}", app.name))
}

/// Every installed app: kept in memory for a day, loaded from the saved file at start, so a
/// lookup never waits for Windows except on the very first run.
fn apps() -> Vec<App> {
    let mut stale = None;
    if let Ok(mut g) = CACHE.lock() {
        if g.is_none() {
            *g = load_saved();
        }
        if let Some((t, v)) = g.as_ref() {
            if !v.is_empty() {
                if t.elapsed() < FRESH {
                    return v.clone();
                }
                stale = Some(v.clone());
            }
        }
    }
    if let Some(v) = stale {
        refresh_quietly();
        return v;
    }
    rescan()
}

/// App names to tell the speech service to listen out for ("CapCut", "DaVinci Resolve"), so they
/// are heard right. Only from the list already read: never waits for a scan.
pub fn keyterms(n: usize) -> Vec<String> {
    let list = match CACHE.lock() {
        Ok(g) => g.as_ref().map(|(_, v)| v.clone()).unwrap_or_default(),
        Err(_) => return Vec::new(),
    };
    let mut out: Vec<String> = Vec::new();
    for a in list {
        let name = a.name.trim().to_string();
        let lower = name.to_lowercase();
        if name.len() < 3
            || name.len() > 32
            || name.chars().any(|c| c.is_ascii_digit())
            || ["uninstall", "readme", "release notes", "documentation", "help", "setup", "update"].iter().any(|b| lower.contains(*b))
            || out.iter().any(|o| o.eq_ignore_ascii_case(&name))
        {
            continue;
        }
        out.push(name);
        if out.len() >= n {
            break;
        }
    }
    out
}

/// Reads the app list on a background thread, so the first "open X" doesn't wait for it.
pub fn refresh_in_background() {
    std::thread::spawn(|| {
        let _ = apps();
    });
}

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Best match for what the person said: "capcut", "premiere pro", "davinci resolve"...
/// Exact name first, then names that start with it, contain it, or contain all its words.
pub fn find(query: &str) -> Option<App> {
    find_in(query).or_else(|| if rescan_on_miss() { find_in(query) } else { None })
}

fn find_in(query: &str) -> Option<App> {
    let q = norm(query);
    if q.is_empty() {
        return None;
    }
    let words: Vec<String> = query
        .split_whitespace()
        .map(norm)
        .filter(|w| !w.is_empty())
        .collect();
    apps()
        .into_iter()
        .filter_map(|a| {
            let lower = a.name.to_lowercase();
            if ["uninstall", "readme", "release notes", "documentation"]
                .iter()
                .any(|b| lower.contains(*b))
            {
                return None;
            }
            let n = norm(&a.name);
            if n.is_empty() {
                return None;
            }
            let rank: u8 = if n == q {
                0
            } else if n.starts_with(&q) {
                1
            } else if n.contains(&q) {
                2
            } else if words.len() > 1 && words.iter().all(|w| n.contains(w.as_str())) {
                3
            } else if n.len() >= 4 && q.contains(&n) {
                4
            } else {
                return None;
            };
            Some((rank, a.name.len(), a))
        })
        .min_by_key(|(rank, len, _)| (*rank, *len))
        .map(|(_, _, a)| a)
}

/// Only a whole, unambiguous app name: "notepad" finds Notepad, but "note" finds nothing, and
/// neither does a name that is the start of a longer app's name. Used to open apps while the
/// person is still talking, so it must never guess.
pub fn find_exact(query: &str) -> Option<App> {
    find_exact_in(query)
}

fn find_exact_in(query: &str) -> Option<App> {
    let q = norm(query);
    if q.len() < 3 {
        return None;
    }
    let all = apps();
    let hit = all.iter().find(|a| norm(&a.name) == q)?.clone();
    let longer = all.iter().any(|a| {
        let n = norm(&a.name);
        n.len() > q.len() && n.starts_with(&q)
    });
    if longer {
        None
    } else {
        Some(hit)
    }
}

const BROWSERS: [&str; 6] = ["chrome", "edge", "firefox", "brave", "opera", "vivaldi"];

fn browser_name(app: &App) -> Option<&'static str> {
    let n = app.name.to_lowercase();
    BROWSERS.iter().copied().find(|b| n.contains(b))
}

/// The profile Chrome used last, read from its own settings file. Starting Chrome on that profile
/// skips the "Who's using Chrome?" screen, which an agent could not get past.
#[cfg(windows)]
fn chrome_last_profile() -> Option<String> {
    let base = std::env::var("LOCALAPPDATA").ok()?;
    let text = std::fs::read_to_string(format!("{base}\\Google\\Chrome\\User Data\\Local State")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let p = v.get("profile")?.get("last_used")?.as_str()?.trim().to_string();
    // It becomes a command line option, so only plain folder names are accepted.
    let ok = !p.is_empty() && p.len() < 40 && p.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '_' || c == '-');
    ok.then_some(p)
}

#[cfg(windows)]
fn chrome_exe() -> Option<std::path::PathBuf> {
    ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().find_map(|var| {
        let p = std::path::PathBuf::from(std::env::var(var).ok()?).join("Google\\Chrome\\Application\\chrome.exe");
        p.is_file().then_some(p)
    })
}

/// Opens the app and waits only until its window shows (at most `max`), not until it has loaded.
/// True when a window with its name, or a new window in front, appeared.
pub fn launch_and_wait(app: &App, max: Duration) -> Result<bool, String> {
    let before: Vec<isize> = crate::input::windows().into_iter().map(|w| w.hwnd).collect();
    let name = app.name.to_lowercase();
    let first = name.split_whitespace().next().unwrap_or("").to_string();
    launch(app)?;
    let until = Instant::now() + max;
    while Instant::now() < until {
        std::thread::sleep(Duration::from_millis(80));
        let fg = crate::input::foreground();
        if let Some(w) = crate::input::info(fg) {
            let t = w.title.to_lowercase();
            if t.contains(&name) || (first.len() >= 4 && t.contains(&first)) || (!before.contains(&fg) && !crate::input::is_own(fg)) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

pub fn launch(app: &App) -> Result<(), String> {
    // A browser that is already open is brought to the front, never opened again as a second window.
    if let Some(b) = browser_name(app) {
        // "Open Chrome" shows the debugging Chrome, never the everyday one.
        if b == "chrome" && crate::chrome_debug::on() && crate::chrome_debug::show().is_ok() {
            return Ok(());
        }
        let existing = crate::input::windows()
            .into_iter()
            .find(|w| crate::input::is_browser_title(&w.title) && w.title.to_lowercase().contains(b));
        if let Some(w) = existing {
            crate::input::bring_to_front(w.hwnd);
            return Ok(());
        }
        #[cfg(windows)]
        if b == "chrome" {
            if let (Some(exe), Some(profile)) = (chrome_exe(), chrome_last_profile()) {
                if std::process::Command::new(exe)
                    .arg(format!("--profile-directory={profile}"))
                    .spawn()
                    .is_ok()
                {
                    return Ok(());
                }
            }
        }
    }
    #[cfg(windows)]
    let r = std::process::Command::new("explorer.exe")
        .arg(format!("shell:AppsFolder\\{}", app.id))
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("couldn't open {}: {e}", app.name));
    #[cfg(not(windows))]
    let r = unix_launch(app);
    r
}
