//! Agents that run on a schedule, and "about you": facts the person keeps for every job.
//!
//! Both live in %APPDATA%\Tandem\agents.json, which the Agents window (tray menu > Agents and
//! about you) shows and edits. A scheduled agent is a saved request ("check my inbox for invoices
//! and list them in Notepad") with a schedule; at its time it runs exactly like a typed request,
//! only when nothing else is running, and never more than the daily limit. The facts are sent with
//! every plan and every step, so agents know the person ("I'm in Lagos", "my editor is CapCut").
//! "Remember that ..." adds a fact by voice or typing, "forget that ..." removes one.

use crate::state::Shared;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::AppHandle;

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct Agent {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub name: String,
    /// The request, in the person's words.
    #[serde(default)]
    pub job: String,
    /// manual | every 30 minutes | every 2 hours | daily 09:00 | weekdays 08:30 | monday 10:00
    #[serde(default)]
    pub schedule: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Unix seconds of the last run.
    #[serde(default)]
    pub last_run: u64,
    /// The local minute it last ran at ("2026-12-18 09:00"), so a daily time runs once.
    #[serde(default)]
    pub last_slot: String,
    #[serde(default)]
    pub last_result: String,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct Fact {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub text: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Book {
    #[serde(default)]
    pub agents: Vec<Agent>,
    #[serde(default)]
    pub facts: Vec<Fact>,
    /// The most scheduled runs a day, so a schedule typed wrong can't spend all day calling the AI.
    #[serde(default = "cap")]
    pub daily_limit: u32,
    #[serde(default)]
    pub runs_today: u32,
    #[serde(default)]
    pub today: String,
}

impl Default for Book {
    fn default() -> Self {
        Book { agents: Vec::new(), facts: Vec::new(), daily_limit: cap(), runs_today: 0, today: String::new() }
    }
}

fn yes() -> bool {
    true
}
fn cap() -> u32 {
    30
}

static LOCK: Mutex<()> = Mutex::new(());

fn path() -> Option<std::path::PathBuf> {
    Some(crate::config::path()?.parent()?.join("agents.json"))
}

pub fn load() -> Book {
    path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save(b: &Book) -> Result<(), String> {
    let p = path().ok_or("no settings folder")?;
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let t = serde_json::to_string_pretty(b).map_err(|e| e.to_string())?;
    std::fs::write(p, t).map_err(|e| e.to_string())
}

fn edit<R>(f: impl FnOnce(&mut Book) -> R) -> R {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut b = load();
    let r = f(&mut b);
    let _ = save(&b);
    r
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// The facts as one text for the AI, or None when there are none.
pub fn about_text() -> Option<String> {
    let b = load();
    let lines: Vec<String> = b.facts.iter().map(|f| f.text.trim()).filter(|t| !t.is_empty()).map(|t| format!("- {t}")).collect();
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

/// "Remember that ..." and "forget that ...": answered here, not sent to the agents.
pub fn fact_command(text: &str) -> Option<String> {
    let t = text.trim().trim_end_matches(['.', '!']);
    let lower = t.to_lowercase();
    for p in ["remember that ", "remember: ", "remember "] {
        if lower.starts_with(p) && t.len() > p.len() + 2 {
            let fact = t[p.len()..].trim().to_string();
            edit(|b| {
                let id = b.facts.iter().map(|f| f.id).max().unwrap_or(0) + 1;
                if !b.facts.iter().any(|f| f.text.eq_ignore_ascii_case(&fact)) {
                    b.facts.push(Fact { id, text: fact.clone() });
                }
            });
            crate::live::note(&format!("about you: added \"{fact}\""));
            return Some(format!("Got it, I'll remember that {fact}."));
        }
    }
    for p in ["forget that ", "forget about ", "forget "] {
        if lower.starts_with(p) && t.len() > p.len() + 2 {
            let what = lower[p.len()..].trim().to_string();
            let gone = edit(|b| {
                let before = b.facts.len();
                b.facts.retain(|f| !f.text.to_lowercase().contains(&what));
                before - b.facts.len()
            });
            return Some(if gone > 0 { format!("Done, I forgot {gone} note{} about that.", if gone == 1 { "" } else { "s" }) } else { "I had nothing saved about that.".into() });
        }
    }
    None
}

/// Local date and time as (year, month, day, weekday 0=Sunday, hour, minute).
#[cfg(windows)]
fn local_now() -> (u16, u16, u16, u16, u16, u16) {
    #[repr(C)]
    #[derive(Default)]
    struct SystemTime {
        year: u16,
        month: u16,
        weekday: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        ms: u16,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLocalTime(t: *mut SystemTime);
    }
    let mut st = SystemTime::default();
    unsafe { GetLocalTime(&mut st) };
    (st.year, st.month, st.day, st.weekday, st.hour, st.minute)
}

#[cfg(not(windows))]
fn local_now() -> (u16, u16, u16, u16, u16, u16) {
    let s = now_secs();
    let days = s / 86400;
    (1970, 1, 1, ((days + 4) % 7) as u16, ((s % 86400) / 3600) as u16, ((s % 3600) / 60) as u16)
}

fn parse_hm(s: &str) -> Option<(u16, u16)> {
    let s = s.trim().to_lowercase();
    let (s, pm, am) = (s.trim_end_matches("pm").trim_end_matches("am").trim().to_string(), s.ends_with("pm"), s.ends_with("am"));
    let (h, m) = match s.split_once(':') {
        Some((h, m)) => (h.trim().parse::<u16>().ok()?, m.trim().parse::<u16>().ok()?),
        None => (s.parse::<u16>().ok()?, 0),
    };
    let h = if pm && h < 12 { h + 12 } else if am && h == 12 { 0 } else { h };
    if h < 24 && m < 60 {
        Some((h, m))
    } else {
        None
    }
}

/// Whether an agent is due now. Returns the slot key to store when it runs.
fn due(a: &Agent, now: (u16, u16, u16, u16, u16, u16), secs: u64) -> Option<String> {
    let (y, mo, d, wd, h, mi) = now;
    let slot = format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}");
    let s = a.schedule.trim().to_lowercase();
    let words: Vec<&str> = s.split_whitespace().collect();
    match words.as_slice() {
        ["every", n, unit, ..] => {
            let n: u64 = n.parse().ok()?;
            let mins = if unit.starts_with("hour") || *unit == "h" { n * 60 } else if unit.starts_with("min") || *unit == "m" { n } else { return None };
            let mins = mins.max(5);
            (secs.saturating_sub(a.last_run) >= mins * 60).then_some(slot)
        }
        [day, time] => {
            let (th, tm) = parse_hm(time)?;
            let day_ok = match *day {
                "daily" | "everyday" => true,
                "weekdays" => (1..=5).contains(&wd),
                "weekends" => wd == 0 || wd == 6,
                other => {
                    let names = ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"];
                    names.iter().position(|n| n.starts_with(other.trim_end_matches('s')) && other.len() >= 3).map(|i| i as u16 == wd).unwrap_or(false)
                }
            };
            (day_ok && th == h && tm == mi && a.last_slot != slot).then_some(slot)
        }
        _ => None,
    }
}

/// Starts the scheduler: every 20 seconds it runs agents that are due, one at a time, and only
/// while no other job is running.
pub fn start(app: AppHandle, shared: Arc<Shared>) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(20));
        if shared.busy.load(Ordering::SeqCst) || !crate::hover::ready() {
            continue;
        }
        let now = local_now();
        let secs = now_secs();
        let today = format!("{:04}-{:02}-{:02}", now.0, now.1, now.2);
        let pick = edit(|b| {
            if b.today != today {
                b.today = today.clone();
                b.runs_today = 0;
            }
            if b.runs_today >= b.daily_limit {
                return None;
            }
            let limit = b.daily_limit;
            let i = b.agents.iter().position(|a| a.enabled && !a.job.trim().is_empty() && due(a, now, secs).is_some())?;
            let slot = due(&b.agents[i], now, secs)?;
            b.runs_today += 1;
            let n = b.runs_today;
            let a = &mut b.agents[i];
            a.last_run = secs;
            a.last_slot = slot;
            crate::live::note(&format!("scheduled agent \"{}\" starting ({n} of {limit} today)", a.name));
            Some(a.clone())
        });
        if let Some(a) = pick {
            run_agent(&app, &shared, a);
        }
    });
}

