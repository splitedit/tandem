//! Browser driver: works a web page in the person's own Chrome through agent-browser (Vercel
//! Labs, Apache-2.0), which reads the page's accessibility tree over the Chrome DevTools Protocol
//! and acts on elements by reference (@e3) instead of by pixel.
//!
//! It attaches to Tandem's debugging Chrome (--cdp, see chrome_debug.rs), or with chrome_debug off to
//! the Chrome the person already uses (--auto-connect), so their sign-ins work, and
//! pins its own tab (--pin-tab) so it never takes over the tab they are reading. That needs remote
//! debugging switched on once in Chrome (chrome://inspect/#remote-debugging, Chrome 144 or newer)
//! and the person's OK on Chrome's first prompt. Without it, or when anything here can't cope, the
//! error starts with desk::FALLBACK and the older screenshot loop takes over, history kept.
//!
//! Tandem enforces two lists itself, on every move: the sites the person allows (allowed_sites in
//! config.json; empty means any site) and the buttons that always need their OK (Buy, Pay, Send,
//! Delete, Publish and the like, plus confirm_words in config.json).

use crate::agents::AgentOut;
use crate::brain::{self, AgentSpec};
use crate::desk::FALLBACK;
use crate::input;
use crate::state::Shared;
use crate::tools;
use crate::ui::{self, AgentCursor, AgentWindow};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tauri::AppHandle;

/// Whether this agent should be driven through agent-browser.
pub fn wants(spec: &AgentSpec) -> bool {
    if !tools::browser_ready() {
        return false;
    }
    let goal = spec.goal.trim_start().to_uppercase();
    if goal.starts_with("RESEARCH:") || goal.contains("SHOW ONLY") {
        return false;
    }
    start_url(spec).is_some() || in_open_chrome(spec)
}

/// A job in a Chrome window that is already open ("click on the search bar", "pick the sixth
/// option"): worked in the tab you are on, through Chrome itself, instead of by screenshots.
fn in_open_chrome(spec: &AgentSpec) -> bool {
    let named = |s: &str| s.to_lowercase().contains("chrome");
    let chrome = named(&spec.window) || named(&spec.name) || spec.launch.as_deref().is_some_and(named);
    chrome && input::find_window("Chrome").is_some()
}

/// The web address the agent starts on: its launch address when it has one.
fn start_url(spec: &AgentSpec) -> Option<String> {
    let l = spec.launch.clone().unwrap_or_default();
    let l = l.trim();
    if l.starts_with("http://") || l.starts_with("https://") {
        Some(l.to_string())
    } else if l.to_lowercase().starts_with("www.") {
        Some(format!("https://{l}"))
    } else {
        None
    }
}

/// The host of a web address, lower case, without "www.".
pub fn host(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let h = rest.split(['/', '?', '#']).next().unwrap_or("");
    let h = h.rsplit('@').next().unwrap_or(h);
    let h = h.split(':').next().unwrap_or(h).to_lowercase();
    h.trim_start_matches("www.").to_string()
}

/// Whether the person allows agents on this site. An empty list allows every site.
pub fn site_allowed(cfg: &crate::config::Config, url: &str) -> bool {
    if cfg.allowed_sites.is_empty() {
        return true;
    }
    let lower = url.to_lowercase();
    if lower.starts_with("about:") || lower.starts_with("chrome:") || lower.starts_with("data:") {
        return true;
    }
    let h = host(url);
    cfg.allowed_sites.iter().any(|a| {
        let a = a.trim().to_lowercase();
        let a = a.trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("*.").trim_start_matches("www.").trim_end_matches('/');
        !a.is_empty() && (h == a || h.ends_with(&format!(".{a}")))
    })
}

fn snap_text(data: &Value) -> (String, String) {
    let tree = data.get("snapshot").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let origin = data.get("origin").and_then(|x| x.as_str()).unwrap_or("").to_string();
    (tree, origin)
}

