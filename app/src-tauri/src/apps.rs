// Finds the apps installed on this PC by name, so "open CapCut" works for any app a person
// has, not just a few well-known ones. The Start menu already lists every desktop and Store app
// together with an id Windows can launch, so that is the source of truth.
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct App {
    pub name: String,
    /// The Start menu launch id. It works the same for classic programs and Store apps.
    pub id: String,
}

static CACHE: Mutex<Option<(Instant, Vec<App>)>> = Mutex::new(None);
const FRESH: Duration = Duration::from_secs(600);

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

#[cfg(not(windows))]
fn scan() -> Vec<App> {
    Vec::new()
}

/// Every installed app, remembered for ten minutes so lookups are instant.
fn apps() -> Vec<App> {
    if let Ok(g) = CACHE.lock() {
        if let Some((t, v)) = g.as_ref() {
            if t.elapsed() < FRESH && !v.is_empty() {
                return v.clone();
            }
        }
    }
    let v = scan();
    if let Ok(mut g) = CACHE.lock() {
        *g = Some((Instant::now(), v.clone()));
    }
    v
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

pub fn launch(app: &App) -> Result<(), String> {
    // A browser that is already open is brought to the front, never opened again as a second window.
    if let Some(b) = browser_name(app) {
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
    std::process::Command::new("explorer.exe")
        .arg(format!("shell:AppsFolder\\{}", app.id))
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("couldn't open {}: {e}", app.name))
}