/// Runs one saved agent now and keeps its result. Also used by "Run now" and Telegram.
pub fn run_agent(app: &AppHandle, shared: &Arc<Shared>, a: Agent) -> String {
    let said = crate::flow::job_text_result(app, shared, a.job.clone());
    let result = if said.trim().is_empty() { "finished".to_string() } else { said };
    let id = a.id;
    let r2 = result.clone();
    edit(move |b| {
        if let Some(x) = b.agents.iter_mut().find(|x| x.id == id) {
            x.last_result = r2.chars().take(400).collect();
            if x.last_run == 0 {
                x.last_run = now_secs();
            }
        }
    });
    crate::live::note(&format!("agent \"{}\": {}", a.name, crate::tools::short(&result, 200)));
    crate::telegram::notify(&format!("{}: {}", a.name, result));
    result
}

/// What the Agents window shows.
pub fn snapshot() -> Value {
    serde_json::to_value(load()).unwrap_or(Value::Null)
}

/// Saves what the Agents window sends back: agents, facts and the daily limit, checked.
pub fn save_from_window(v: Value) -> Result<(), String> {
    let incoming: Book = serde_json::from_value(v).map_err(|e| format!("couldn't read that: {e}"))?;
    edit(|b| {
        let mut next_id = b.agents.iter().map(|a| a.id).chain(incoming.agents.iter().map(|a| a.id)).max().unwrap_or(0) + 1;
        let mut agents = Vec::new();
        for mut a in incoming.agents.into_iter().take(50) {
            a.name = a.name.trim().chars().take(60).collect();
            a.job = a.job.trim().chars().take(2000).collect();
            a.schedule = a.schedule.trim().chars().take(60).collect();
            if a.job.is_empty() {
                continue;
            }
            if a.id == 0 {
                a.id = next_id;
                next_id += 1;
            }
            // Keep what the window can't change.
            if let Some(old) = b.agents.iter().find(|x| x.id == a.id) {
                a.last_run = old.last_run;
                a.last_slot = old.last_slot.clone();
                a.last_result = old.last_result.clone();
            }
            agents.push(a);
        }
        b.agents = agents;
        let mut fid = 1;
        b.facts = incoming
            .facts
            .into_iter()
            .map(|f| f.text.trim().chars().take(300).collect::<String>())
            .filter(|t| !t.is_empty())
            .take(100)
            .map(|text| {
                let f = Fact { id: fid, text };
                fid += 1;
                f
            })
            .collect();
        b.daily_limit = incoming.daily_limit.clamp(1, 500);
    });
    Ok(())
}

pub fn agent_by_id(id: u64) -> Option<Agent> {
    load().agents.into_iter().find(|a| a.id == id)
}

/// A short list for Telegram's /agents.
pub fn list_text() -> String {
    let b = load();
    if b.agents.is_empty() {
        return "No saved agents yet. Add them from the tray menu: Agents and about you.".into();
    }
    b.agents
        .iter()
        .map(|a| format!("{} {} ({}){}", if a.enabled { "on" } else { "off" }, a.name, if a.schedule.is_empty() { "manual" } else { &a.schedule }, if a.last_result.is_empty() { String::new() } else { format!(": {}", crate::tools::short(&a.last_result, 80)) }))
        .collect::<Vec<_>>()
        .join("\n")
}