/// The accessible name of an element reference in the last snapshot.
fn ref_name(data: &Value, r: &str) -> String {
    let key = r.trim_start_matches('@');
    data.get("refs")
        .and_then(|m| m.get(key))
        .and_then(|e| e.get("name"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

/// How far agent-browser says a scroll moved the page: it answers like {"scrolled": true, "x": 0, "y": 120}.
/// Some(0) when it says nothing moved, None when the answer says neither (an older agent-browser).
fn scroll_moved(v: &Value) -> Option<i64> {
    let v = v.get("result").filter(|r| r.is_object()).unwrap_or(v);
    let num = |k: &str| v.get(k).and_then(Value::as_f64);
    let size = || (num("x").unwrap_or(0.0).abs() + num("y").unwrap_or(0.0).abs()).round() as i64;
    match v.get("scrolled").and_then(Value::as_bool) {
        Some(false) => Some(0),
        Some(true) => Some(size().max(1)),
        None if num("x").is_some() || num("y").is_some() => Some(size()),
        None => None,
    }
}

fn diff(before: &str, after: &str) -> String {
    // References are renumbered on each snapshot, so compare lines without them.
    let clean = |s: &str| -> Vec<String> {
        s.lines()
            .map(|l| {
                let mut t = l.trim().to_string();
                while let Some(i) = t.find("[ref=") {
                    match t[i..].find(']') {
                        Some(j) => t.replace_range(i..i + j + 1, ""),
                        None => break,
                    }
                }
                t.trim().to_string()
            })
            .filter(|l| !l.is_empty())
            .collect()
    };
    let b = clean(before);
    let a = clean(after);
    let added: Vec<&String> = a.iter().filter(|l| !b.contains(l)).collect();
    let gone: Vec<&String> = b.iter().filter(|l| !a.contains(l)).collect();
    if added.is_empty() && gone.is_empty() {
        return "NOTHING CHANGED".into();
    }
    let mut parts: Vec<String> = added.iter().take(5).map(|l| format!("+ {}", tools::short(l, 110))).collect();
    parts.extend(gone.iter().take(3).map(|l| format!("- {}", tools::short(l, 110))));
    let more = added.len().saturating_sub(5) + gone.len().saturating_sub(3);
    if more > 0 {
        parts.push(format!("({more} more changes)"));
    }
    format!("changed: {}", parts.join(" | "))
}

struct Sess {
    name: String,
    recording: bool,
}

impl Sess {
    fn cmd(&self, parts: &[String], timeout: u64) -> Result<Value, String> {
        let run = || {
            let mut a = vec!["--session".to_string(), self.name.clone()];
            a.extend(crate::chrome_debug::target_args());
            a.push("--pin-tab".into());
            a.extend_from_slice(parts);
            tools::browser(&a, None, Duration::from_secs(timeout))
        };
        match run() {
            // The tab it was working in was closed (by you, or by a page): it carries on in the tab
            // you are looking at now instead of failing.
            Err(e) if e.contains("tab_gone") && crate::chrome_debug::on() => match crate::chrome_debug::front_tab() {
                Some(t) => {
                    crate::live::note(&format!("{}: its tab was closed, going on in the tab in front ({})", self.name, tools::short(&t.title, 60)));
                    self.bind(&t)?;
                    run()
                }
                None => Err(e),
            },
            r => r,
        }
    }

    /// Makes the session work in tab `t` (the next pinned command binds to it).
    fn bind(&self, t: &crate::chrome_debug::Tab) -> Result<Value, String> {
        self.cmd_unpinned(&tools::args(&["tab", &t.id]), 20)
    }

    /// Like `cmd`, but without pinning the session to a tab yet. Used to make the agent's own tab, so
    /// the pin that follows lands on that tab and never on the one the person is reading.
    fn cmd_unpinned(&self, parts: &[String], timeout: u64) -> Result<Value, String> {
        let mut a = vec!["--session".to_string(), self.name.clone()];
        a.extend(crate::chrome_debug::target_args());
        a.extend_from_slice(parts);
        tools::browser(&a, None, Duration::from_secs(timeout))
    }
}

/// Opens the agent's page in a tab of its own, so several browser agents (and the person) never
/// share or navigate each other's tab. If that can't be done it falls back to the old way: `open` in
/// the current tab. Set TANDEM_SHARED_TAB=1 to always use the old way.
fn open_own_tab(sess: &Sess, name: &str, run_id: u64, id: usize, url: &str) -> Result<Value, String> {
    if std::env::var_os("TANDEM_SHARED_TAB").is_some() {
        return sess.cmd(&tools::args(&["open", url]), 60);
    }
    let label = format!("tandem{run_id}x{id}");
    match sess.cmd_unpinned(&tools::args(&["tab", "new", "--label", &label, url]), 60) {
        Ok(_) => {
            // Make its own tab the active one; the first pinned command then binds to it.
            let _ = sess.cmd_unpinned(&tools::args(&["tab", &label]), 30);
            crate::live::note(&format!("{name}: working in a tab of its own"));
            Ok(Value::Null)
        }
        Err(e) => {
            crate::live::note(&format!(
                "{name}: could not open a tab of its own ({}), using the current tab",
                tools::short(&e, 120)
            ));
            sess.cmd(&tools::args(&["open", url]), 60)
        }
    }
}

impl Drop for Sess {
    fn drop(&mut self) {
        if self.recording {
            let _ = self.cmd(&tools::args(&["record", "stop"]), 30);
        }
    }
}

fn recording_path(name: &str) -> Option<String> {
    let dir = crate::config::path()?.parent()?.join("recordings");
    std::fs::create_dir_all(&dir).ok()?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    Some(dir.join(format!("{stamp}-{safe}.webm")).to_string_lossy().to_string())
}

fn norm_ref(r: &str) -> String {
    let t = r.trim().trim_start_matches('[').trim_end_matches(']').trim_start_matches("ref=");
    if t.starts_with('@') { t.to_string() } else { format!("@{t}") }
}

#[allow(clippy::too_many_arguments)]
pub fn run(
    app: &AppHandle,
    shared: &Arc<Shared>,
    run_id: u64,
    id: usize,
    name: &str,
    color: &str,
    spec: &AgentSpec,
    history: &mut Vec<String>,
    at_step: &mut usize,
) -> Result<AgentOut, String> {
    let cfg = &shared.cfg;
    let start = start_url(spec);
    if start.is_none() && !in_open_chrome(spec) {
        return Err(format!("{FALLBACK} no web address to start on"));
    }
    if let Some(url) = &start {
        if !site_allowed(cfg, url) {
            return Err(format!("{} is not on your allowed sites list (allowed_sites in config.json), so {name} did not open it", host(url)));
        }
    }
    let sess = Sess { name: format!("tandem_{run_id}_{id}"), recording: false };
    // The tab you are looking at in the debugging Chrome (the window you were in when you spoke).
    let here = if crate::chrome_debug::on() {
        crate::chrome_debug::tab_in(shared.foreground.load(std::sync::atomic::Ordering::SeqCst)).or_else(crate::chrome_debug::front_tab)
    } else {
        None
    };
    // No address: the job is in the tab you have open, never a blank one in the background.
    // With an address: a blank tab in front, or one already on that site, is used for it, so a
    // follow-up ("now search burna boy") stays in the same tab instead of opening another.
    let opened = match &start {
        Some(url) => match here.as_ref().filter(|t| t.blank() || t.host() == host(url)) {
            Some(t) => sess.bind(t).and_then(|_| {
                let home_only = {
                    let rest = url.split_once("://").map(|x| x.1).unwrap_or(url);
                    rest.split_once('/').map(|x| x.1.trim_matches('/').is_empty()).unwrap_or(true)
                };
                if !t.blank() && home_only {
                    crate::live::note(&format!("{name}: working in the {} tab you already have open", host(url)));
                    Ok(Value::Null)
                } else {
                    sess.cmd(&tools::args(&["open", url]), 60)
                }
            }),
            None => open_own_tab(&sess, name, run_id, id, url),
        },
        None => {
            if let Some(t) = &here {
                let _ = sess.bind(t);
                crate::live::note(&format!("{name}: working in the tab you have open ({})", tools::short(&t.title, 60)));
            }
            sess.cmd(&tools::args(&["snapshot", "-i"]), 20).map(|_| Value::Null)
        }
    };
    // The tab it picked went away in the moment between choosing and using it (closed, or swapped
    // by Chrome during a page change): one more go in the tab in front now.
    let opened = match opened {
        Err(e) if e.contains("tab_gone") && crate::chrome_debug::on() => {
            std::thread::sleep(Duration::from_millis(300));
            match crate::chrome_debug::front_tab() {
                Some(t) => {
                    crate::live::note(&format!("{name}: that tab was gone, going on in the tab in front ({})", tools::short(&t.title, 60)));
                    sess.bind(&t).and_then(|_| match &start {
                        Some(u) if !(t.host() == host(u)) => sess.cmd(&tools::args(&["open", u]), 60),
                        _ => sess.cmd(&tools::args(&["snapshot", "-i"]), 20).map(|_| Value::Null),
                    })
                }
                None => open_own_tab(&sess, name, run_id, id, start.as_deref().unwrap_or("about:blank")),
            }
        }
        r => r,
    };
    let url = start.clone().unwrap_or_default();
    if let Err(e) = opened {
        let how = if crate::chrome_debug::on() && e.contains("tab_gone") {
            "The Chrome tab it was given had closed"
        } else if crate::chrome_debug::on() {
            "The debugging Chrome did not answer on its port; check chrome_debug_dir in config.json"
        } else {
            "To let Tandem work inside your own Chrome, open chrome://inspect/#remote-debugging in Chrome, turn remote debugging on, and allow Chrome's prompt the first time"
        };
        crate::live::note(&format!(
            "{name}: could not drive Chrome directly ({}). {how}. Using the screenshot method for now.",
            tools::short(&e, 160)
        ));
        crate::chrome_setup::nudge(app);
        return Err(format!("{FALLBACK} Chrome is not open for direct control: {}", tools::short(&e, 160)));
    }
    let mut sess = sess;
    if cfg.record_browser {
        if let Some(path) = recording_path(name) {
            match sess.cmd(&["record".into(), "start".into(), path.clone()], 30) {
                Ok(_) => {
                    sess.recording = true;
                    crate::live::note(&format!("{name}: recording this Chrome job to {path}"));
                }
                Err(e) => crate::live::note(&format!("{name}: recording did not start: {}", tools::short(&e, 120))),
            }
        }
    }
    if start.is_some() {
        crate::live::note(&format!("{name}: browser driver in your Chrome on {}", host(&url)));
    } else {
        crate::live::note(&format!("{name}: browser driver in the Chrome tab you have open"));
    }

    let show = |title: &str, status: &str, cur: Option<(&str,)>| {
        if let Some(w) = input::find_window(title).or_else(|| input::find_window("Chrome")) {
            let (x, y) = ui::to_overlay(app, w.x, w.y);
            let (x2, y2) = ui::to_overlay(app, w.x + w.w, w.y + w.h);
            ui::agent_window(
                app,
                AgentWindow { id, name: name.to_string(), color: color.to_string(), app: w.title.chars().take(40).collect(), x, y, w: x2 - x, h: y2 - y, status: status.to_string() },
            );
            if let Some((label,)) = cur {
                let (cx, cy) = ui::to_overlay(app, w.x + w.w / 2, w.y + w.h / 3);
                ui::agent_cursor(app, AgentCursor { id, name: name.to_string(), color: color.to_string(), x: cx, y: cy, label: label.to_string() });
            }
        }
    };

    let secrets = crate::vault::list();
    let secrets_line = if secrets.is_empty() { None } else { Some(secrets.join(", ")) };
    let attached_preview: Option<String> = spec.attached.as_ref().map(|t| t.chars().take(600).collect());
    let cap: usize = if cfg.unlimited { 300 } else { crate::agents::MAX_STEPS };
    let mut prev = String::new();
    let mut errs = 0usize;
    let mut stuck_key = String::new();
    let mut stuck_n = 0usize;
    let mut cycle = tools::Cycle::default();
    let mut asks_in_row = 0usize;
    // The box the agent last typed into or clicked, so Enter there can be checked like a Send button.
    let mut last_box = String::new();
    let mut lookups = 0usize;
    // Pixels the page moved on the last scroll (agent-browser measures it).
    let mut scrolled_by: i64 = 0;
    // Set when the last move was meant to finish the job: checked against the next look.
    let mut finish_after: Option<String> = None;

    for step_no in 0..cap {
        if shared.cancelled(run_id) {
            return Err("stopped".into());
        }
        *at_step = step_no + 1;
        let t_step = std::time::Instant::now();
        let data = match sess.cmd(&tools::args(&["snapshot", "-i"]), 30) {
            Ok(d) => d,
            Err(e) => {
                errs += 1;
                if errs >= 3 {
                    return Err(format!("{FALLBACK} reading the page kept failing: {}", tools::short(&e, 160)));
                }
                std::thread::sleep(Duration::from_millis(800));
                continue;
            }
        };
        let (tree, origin) = snap_text(&data);
        // Off the allowed sites (a redirect, a link): go back before anything else happens there.
        if !origin.is_empty() && !site_allowed(cfg, &origin) {
            let _ = sess.cmd(&tools::args(&["back"]), 30);
            history.push(format!("{}. REFUSED: {} is not on the person's allowed sites, so the page was sent back. Stay on allowed sites.", step_no + 1, host(&origin)));
            crate::live::note(&format!("{name}: left {} (not on your allowed sites)", host(&origin)));
            continue;
        }
        let mut changed = if prev.is_empty() { String::new() } else { diff(&prev, &tree) };
        // The last move scrolled the page: that is a change, even though the controls are the same.
        if scrolled_by > 0 && changed == "NOTHING CHANGED" {
            changed = String::new();
        }
        scrolled_by = 0;
        if !changed.is_empty() {
            if let Some(last) = history.last_mut() {
                last.push_str(&format!(" -> {changed}"));
            }
        }
        let nothing = changed == "NOTHING CHANGED";
        prev = tree.clone();
        let title = data.get("title").and_then(|x| x.as_str()).unwrap_or("").to_string();
        // The last move was meant to finish the job: if the page changed, it is done, with no
        // extra call to the AI.
        if let Some(fin) = finish_after.take() {
            if !nothing {
                show(&title, "done", None);
                crate::live::note(&format!("{name}: finished with its last move: {}", tools::short(&fin, 120)));
                crate::metrics::write("step", serde_json::json!({ "agent": name, "driver": "browser", "action": "finish_local", "snap_ms": crate::metrics::ms(t_step) }));
                return Ok(AgentOut { said: fin, doc: None });
            }
            history.push(format!("{}. the last move was meant to finish the job, but nothing changed: check and carry on", step_no + 1));
        }
        show(&title, "working", None);

        let ui_tree = format!("PAGE {origin}\nCONTROLS NOW:\n{tree}");
        let snap_ms = crate::metrics::ms(t_step);
        let t_ask = std::time::Instant::now();
        let action = brain::step(
            cfg,
            &brain::StepRequest {
                agent: name,
                goal: &spec.goal,
                window_title: if title.is_empty() { &origin } else { &title },
                ui_tree: &ui_tree,
                history: &history[..],
                screenshot_jpeg_b64: None,
                steps_left: if cfg.unlimited { 99 } else { cap.saturating_sub(step_no) },
                mode: None,
                research: None,
                guide: spec.guide.as_deref(),
                checklist: None,
                attached: attached_preview.as_deref(),
                driver: Some("browser"),
                secrets: secrets_line.clone(),
            },
        )
        .map_err(|e| {
            // An AI that keeps answering in words on this path gets one more go the old way
            // (screen and controls list) instead of ending the agent.
            if e.to_lowercase().contains("did not answer in json") {
                format!("{} the AI answered in words instead of a step", crate::desk::FALLBACK)
            } else {
                e
            }
        })?;
        if shared.cancelled(run_id) {
            return Err("stopped".into());
        }
        let kind = action.kind.as_str();
        let mut rec = crate::metrics::StepRec::new(name, "browser", step_no + 1, kind, snap_ms, crate::metrics::ms(t_ask), action.model_ms);
        let r = action.ref_id.as_deref().map(norm_ref).unwrap_or_default();
        let el = if r.is_empty() { String::new() } else { ref_name(&data, &r) };
        let label = Some(action.label.clone()).filter(|l| !l.trim().is_empty()).unwrap_or_else(|| format!("{kind} {}", tools::short(&el, 30)));
        show(&title, "working", Some((label.as_str(),)));
        if kind != "ask" {
            asks_in_row = 0;
        }
        let key = format!("{kind}|{el}|{}|{}|{}", action.text.clone().unwrap_or_default(), action.keys.clone().unwrap_or_default(), action.url.clone().unwrap_or_default());
        if key == stuck_key && nothing {
            stuck_n += 1;
        } else if key != stuck_key {
            stuck_key = key;
            stuck_n = 1;
        }
        if stuck_n >= 6 {
            return Err(format!("{name} kept doing \"{label}\" and nothing changed, so it stopped"));
        }
        if stuck_n >= 3 && !matches!(kind, "done" | "fail" | "ask" | "wait") {
            history.push(format!("{}. REFUSED: \"{label}\" again would change nothing (tried {stuck_n} times). Do something else.", step_no + 1));
            continue;
        }
        // The same move made again and again from the same page (it opens, then closes, the same thing).
        if matches!(kind, "click" | "toggle" | "press") && cycle.repeat(tools::screen_key(&tree), &stuck_key) {
            crate::live::note(&format!("{name}: refused a flip-flop move: {label}"));
            history.push(tools::cycle_note(step_no + 1, &label));
            continue;
        }
        // Buy, Pay, Send, Delete and the like always wait for the person's OK, whatever the AI said.
        if matches!(kind, "click" | "type" | "set" | "focus") && !el.is_empty() {
            last_box = el.clone();
        }
        let guarded = matches!(kind, "click" | "press")
            && (tools::needs_ok(&el, &cfg.confirm_words)
                || (kind == "press" && tools::needs_ok(&action.keys.clone().unwrap_or_default(), &cfg.confirm_words))
                || (kind == "press" && tools::enter_sends(&action.keys.clone().unwrap_or_default(), &last_box)));
        if (action.risky || guarded) && !matches!(kind, "done" | "fail" | "ask") {
            let q = action.question.clone().unwrap_or_else(|| format!("{name} wants to press \"{}\" on {}. OK?", if el.is_empty() { label.clone() } else { el.clone() }, host(&origin)));
            show(&title, "waiting", None);
            let yes = crate::hover::approve(app, shared, run_id, format!("{name}: {q}"));
            ui::pill(app, "agents", "", 0);
            crate::live::note(&format!("{name}: asked before \"{label}\": {}", if yes { "yes" } else { "no" }));
            if !yes {
                history.push(format!("{}. person said NO to: {label}. Do not do it; finish without it.", step_no + 1));
                continue;
            }
        }
        let needs_ref = matches!(kind, "click" | "type" | "set" | "select" | "toggle" | "focus");
        if needs_ref && (r.is_empty() || (el.is_empty() && data.get("refs").and_then(|m| m.get(r.trim_start_matches('@'))).is_none())) {
            history.push(format!("{}. {kind} {r}: no such element in CONTROLS NOW. Copy a reference exactly.", step_no + 1));
            continue;
        }
        // Gmail: clicking the compose window's title bar hides or shows it, and Compose opens yet
        // another one. Both sent agents round in circles, so they are turned into a pointer to the
        // compose window's own boxes.
        if kind == "click" && title.contains("Gmail") {
            let e = el.trim().to_lowercase();
            let compose_open = ui_tree.contains("Message Body") || ui_tree.contains("To recipients");
            if e.starts_with("compose:") || e == "new message" || e.starts_with("minimi") || (e == "compose" && compose_open) {
                history.push(format!(
                    "{}. REFUSED: \"{el}\" {}. Use the compose window's own boxes instead: \"To recipients\", \"Subject\" and \"Message Body\" (click one, then type).",
                    step_no + 1,
                    if e == "compose" { "would open a second compose window: one is already open" } else { "is the compose window's title bar: clicking it hides or shows the window" }
                ));
                continue;
            }
        }
        let mut logged = label.clone();
        rec.act_start = Some(std::time::Instant::now());
        let res: Result<String, String> = match kind {
            "done" => {
                show(&title, "done", None);
                crate::live::note(&format!("{name}: finished (done): {}", tools::short(&action.text.clone().unwrap_or_default(), 120)));
                return Ok(AgentOut { said: action.text.clone().unwrap_or_default(), doc: None });
            }
            "fail" => {
                show(&title, "failed", None);
                return Err(action.text.clone().unwrap_or_else(|| "the agent gave up".into()));
            }
            "ask" => {
                asks_in_row += 1;
                if asks_in_row >= 6 {
                    return Err(format!("{name} kept asking and could not go on"));
                }
                let q = action.question.clone().unwrap_or_else(|| "Can you help?".into());
                show(&title, "waiting", None);
                ui::pill(app, "ask", format!("{name}: {q}"), 0);
                let ans = shared.wait_answer(run_id, Duration::from_secs(180));
                ui::pill(app, "agents", "", 0);
                let q = tools::short(&q, 160);
                Ok(match ans {
                    Some(true) => format!("asked the person \"{q}\", they said YES: do it now and do not ask this again"),
                    Some(false) => format!("asked the person \"{q}\", they said NO: do not do it, finish without it and do not ask again"),
                    None => format!("asked the person \"{q}\", no answer: carry on without asking again, and if it can't be done safely, finish with fail"),
                })
            }
            "wait" => sess.cmd(&tools::args(&["wait", "1200"]), 20).map(|_| "waited".into()),
            "lookup" => {
                lookups += 1;
                if lookups > 3 {
                    Ok("lookup refused: already looked up 3 times".into())
                } else {
                    let q = action.text.clone().or(action.question.clone()).unwrap_or_default();
                    brain::lookup(cfg, &host(&origin), &title, &q, &spec.goal).map(|h| crate::agents::howto_line(&h)).or_else(|e| Ok(format!("lookup failed: {e}")))
                }
            }
            "open" => {
                let u = action.url.clone().or(action.text.clone()).unwrap_or_default();
                if !site_allowed(cfg, &u) {
                    Ok(format!("REFUSED: {} is not on the person's allowed sites", host(&u)))
                } else {
                    sess.cmd(&tools::args(&["open", &u]), 60).map(|_| format!("opened {}", host(&u)))
                }
            }
            "back" => sess.cmd(&tools::args(&["back"]), 30).map(|_| "went back".into()),
            "click" | "toggle" | "focus" => {
                let cmd = match kind { "toggle" => "check", "focus" => "focus", _ => "click" };
                match sess.cmd(&tools::args(&[cmd, &r]), 30) {
                    Ok(_) => Ok(label.clone()),
                    // YouTube and many sites lay a see-through ripple or overlay over their links, and
                    // the element click refuses to go through it. A real mouse press at the element's
                    // middle reaches the link the way your own click does.
                    Err(e) if kind == "click" && covered(&e) => click_at_box(&sess, &r).map(|_| format!("{label} (clicked through an overlay)")).map_err(|e2| format!("{e} | then a mouse click there failed too: {e2}")),
                    Err(e) => Err(e),
                }
            }
            "type" | "set" => {
                let raw = action.text.clone().or(action.value.clone()).unwrap_or_default();
                match fill_text(&raw, spec) {
                    Err(e) => Err(e),
                    Ok((text, secret)) => {
                        logged = if secret { format!("{kind} a saved secret into {}", tools::short(&el, 30)) } else { format!("{kind} {} characters into {}", text.chars().count(), tools::short(&el, 30)) };
                        let cmd = if kind == "set" { "fill" } else { "type" };
                        sess.cmd(&[cmd.to_string(), r.clone(), "--".into(), text], 60).map(|_| logged.clone())
                    }
                }
            }
            "press" => {
                let keys = action.keys.clone().or(action.text.clone()).unwrap_or_default();
                let mut out = Ok(format!("pressed {keys}"));
                for k in keys.split_whitespace() {
                    // Keys for Chrome itself (address bar, tabs, back, closing) never reach Chrome on
                    // this path: they go to the page. The YouTube job pressed ctrl+l ten times.
                    match chrome_key(k) {
                        ChromeKey::Page => {}
                        ChromeKey::Back => {
                            out = sess.cmd(&tools::args(&["back"]), 30).map(|_| "went back".into());
                            continue;
                        }
                        ChromeKey::Forward => {
                            out = sess.cmd(&tools::args(&["forward"]), 30).map(|_| "went forward".into());
                            continue;
                        }
                        ChromeKey::Reload => {
                            out = sess.cmd(&tools::args(&["reload"]), 30).map(|_| "reloaded the page".into());
                            continue;
                        }
                        ChromeKey::Window => {
                            // New tab, close tab or window, switch tabs: pressed on the Chrome
                            // window itself, the way a person would, instead of giving up.
                            out = chrome_window_key(k).map_err(|e| format!("{FALLBACK} {k}: {e}"));
                            if out.is_err() {
                                break;
                            }
                            continue;
                        }
                        ChromeKey::Address => {
                            out = Ok(format!("REFUSED {k}: the address bar can't be reached here. Use open with the web address or search words instead"));
                            break;
                        }
                    }
                    let k = browser_key(k);
                    if let Err(e) = sess.cmd(&["press".to_string(), k], 30) {
                        out = Err(e);
                        break;
                    }
                }
                out
            }
            "select" => {
                let v = action.value.clone().or(action.text.clone()).unwrap_or_default();
                sess.cmd(&["select".to_string(), r.clone(), v.clone(), "--by".into(), "label".into()], 30).map(|_| format!("selected {v}"))
            }
            "scroll" => {
                let d = action.direction.clone().unwrap_or_else(|| "down".into());
                let px = (action.amount.unwrap_or(3).clamp(1, 20) * 200).to_string();
                sess.cmd(&["scroll".to_string(), d.clone(), px], 30).map(|v| match scroll_moved(&v) {
                    Some(n) if n > 0 => {
                        // The controls list hardly changes when a page scrolls, so the next comparison
                        // would wrongly say nothing happened and the AI would try keys instead.
                        scrolled_by = n;
                        format!("scrolled {d}: the page moved {n} pixels. The list of controls barely changes when a page scrolls, so that is not a failure. Do not scroll again or press keys to scroll unless what you need is still not in the controls")
                    }
                    Some(_) => format!(
                        "scrolled {d}, but the page did not move: it is already at the {} in that direction, or this part does not scroll. Do not try again with keys (pagedown, space, arrows): use what is in the controls, or scroll a specific list by its ref",
                        if d == "up" { "top" } else { "end" }
                    ),
                    None => format!("scrolled {d}"),
                })
            }
            other => Err(format!("{other} is not a move the browser driver knows")),
        };
        rec.finish(res.as_ref().err().cloned());
        // Follow-up moves the AI was sure of run straight away with no new look: type into the same
        // box, press keys on the page (click the search box, type, press enter: one AI call, not three).
        // A key that could send waits for its own move.
        let mut res = res;
        let mut then_failed = false;
        if res.is_ok() && !action.risky && !action.then.is_empty() && matches!(kind, "click" | "focus" | "type" | "set") && !r.is_empty() {
            for t in action.then.iter().take(3) {
                if shared.cancelled(run_id) {
                    return Err("stopped".into());
                }
                let step: Result<String, String> = match t.kind.as_str() {
                    "type" => {
                        let raw = t.text.clone().or(t.value.clone()).unwrap_or_default();
                        match fill_text(&raw, spec) {
                            Err(e) => Err(e),
                            Ok((text, secret)) => {
                                let n = text.chars().count();
                                sess.cmd(&["type".to_string(), r.clone(), "--".into(), text], 60)
                                    .map(|_| if secret { "typed a saved secret".to_string() } else { format!("typed {n} characters") })
                            }
                        }
                    }
                    "press" | "key" => {
                        let keys = t.keys.clone().or(t.text.clone()).unwrap_or_default();
                        if keys.trim().is_empty() {
                            continue;
                        }
                        if tools::enter_sends(&keys, &el) {
                            history.push(format!("{}. a follow-up {keys} was held back: it may send. Do it as its own move, risky with a question", step_no + 1));
                            then_failed = true;
                            break;
                        }
                        let mut out = Ok(format!("pressed {keys}"));
                        for k in keys.split_whitespace() {
                            if chrome_key(k) != ChromeKey::Page {
                                out = Err(format!("{k} is not a key for the page"));
                                break;
                            }
                            if let Err(e) = sess.cmd(&["press".to_string(), browser_key(k)], 30) {
                                out = Err(e);
                                break;
                            }
                        }
                        out
                    }
                    _ => continue,
                };
                match step {
                    Ok(said) => {
                        if let Ok(m) = res.as_mut() {
                            m.push_str(&format!(", then {said}"));
                        }
                    }
                    Err(e) => {
                        then_failed = true;
                        history.push(format!("{}. a follow-up move failed: {}", step_no + 1, tools::short(&e, 160)));
                        break;
                    }
                }
            }
        }
        if res.is_ok() && !action.risky && !then_failed && !matches!(kind, "ask" | "lookup" | "wait" | "back") {
            finish_after = action.finish.clone().filter(|f| !f.trim().is_empty());
        }
        match res {
            Ok(said) => {
                errs = 0;
                crate::live::note(&format!("{name}: {said}"));
                history.push(format!("{}. {said}", step_no + 1));
            }
            Err(e) => {
                if e == "stopped" {
                    return Err(e);
                }
                errs += 1;
                crate::live::note(&format!("{name}: {logged} failed: {}", tools::short(&e, 200)));
                history.push(format!("{}. FAILED {logged}: {}", step_no + 1, tools::short(&e, 240)));
                if errs >= 3 {
                    return Err(format!("{FALLBACK} three browser actions in a row failed: {}", tools::short(&e, 160)));
                }
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err(format!("{name} ran out of steps"))
}

/// What a key the AI pressed means for Chrome itself.
#[derive(Debug, PartialEq)]
enum ChromeKey {
    /// A key for the page (enter, escape, ctrl+a, pagedown...).
    Page,
    Back,
    Forward,
    Reload,
    /// Close the tab or window, or a new tab or window: done in the Chrome window itself.
    Window,
    /// The address bar.
    Address,
}


/// Presses a key meant for Chrome itself (ctrl+t, ctrl+w, alt+f4...) on the Chrome window: the one
/// in front if it is Chrome, otherwise the first Chrome window.
fn chrome_window_key(k: &str) -> Result<String, String> {
    let is_chrome = |t: &str| t.ends_with("- Google Chrome") || t == "Google Chrome";
    let wins = input::windows();
    let fg = input::foreground();
    let w = wins
        .iter()
        .find(|w| w.hwnd == fg && is_chrome(&w.title))
        .or_else(|| wins.iter().find(|w| is_chrome(&w.title)))
        .ok_or("no Chrome window is open")?;
    if !input::bring_to_front(w.hwnd) {
        return Err("couldn't bring Chrome to the front".into());
    }
    std::thread::sleep(Duration::from_millis(150));
    if input::foreground() != w.hwnd {
        return Err("Chrome didn't come to the front".into());
    }
    input::press_keys(k)?;
    std::thread::sleep(Duration::from_millis(400));
    Ok(format!("pressed {k} on the Chrome window"))
}

fn chrome_key(k: &str) -> ChromeKey {
    match k.to_lowercase().replace("control", "ctrl").as_str() {
        "alt+left" | "browserback" | "alt+arrowleft" => ChromeKey::Back,
        "alt+right" | "browserforward" | "alt+arrowright" => ChromeKey::Forward,
        "f5" | "ctrl+r" => ChromeKey::Reload,
        "alt+f4" | "ctrl+w" | "ctrl+shift+w" | "ctrl+f4" | "ctrl+t" | "ctrl+n" | "ctrl+shift+n" | "ctrl+shift+t" | "ctrl+tab" | "ctrl+shift+tab" => ChromeKey::Window,
        "ctrl+l" | "f6" | "alt+d" | "ctrl+k" | "ctrl+e" => ChromeKey::Address,
        _ => ChromeKey::Page,
    }
}

/// An element click that agent-browser refused because something sits over the element.
fn covered(e: &str) -> bool {
    let l = e.to_lowercase();
    l.contains("is covered by") || l.contains("would land on that element") || l.contains("intercepts pointer")
}

/// The middle of the box that `get box` reports, wherever in the answer it is.
fn box_center(v: &Value) -> Option<(f64, f64)> {
    if let Some(o) = v.as_object() {
        let n = |k: &str| o.get(k).and_then(Value::as_f64);
        if let (Some(x), Some(y), Some(w), Some(h)) = (n("x"), n("y"), n("width"), n("height")) {
            if w > 0.0 && h > 0.0 {
                return Some((x + w / 2.0, y + h / 2.0));
            }
        }
        return o.values().find_map(box_center);
    }
    v.as_array().and_then(|a| a.iter().find_map(box_center))
}

/// A real mouse press at the middle of element `r`, through whatever covers it.
fn click_at_box(sess: &Sess, r: &str) -> Result<(), String> {
    let b = sess.cmd(&tools::args(&["get", "box", r]), 20)?;
    let (x, y) = box_center(&b).ok_or("could not find where the element is")?;
    let (x, y) = (format!("{x:.1}"), format!("{y:.1}"));
    sess.cmd(&tools::args(&["mouse", "move", &x, &y]), 20)?;
    sess.cmd(&tools::args(&["mouse", "down", "left"]), 20)?;
    sess.cmd(&tools::args(&["mouse", "up", "left"]), 20)?;
    Ok(())
}

/// "ctrl+a" style keys from the AI, as Chrome names them ("Control+a").
fn browser_key(k: &str) -> String {
    k.split('+')
        .map(|p| match p.to_lowercase().as_str() {
            "ctrl" | "control" => "Control".to_string(),
            "alt" => "Alt".into(),
            "shift" => "Shift".into(),
            "win" | "meta" | "cmd" => "Meta".into(),
            "enter" | "return" => "Enter".into(),
            "esc" | "escape" => "Escape".into(),
            "tab" => "Tab".into(),
            "backspace" => "Backspace".into(),
            "delete" | "del" => "Delete".into(),
            "space" => "Space".into(),
            "up" => "ArrowUp".into(),
            "down" => "ArrowDown".into(),
            "left" => "ArrowLeft".into(),
            "right" => "ArrowRight".into(),
            "pageup" | "pgup" => "PageUp".into(),
            "pagedown" | "pgdn" => "PageDown".into(),
            "home" => "Home".into(),
            "end" => "End".into(),
            other => if other.len() == 1 { other.to_string() } else { p.to_string() },
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// Puts saved secrets and the attached text into what is typed. In Chrome the text goes to
/// agent-browser as a program argument, so it is never written to a file or the Logs tab, but it
/// is briefly visible to other programs on this PC while it runs.
fn fill_text(text: &str, spec: &AgentSpec) -> Result<(String, bool), String> {
    let mut t = text.replace("{{ATTACHED}}", spec.attached.as_deref().unwrap_or(""));
    let mut secret = false;
    while let Some(i) = t.find("{{secret:") {
        let Some(j) = t[i..].find("}}") else { break };
        let key = t[i + 9..i + j].trim().to_string();
        let v = crate::vault::get(&key).ok_or_else(|| format!("there is no saved secret called {key}"))?;
        t.replace_range(i..i + j + 2, &v);
        secret = true;
    }
    Ok((t, secret))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chrome_keys() {
        assert_eq!(chrome_key("ctrl+l"), ChromeKey::Address);
        assert_eq!(chrome_key("Control+L"), ChromeKey::Address);
        assert_eq!(chrome_key("alt+left"), ChromeKey::Back);
        assert_eq!(chrome_key("alt+f4"), ChromeKey::Window);
        assert_eq!(chrome_key("enter"), ChromeKey::Page);
        assert_eq!(chrome_key("ctrl+a"), ChromeKey::Page);
    }
    #[test]
    fn box_middle() {
        let v: Value = serde_json::json!({"success": true, "data": {"box": {"x": 10.0, "y": 20.0, "width": 100.0, "height": 40.0}}});
        assert_eq!(box_center(&v), Some((60.0, 40.0)));
        assert!(covered("Element '@e54' is covered by <yt-light-touch-feedback-shape> at its click point, so the input would land on that element instead"));
    }
}
