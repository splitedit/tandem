//! Jobs that worked before, done again with no AI. When a one-agent job finishes, its moves are kept (which control, by its name and kind, and what was typed or
//! pressed), under exactly the words that were said. Saying the same words again with that app open
//! does the same moves straight away, checking each control is still there by name. If the screen
//! looks different, it stops, says so, and the saved moves are dropped so the AI does it fresh next
//! time. Kept in %APPDATA%\Tandem\replays.json. Nothing risky is ever saved: a job that asked the
//! person, clicked a bare point on a picture, or touched Send, Pay, Delete and the like is not kept.
use crate::input;
use crate::state::Shared;
use crate::uia::Node;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::Duration;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Step {
    /// click | type | key | scroll
    pub kind: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub text: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Saved {
    said: String,
    app: String,
    steps: Vec<Step>,
}

/// The job being recorded: the words, the app, the moves, and whether it can still be kept.
struct Rec {
    said: String,
    app: String,
    steps: Vec<Step>,
    broken: bool,
}

static REC: Mutex<Option<Rec>> = Mutex::new(None);

fn file() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("Tandem").join("replays.json"))
}

fn load() -> Vec<Saved> {
    file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(v: &[Saved]) {
    if let Some(p) = file() {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(t) = serde_json::to_string_pretty(v) {
            let _ = std::fs::write(p, t);
        }
    }
}

fn key_of(said: &str) -> String {
    crate::quick::norm(said)
}

/// Starts recording a job (only a job with a single agent is ever kept).
pub fn arm(said: &str, agents: usize) {
    if let Ok(mut g) = REC.lock() {
        *g = (agents == 1).then(|| Rec { said: key_of(said), app: String::new(), steps: Vec::new(), broken: false });
    }
}

/// The window the agent works in.
pub fn app(title: &str) {
    if let Ok(mut g) = REC.lock() {
        if let Some(r) = g.as_mut() {
            if r.app.is_empty() {
                r.app = crate::learn::app_key(title);
            }
        }
    }
}

const RISKY: &[&str] = &["send", "pay", "buy", "delete", "remove", "publish", "post", "submit", "order", "purchase", "checkout", "transfer", "confirm", "sign out", "log out"];

/// One move that worked. `target` is the control it acted on, when it had one.
pub fn step(kind: &str, target: Option<&Node>, text: Option<&str>, keys: Option<&str>, point_only: bool, risky: bool) {
    let Ok(mut g) = REC.lock() else { return };
    let Some(r) = g.as_mut() else { return };
    let name = target.map(|n| n.name.trim().to_string()).unwrap_or_default();
    let low = crate::quick::norm(&name);
    if risky || RISKY.iter().any(|w| format!(" {low} ").contains(&format!(" {w} "))) {
        r.broken = true;
        return;
    }
    let s = match kind {
        "invoke" | "click" | "double_click" if point_only || name.is_empty() => {
            r.broken = true;
            return;
        }
        "invoke" | "click" => Step { kind: "click".into(), role: target.map(|n| n.role.clone()).unwrap_or_default(), name, text: String::new() },
        "type" => Step { kind: "type".into(), role: target.map(|n| n.role.clone()).unwrap_or_default(), name, text: text.unwrap_or_default().to_string() },
        "key" | "press" => Step { kind: "key".into(), role: String::new(), name: String::new(), text: keys.or(text).unwrap_or_default().to_string() },
        "scroll" => Step { kind: "scroll".into(), role: String::new(), name: String::new(), text: text.unwrap_or("down").to_string() },
        "look" | "wait" | "done" => return,
        _ => {
            r.broken = true;
            return;
        }
    };
    if s.text.contains("{{") || r.steps.len() >= 20 {
        r.broken = true;
        return;
    }
    r.steps.push(s);
}

/// The job worked: its moves are kept for next time.
pub fn commit() {
    let Some(r) = REC.lock().ok().and_then(|mut g| g.take()) else { return };
    if r.broken || r.steps.is_empty() || r.app.is_empty() || r.said.is_empty() {
        return;
    }
    let mut v = load();
    v.retain(|s| !(s.said == r.said && s.app == r.app));
    v.push(Saved { said: r.said, app: r.app.clone(), steps: r.steps });
    if v.len() > 200 {
        v.drain(..v.len() - 200);
    }
    save(&v);
    if let Some(s) = v.last() {
        crate::workflows::remember(&s.said, &s.app, &s.steps);
    }
    crate::live::note(&format!("saved the moves of this job in {} to repeat it with no AI next time", r.app));
}

/// The job failed or was stopped: nothing is kept.
pub fn disarm() {
    if let Ok(mut g) = REC.lock() {
        *g = None;
    }
}

fn forget(said: &str, app: &str) {
    let mut v = load();
    v.retain(|s| !(s.said == said && s.app == app));
    save(&v);
}

/// Does a saved job again, for exactly these words, when its app is open. None: nothing saved for
/// them (or the app is not open), so the planner takes it.
pub fn run(shared: &Shared, text: &str) -> Option<Result<String, String>> {
    let said = key_of(text);
    let saved = match load().into_iter().rev().find(|s| s.said == said) {
        Some(s) => s,
        // A workflow saved on any PC (Supabase), named in the request: its moves, with no AI.
        None => {
            let (name, app, steps) = crate::workflows::find(&shared.cfg, text)?;
            crate::live::note(&format!("running the saved workflow \"{name}\" ({} moves)", steps.len()));
            Saved { said: String::new(), app, steps }
        }
    };
    // The app's window: the one in front if it is that app, else any open one.
    let fg = shared.foreground.load(std::sync::atomic::Ordering::SeqCst);
    let fg = if fg != 0 && !input::is_own(fg) { fg } else { input::foreground() };
    let win = input::info(fg)
        .filter(|w| crate::learn::app_key(&w.title) == saved.app)
        .or_else(|| input::windows().into_iter().find(|w| crate::learn::app_key(&w.title) == saved.app))?;
    let uia = crate::uia::Uia::new().ok()?;
    let t0 = std::time::Instant::now();
    let total = saved.steps.len();
    for (k, s) in saved.steps.iter().enumerate() {
        let target: Option<Node> = if s.name.is_empty() {
            None
        } else {
            let snap = uia.snapshot(win.hwnd).ok()?;
            let want = crate::quick::norm(&s.name);
            let found = snap.nodes.into_iter().find(|n| n.w > 2 && n.h > 2 && n.role == s.role && crate::quick::norm(&n.name) == want);
            match found {
                Some(n) => Some(n),
                None => {
                    forget(&saved.said, &saved.app);
                    crate::live::note(&format!("replay of a saved job stopped at move {} of {total}: \"{}\" is not on screen", k + 1, s.name));
                    if k == 0 {
                        return None;
                    }
                    return Some(Err(format!(
                        "I repeated what worked last time, but the screen looked different at move {} (\"{}\" wasn't there), so I stopped. Say it again and I'll work it out fresh.",
                        k + 1,
                        s.name
                    )));
                }
            }
        };
        let r: Result<(), String> = {
            let _g = input::INPUT_LOCK.lock();
            input::bring_to_front(win.hwnd);
            std::thread::sleep(Duration::from_millis(60));
            match s.kind.as_str() {
                "click" => match target.as_ref() {
                    None => Err("no control".to_string()),
                    Some(n) => {
                        let (x, y) = n.center();
                        match input::click_blocked(win.hwnd, x, y) {
                            Some(o) => Err(format!("{o} is in the way")),
                            None => {
                                input::click(x, y, false, false);
                                Ok(())
                            }
                        }
                    }
                },
                "type" => {
                    if let Some(n) = &target {
                        let (x, y) = n.center();
                        input::click(x, y, false, false);
                        std::thread::sleep(Duration::from_millis(80));
                    }
                    if s.text.chars().count() > 12 && input::set_clipboard(&s.text).is_ok() {
                        input::press_keys("ctrl+v")
                    } else {
                        input::type_text(&s.text);
                        Ok(())
                    }
                }
                "key" => s.text.split_whitespace().try_for_each(input::press_keys),
                "scroll" => {
                    let d = if s.text.contains("up") { -5 } else { 5 };
                    input::scroll_at(win.x + win.w / 2, win.y + win.h / 2, d, 0);
                    Ok(())
                }
                _ => Ok(()),
            }
        };
        if let Err(e) = r {
            forget(&saved.said, &saved.app);
            return Some(Err(format!("I was repeating what worked last time, but move {} failed ({e}), so I stopped.", k + 1)));
        }
        crate::screen::wait_change(2000, &|| false);
    }
    crate::metrics::write("fast", serde_json::json!({ "route": "replay", "steps": total, "ms": t0.elapsed().as_millis() as u64 }));
    Some(Ok(format!("Done the same way as last time ({total} moves, no AI).")))
}
