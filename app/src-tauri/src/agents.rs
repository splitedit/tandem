// Agents mode: one agent per app, each on its own thread with its own cursor colour.
// Every step: read the window's controls (text, cheap), ask the server for one action, show the
// cursor on the control, do it through UI Automation, repeat until done.
use crate::brain::{self, AgentSpec};
use crate::input;
use crate::state::Shared;
use crate::ui::{self, AgentCursor, AgentWindow, COLORS};
use std::sync::Arc;
use std::time::Duration;
use tauri::AppHandle;

pub const MAX_STEPS: usize = 20;
/// How many of the screenshot's areas must look different before it counts as the screen having changed.
const PIX_CHANGED: usize = 4;

/// What an agent hands back: what it says it did, and for a research agent the written summary,
/// which is passed on to the agent that waits for it (Notepad types it).
#[derive(Clone, Debug, Default)]
pub struct AgentOut {
    pub said: String,
    pub doc: Option<String>,
}

/// Runs every agent and returns when all have finished (or Stop was pressed).
/// Agents with no `depends_on` start at once, side by side. An agent that waits for others starts
/// as soon as they have all finished, and gets their results (the research summary) as its attached text.
/// If one it waits for fails, it is skipped.
pub fn run(
    app: &AppHandle,
    shared: &Arc<Shared>,
    run_id: u64,
    job_uid: &str,
    specs: Vec<AgentSpec>,
) -> (usize, usize, Vec<String>) {
    let specs: Vec<AgentSpec> = specs.into_iter().take(COLORS.len()).collect();
    let total = specs.len();
    // Every agent in every running job gets its own number, so cursors never collide.
    let base = shared
        .next_agent
        .fetch_add(total, std::sync::atomic::Ordering::SeqCst);
    let names: Vec<String> = specs
        .iter()
        .enumerate()
        .map(|(i, s)| {
            if s.name.trim().is_empty() {
                format!("Agent {}", base + i + 1)
            } else {
                s.name.clone()
            }
        })
        .collect();
    // Which agents each one waits for. The plan may name one or several ("YouTube, Wikipedia").
    let mut dep: Vec<Vec<usize>> = specs
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let mut v: Vec<usize> = Vec::new();
            for want in split_names(s.depends_on.as_deref().unwrap_or("")) {
                if let Some(d) = find_agent(&names, &specs, &want).filter(|&d| d != i) {
                    if !v.contains(&d) {
                        v.push(d);
                    }
                }
            }
            v
        })
        .collect();
    // An agent whose goal names other agents in this job (a note with what YouTube and Calculator
    // found) waits for them too, even when the plan named only one or none. Writing first only gave
    // a note full of "not yet gathered".
    for i in 0..total {
        let goal = specs[i].goal.to_lowercase();
        // Only agents listed earlier in the plan: the plan lists the ones that find things first.
        for j in 0..i {
            if dep[i].contains(&j) || !names_in(&goal, &names[j]) || reaches(&dep, j, i) {
                continue;
            }
            dep[i].push(j);
        }
    }
    let mut specs = specs;
    for i in 0..total {
        if !dep[i].is_empty() {
            specs[i].depends_on = Some(dep[i].iter().map(|&d| names[d].as_str()).collect::<Vec<_>>().join(", "));
        }
    }
    // Each agent's own row in the memory's task list, so a stopped job can be picked up later.
    for (i, s) in specs.iter().enumerate() {
        log_tasks(shared, job_uid, &run_uid_of(job_uid, i), &names[i], &s.goal, s.depends_on.as_deref(), "pending", "", &[]);
    }

    let mut results: Vec<Option<Result<AgentOut, String>>> = vec![None; total];
    let mut started = vec![false; total];
    let (tx, rx) = std::sync::mpsc::channel::<(usize, Result<AgentOut, String>)>();
    let mut running = 0usize;
    loop {
        // Start everything that can start now.
        let mut progress = true;
        while progress {
            progress = false;
            for i in 0..total {
                if started[i] || shared.cancelled(run_id) {
                    continue;
                }
                let mut spec = specs[i].clone();
                if !dep[i].is_empty() {
                    // Wait until every agent it needs has finished.
                    if dep[i].iter().any(|&d| results[d].is_none()) {
                        continue;
                    }
                    if let Some(&d) = dep[i].iter().find(|&&d| matches!(results[d], Some(Err(_)))) {
                        started[i] = true;
                        // When that agent was itself skipped, name the one that really failed.
                        let why = match &results[d] {
                            Some(Err(e)) if e.starts_with("skipped because ") => e.clone(),
                            _ => format!("skipped because {} did not finish", names[d]),
                        };
                        log_tasks(shared, job_uid, &run_uid_of(job_uid, i), &names[i], &spec.goal, Some(&names[d]), "skipped", &why, &[]);
                        results[i] = Some(Err(why));
                        progress = true;
                        continue;
                    }
                    let outs: Vec<(String, String)> = dep[i]
                        .iter()
                        .filter_map(|&d| match &results[d] {
                            Some(Ok(out)) => Some((names[d].clone(), out.doc.clone().unwrap_or_else(|| out.said.clone()))),
                            _ => None,
                        })
                        .filter(|(_, t)| !t.trim().is_empty())
                        .collect();
                    // A note writer (Notepad, Word) gets everything found before it, not only the
                    // last agent's line: with Calculator in between, the prices, sellers and links
                    // from the research never reached the note.
                    let outs = if is_writer(&specs[i].window) {
                        let mut up: Vec<usize> = (0..total).filter(|&j| j != i && reaches(&dep, i, j)).collect();
                        up.sort_unstable();
                        let all: Vec<(String, String)> = up
                            .iter()
                            .filter_map(|&d| match &results[d] {
                                Some(Ok(out)) => Some((names[d].clone(), out.doc.clone().unwrap_or_else(|| out.said.clone()))),
                                _ => None,
                            })
                            .filter(|(_, t)| !t.trim().is_empty())
                            .collect();
                        if all.len() > outs.len() { all } else { outs }
                    } else {
                        outs
                    };
                    let handed = if outs.len() == 1 {
                        outs.first().map(|o| o.1.clone()).unwrap_or_default()
                    } else {
                        outs.iter()
                            .map(|(n, t)| format!("From {n}:\n{}", t.trim()))
                            .collect::<Vec<_>>()
                            .join("\n\n")
                    };
                    if !handed.trim().is_empty() {
                        spec.goal = spec.goal.replace("{{RESEARCH}}", "the ATTACHED TEXT");
                        spec.attached = Some(handed);
                    } else {
                        spec.goal = spec.goal.replace("{{RESEARCH}}", "what the other agent found");
                    }
                }
                started[i] = true;
                running += 1;
                progress = true;
                let id = base + i;
                let app = app.clone();
                let shared = shared.clone();
                let tx = tx.clone();
                let name = names[i].clone();
                let job_uid = job_uid.to_string();
                std::thread::spawn(move || {
                    let color = COLORS[id % COLORS.len()].to_string();
                    let r = agent(&app, &shared, run_id, id, &name, &color, &spec, &job_uid, i);
                    // Its cursor leaves the screen a moment after it finishes.
                    {
                        let app = app.clone();
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_millis(1200));
                            ui::agent_gone(&app, id);
                        });
                    }
                    if let Err(e) = &r {
                        eprintln!("Tandem agent {name}: {e}");
                    }
                    let _ = tx.send((i, r));
                });
            }
        }
        if running == 0 {
            // Nothing running and nothing could start: either all are done, Stop was pressed, or two
            // agents wait for each other. Then the rest simply start without waiting.
            let left: Vec<usize> = (0..total).filter(|&i| !started[i]).collect();
            if left.is_empty() || shared.cancelled(run_id) {
                break;
            }
            for i in left {
                for &d in &dep[i] {
                    if results[d].is_none() {
                        results[d] = Some(Err("never started".into()));
                    }
                }
            }
            continue;
        }
        match rx.recv() {
            Ok((i, r)) => {
                running -= 1;
                results[i] = Some(r);
            }
            Err(_) => break,
        }
    }

    let mut ok = 0;
    let mut notes = Vec::new();
    for (i, r) in results.into_iter().enumerate() {
        let Some(r) = r else { continue };
        match r {
            Ok(out) => {
                ok += 1;
                if !out.said.trim().is_empty() {
                    notes.push(out.said);
                }
            }
            Err(e) if e == "stopped" || e == "never started" => {}
            // The full error stays in the Logs tab; what you see names the agent in plain words.
            Err(e) => notes.push(format!("{} couldn't finish: {}.", names[i], plain_error(&e))),
        }
    }
    (ok, total, notes)
}

/// The names in a plan's "waits for" field: "YouTube, Wikipedia and Calculator".
fn split_names(s: &str) -> Vec<String> {
    s.to_lowercase()
        .replace(" and ", ",")
        .split([',', ';', '&', '+', '/'])
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

/// The agent a plan means by `want`: its name, its window, or a name that contains it (or the reverse).
fn find_agent(names: &[String], specs: &[AgentSpec], want: &str) -> Option<usize> {
    names
        .iter()
        .position(|n| n.to_lowercase() == want)
        .or_else(|| specs.iter().position(|o| o.window.to_lowercase() == want))
        .or_else(|| {
            (want.chars().count() >= 3).then(|| {
                names.iter().position(|n| {
                    let n = n.to_lowercase();
                    n.chars().count() >= 3 && (n.contains(want) || want.contains(n.as_str()))
                })
            })?
        })
}

/// True when the agent's name stands as its own word (or words) in a goal. Generic names like
/// "Agent 2" never count.
fn names_in(goal_lc: &str, name: &str) -> bool {
    let n = name.trim().to_lowercase();
    if n.chars().count() < 3 || n.starts_with("agent ") {
        return false;
    }
    let mut from = 0;
    while let Some(k) = goal_lc[from..].find(&n) {
        let at = from + k;
        let before = goal_lc[..at].chars().next_back();
        let after = goal_lc[at + n.len()..].chars().next();
        let edge = |c: Option<char>| c.map_or(true, |c| !c.is_alphanumeric());
        if edge(before) && edge(after) {
            return true;
        }
        from = at + n.len();
    }
    false
}

/// True when agent `from` already waits (directly or through others) for agent `to`.
fn reaches(dep: &[Vec<usize>], from: usize, to: usize) -> bool {
    let mut seen = vec![false; dep.len()];
    let mut stack = vec![from];
    while let Some(a) = stack.pop() {
        if a == to {
            return true;
        }
        if std::mem::replace(&mut seen[a], true) {
            continue;
        }
        stack.extend(dep[a].iter().copied());
    }
    false
}

/// True when an agent's goal asks for YouTube's most viewed videos.
fn wants_most_viewed(goal: &str) -> bool {
    let g = goal.to_lowercase();
    g.contains("youtube")
        && ["most view", "most-view", "by views", "by view count", "sort by view", "highest view", "most watched"]
            .iter()
            .any(|k| g.contains(k))
}

/// A YouTube search address without a sort, with "videos, most viewed first" added.
fn youtube_by_views(t: &str) -> Option<String> {
    let l = t.to_lowercase();
    if !l.contains("youtube.com/results?") || !l.contains("search_query=") || l.contains("sp=") {
        return None;
    }
    // Only an address on its own (what goes in the address bar), not a sentence that mentions one.
    if t.trim().contains(char::is_whitespace) {
        return None;
    }
    Some(format!("{}&sp=CAMSAhAB", t.trim()))
}

/// Text written as a stand-in for facts not found yet: "(not yet gathered)", "[placeholder]".
fn has_placeholder(t: &str) -> bool {
    let l = t.to_lowercase();
    ["not yet gathered", "not yet calculated", "not yet found", "not yet known", "not yet available", "to be filled", "[placeholder", "(placeholder", "<placeholder"]
        .iter()
        .any(|k| l.contains(k))
}

/// Buttons an agent never presses on its own: one that throws away the person's unsaved text, and
/// one that buys or fills a cart when the task is not to buy (a Jumia popup got "closed" with Add to
/// cart). Some(reason) when `what` (the control's name, or what is under the pointer) is one of them.
fn forbidden_press(what: &str, goal: &str) -> Option<String> {
    let w = what.to_lowercase().replace('\u{2019}', "'");
    if ["don't save", "dont save", "do not save", "discard", "without saving"].iter().any(|k| w.contains(k)) {
        return Some("did NOT press it: \"Don't save\" throws away the person's unsaved text. Never close or discard their tabs or files. Press Cancel on that prompt, then open a new tab (ctrl+n in Notepad) and work there".into());
    }
    let buys = [
        "add to cart", "add to bag", "add to basket", "buy now", "buy it now", "checkout", "check out",
        "place order", "place your order", "pay now", "proceed to pay", "proceed to checkout",
    ];
    let g = goal.to_lowercase();
    let wants = ["add to cart", "add it to my cart", "add to my cart", "checkout", "check out", "place an order", "place the order"]
        .iter()
        .any(|k| g.contains(k));
    if !wants && buys.iter().any(|k| w.contains(k)) {
        return Some("did NOT press it: that button buys or adds to a cart, and this task is not to buy anything. Close a popup with Esc or its Close (X) button only, or carry on without closing it".into());
    }
    None
}

/// True when the agent's own note says it is choosing "Don't save" (the button itself often has no
/// name the app can read, so the click lands on a bare pane).
fn means_dont_save(note: &str) -> bool {
    let n = note.to_lowercase().replace('\u{2019}', "'");
    let says = ["don't save", "dont save", "do not save", "discard"].iter().any(|k| n.contains(k));
    let refuses = ["never", "not press", "not click", "instead of", "avoid", "won't", "will not", "cancel"].iter().any(|k| n.contains(k));
    says && !refuses
}

/// True when a point is outside the window the agent works in (with a little slack for the frame).
fn outside_window(win: &input::WinInfo, x: i32, y: i32) -> bool {
    const SLACK: i32 = 10;
    x < win.x - SLACK || y < win.y - SLACK || x > win.x + win.w + SLACK || y > win.y + win.h + SLACK
}

/// Video editors draw their timeline, player and media panel themselves: UI Automation sees almost
/// nothing there, so they are worked from the screenshot and the app's own shortcuts.
pub(crate) fn is_video_editor(title_lc: &str) -> bool {
    let named = [
        "capcut", "premiere", "davinci", "after effects", "filmora", "vegas pro", "shotcut", "kdenlive", "openshot",
        "clipchamp", "blender",
    ]
    .iter()
    .any(|e| title_lc.contains(e));
    // "obs" only as its own word, so a title such as "Jobs" doesn't count.
    named || title_lc.split(|c: char| !c.is_alphanumeric()).any(|w| w == "obs")
}

const APP_TIPS_MARK: &str = "(How to work in this app, built into Tandem";

/// Tips for apps that are hard to work from the screen, given to the agent at the start.
fn app_tips(title: &str) -> Option<String> {
    let t = title.to_lowercase();
    if t.contains("capcut") {
        return Some(format!(
            "{APP_TIPS_MARK}.)\n\
CAPCUT draws its own screen, so the controls list is nearly empty: work from the screenshot (a new one comes with every step) and CapCut's keyboard shortcuts.\n\
- Import media: Ctrl+I, or the Import button in the media panel at the top left. In the Windows file box, pick the file and press Open.\n\
- Put a clip on the timeline: drag it from the media panel down onto the timeline at the bottom.\n\
- Zoom the timeline: Ctrl and + (plus) zooms in, Ctrl and - (minus) zooms out.\n\
- Move the playhead to a time: zoom out until that time's label shows on the time ruler just above the tracks, then click the ruler at that label. Left and Right arrows then move it one frame at a time. Clicking the ruler is the dependable way; typing a time into the player is not.\n\
- Split (cut) at the playhead: click the clip on the timeline to select it, then press Ctrl+B.\n\
- Play or pause: Space. Undo: Ctrl+Z. Save: Ctrl+S. Export: Ctrl+E.\n\
- Small notices from CapCut (a shortcut conflict, tips, an update) are not the main window: close them with their X, then carry on in the editor.\n\
- After a shortcut, check the new screenshot once. If it worked, finish; do not keep looking."
        ));
    }
    None
}

/// When `win` is a small window (a notice or popup) or has closed, and the app named `hint` has a
/// proper main window, that main window. None when `win` is already the right one.
fn main_window_instead(win: &input::WinInfo, hint: &str) -> Option<input::WinInfo> {
    let gone = !input::is_shown(win.hwnd);
    if !gone && !input::is_small(win) {
        return None;
    }
    // The app's own dialog (an Open or Save box) is meant to be small: keep working in it.
    if !gone && input::is_dialog(win.hwnd) {
        return None;
    }
    let best = input::find_window(hint)?;
    if best.hwnd == win.hwnd || input::is_small(&best) {
        return None;
    }
    let same_app = gone || {
        let (a, b) = (input::pid_of(best.hwnd), input::pid_of(win.hwnd));
        a != 0 && a == b
    };
    same_app.then_some(best)
}

/// The whole numbers of four or more digits in a text, with thousands commas taken out:
/// "₦1,099,000 and 2256000" gives ["1099000", "2256000"].
fn big_numbers(t: &str) -> Vec<String> {
    let chars: Vec<char> = t.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_digit() {
            cur.push(c);
        } else if (c == ',' || c == ' ' || c == '\u{a0}')
            && !cur.is_empty()
            && chars.get(i + 1).is_some_and(|d| d.is_ascii_digit())
            && chars.get(i + 2).is_some_and(|d| d.is_ascii_digit())
            && chars.get(i + 3).is_some_and(|d| d.is_ascii_digit())
            && !chars.get(i + 4).is_some_and(|d| d.is_ascii_digit())
        {
            // A thousands separator: exactly three digits follow.
        } else {
            if cur.len() >= 4 {
                out.push(cur.trim_start_matches('0').to_string());
            }
            cur.clear();
        }
        i += 1;
    }
    if cur.len() >= 4 {
        out.push(cur.trim_start_matches('0').to_string());
    }
    out
}

/// Figures written short in a text, as whole numbers: "1.2M views" gives "1200000", "350K" gives
/// "350000", "2.5 billion" gives "2500000000".
fn scaled_numbers(t: &str) -> Vec<String> {
    let chars: Vec<char> = t.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() || (i > 0 && (chars[i - 1].is_ascii_digit() || chars[i - 1] == '.')) {
            i += 1;
            continue;
        }
        let mut j = i;
        let mut num = String::new();
        while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == '.' || chars[j] == ',') {
            if chars[j] != ',' {
                num.push(chars[j]);
            }
            j += 1;
        }
        let mut k = j;
        while k < chars.len() && chars[k] == ' ' {
            k += 1;
        }
        let rest: String = chars[k..chars.len().min(k + 8)].iter().collect::<String>().to_lowercase();
        let word_end = |n: usize| rest.chars().nth(n).map_or(true, |c| !c.is_alphabetic());
        let mult: Option<f64> = if rest.starts_with("thousand") {
            Some(1e3)
        } else if rest.starts_with("million") {
            Some(1e6)
        } else if rest.starts_with("billion") {
            Some(1e9)
        } else if rest.starts_with('k') && word_end(1) {
            Some(1e3)
        } else if rest.starts_with('m') && word_end(1) {
            Some(1e6)
        } else if (rest.starts_with('b') && word_end(1)) || (rest.starts_with("bn") && word_end(2)) {
            Some(1e9)
        } else {
            None
        };
        if let (Some(m), Ok(v)) = (mult, num.trim_end_matches('.').parse::<f64>()) {
            let whole = (v * m).round();
            if whole >= 1000.0 && whole < 1e15 {
                out.push(format!("{}", whole as u64));
            }
        }
        i = j.max(i + 1);
    }
    out
}

/// An app the agent writes a note in: its results come from everything found before it.
fn is_writer(window: &str) -> bool {
    let w = window.to_lowercase();
    ["notepad", "wordpad", "word", "docs", "onenote", "sticky notes", "text editor"].iter().any(|k| w.contains(k))
}

/// The id of one agent's run inside a job.
fn run_uid_of(job_uid: &str, idx: usize) -> String {
    format!("{job_uid}-{idx}")
}

/// Saves an agent's own row (position 0) and its checklist (1, 2, ...) to the memory's task list.
#[allow(clippy::too_many_arguments)]
fn log_tasks(
    shared: &Shared,
    job_uid: &str,
    run_uid: &str,
    name: &str,
    goal: &str,
    depends_on: Option<&str>,
    status: &str,
    result: &str,
    checklist: &[(String, bool)],
) {
    let mut tasks = vec![serde_json::json!({
        "position": 0, "kind": "agent", "title": format!("{name}: {}", short(goal, 280)),
        "status": status, "depends_on": depends_on, "result": short(result, 500),
    })];
    for (k, (t, done)) in checklist.iter().enumerate() {
        tasks.push(serde_json::json!({
            "position": k + 1, "kind": "subtask", "title": t,
            "status": if *done { "done" } else if status == "active" { "pending" } else if status == "done" { "done" } else { "skipped" },
        }));
    }
    brain::log(&shared.cfg, "tasks", serde_json::json!({ "job_uid": job_uid, "run_uid": run_uid, "tasks": tasks }), 10);
}

/// Agents that have to work from the screen, and anything that opens a window, take turns, so one
/// never pulls another's window to the front in the middle of its step. Agents that work through
/// agent-desktop or agent-browser don't need the screen and never wait here (except to press keys).
/// Set TANDEM_NO_TURNS=1 to switch turn-taking off.
static SCREEN_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// How many agents are waiting for their turn right now: the one that just finished lets them go first.
static SCREEN_WAITING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(crate) fn screen_turn(
    shared: &Shared,
    run_id: u64,
) -> Result<Option<std::sync::MutexGuard<'static, ()>>, String> {
    use std::sync::atomic::Ordering;
    use std::sync::TryLockError;
    if std::env::var_os("TANDEM_NO_TURNS").is_some() {
        return Ok(None);
    }
    if SCREEN_WAITING.load(Ordering::SeqCst) > 0 {
        std::thread::sleep(Duration::from_millis(150));
    }
    SCREEN_WAITING.fetch_add(1, Ordering::SeqCst);
    let got = loop {
        match SCREEN_TURN.try_lock() {
            Ok(g) => break Ok(g),
            Err(TryLockError::Poisoned(p)) => break Ok(p.into_inner()),
            Err(TryLockError::WouldBlock) => {
                if shared.cancelled(run_id) {
                    break Err("stopped".to_string());
                }
                std::thread::sleep(Duration::from_millis(60));
            }
        }
    };
    SCREEN_WAITING.fetch_sub(1, Ordering::SeqCst);
    got.map(Some)
}

pub(crate) fn find_or_launch(
    spec: &AgentSpec,
    run_id: u64,
    shared: &Shared,
) -> Result<input::WinInfo, String> {
    if let Some(w) = input::find_window(&spec.window) {
        return Ok(w);
    }
    let Some(launch) = spec.launch.as_deref().filter(|l| !l.trim().is_empty()) else {
        // It may have been opened a moment ago ("open Notepad and type hello") and still be
        // starting, so give it a few seconds to appear.
        for _ in 0..80 {
            if shared.cancelled(run_id) {
                return Err("stopped".into());
            }
            std::thread::sleep(Duration::from_millis(100));
            if let Some(w) = input::find_window(&spec.window) {
                return Ok(w);
            }
        }
        return Err(format!("couldn't find a window called \"{}\"", spec.window));
    };
    // A web app (Telegram Web) may already be open in a browser tab whose window title says
    // something else: use that tab instead of opening the site again.
    let web = launch.trim();
    let host = if web.contains("://") || web.to_lowercase().starts_with("www.") { host_of(web) } else { None };
    if let Some(h) = &host {
        if let Some(w) = browser_with(h, &spec.window, shared) {
            crate::live::note(&format!("{}: found {h} open in a browser tab", spec.window));
            return Ok(w);
        }
    }
    // A new window comes up in front of whatever another agent is doing, so opening one takes its
    // turn on the screen. The turn is kept until the window has appeared.
    let _turn = screen_turn(shared, run_id)?;
    open(launch)?;
    // Big apps such as video editors can take many seconds to show their window.
    for n in 0..300 {
        if shared.cancelled(run_id) {
            return Err("stopped".into());
        }
        std::thread::sleep(Duration::from_millis(100));
        if let Some(w) = input::find_window(&spec.window) {
            return Ok(w);
        }
        // The site opened in a tab whose title does not name the app: match it by its address.
        if n % 15 == 14 {
            if let Some(w) = host.as_deref().and_then(|h| browser_with(h, &spec.window, shared)) {
                return Ok(w);
            }
        }
    }
    Err(format!(
        "opened {launch} but no \"{}\" window appeared",
        spec.window
    ))
}

/// Whether the screen turn can be lent out while this agent waits for the AI: someone is waiting
/// for it, and no other agent works in this same window.
fn turn_can_lend(hwnd: isize) -> bool {
    use std::sync::atomic::Ordering;
    if SCREEN_WAITING.load(Ordering::SeqCst) == 0 {
        return false;
    }
    let same = AGENT_WINDOWS.lock().map(|v| v.iter().filter(|h| **h == hwnd).count()).unwrap_or(2);
    same <= 1
}

/// Errors that start with this stop the agent: a popup is in the way and can't be closed safely.
const POPUP_STOP: &str = "A popup got in the way";

/// The windows agents are working in right now, so one agent never closes another agent's dialog.
static AGENT_WINDOWS: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());

/// Popups closed recently, by title, with how many times and when last.
static POPUPS_CLOSED: std::sync::Mutex<Vec<(String, u32, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());

/// While this lives, its window counts as an agent's window.
pub(crate) struct WorkingIn(isize);

impl WorkingIn {
    pub(crate) fn new(h: isize) -> Self {
        if let Ok(mut v) = AGENT_WINDOWS.lock() {
            v.push(h);
        }
        WorkingIn(h)
    }
}

impl Drop for WorkingIn {
    fn drop(&mut self) {
        if let Ok(mut v) = AGENT_WINDOWS.lock() {
            if let Some(i) = v.iter().position(|h| *h == self.0) {
                v.remove(i);
            }
        }
    }
}

/// A window that got in the way of the agent's app: a system dialog, a notification or another
/// app's popup, in front or under the point about to be clicked. Never the app itself, its own
/// dialogs, Tandem, another agent's app, or an ordinary app window.
fn intruder(win: &input::WinInfo, at: Option<(i32, i32)>) -> Option<isize> {
    // The window in front counts only when it sits over the app (a popup elsewhere on the screen,
    // or a window the person is using beside it, is left alone).
    let front = input::foreground();
    let over_app = input::info(front).map_or(false, |f| {
        f.x < win.x + win.w && win.x < f.x + f.w && f.y < win.y + win.h && win.y < f.y + f.h
    });
    let mut seen = if over_app { vec![front] } else { Vec::new() };
    if let Some((x, y)) = at {
        seen.push(input::window_at(x, y));
    }
    let agents: Vec<isize> = AGENT_WINDOWS.lock().map(|v| v.clone()).unwrap_or_default();
    let own_pid = input::pid_of(win.hwnd);
    seen.into_iter().find(|&h| {
        if h == 0 || h == win.hwnd || input::is_own(h) || input::owned_by(h, win.hwnd) {
            return false;
        }
        let pid = input::pid_of(h);
        if pid != 0 && pid == own_pid {
            return false;
        }
        if agents.iter().any(|&a| a == h || input::owned_by(h, a) || (pid != 0 && input::pid_of(a) == pid)) {
            return false;
        }
        input::is_popup(h)
    })
}

/// The only buttons ever pressed on a popup that got in the way: ones that close it or put it off.
/// Never OK, Allow, Yes, Install, Restart, Update or anything else that accepts or changes something.
fn safe_to_press(name: &str) -> bool {
    let n = name.replace('&', "").trim().trim_end_matches(['.', '\u{2026}']).trim().to_lowercase();
    matches!(n.as_str(), "close" | "cancel" | "not now" | "later" | "remind me later" | "maybe later" | "dismiss")
}

/// When a system dialog, a notification or another app's popup is in the way, closes it the safe
/// way (Esc, then a Close / Cancel / Not now / Later button) and returns true. False when nothing is
/// in the way. An error starting with POPUP_STOP when there is no safe way, or the same popup came
/// back after being closed twice: the agent then stops and says what the popup says.
/// Takes no input lock: callers that don't already hold it take it first.
fn clear_popup(win: &input::WinInfo, at: Option<(i32, i32)>) -> Result<bool, String> {
    let Some(h) = intruder(win, at) else { return Ok(false) };
    let title = input::info(h).map(|i| i.title).unwrap_or_default();
    let app = short(&win.title, 40);
    // What it says and which buttons it has, read the same way as any app.
    let (buttons, says, safe) = match crate::uia::Uia::new().and_then(|u| u.snapshot(h).map(|s| (u, s))) {
        Ok((u, snap)) => {
            let mut buttons: Vec<String> = Vec::new();
            let mut says: Vec<String> = Vec::new();
            let mut safe: Option<(usize, (i32, i32))> = None;
            for (i, n) in snap.nodes.iter().enumerate() {
                let name = n.name.trim();
                if name.is_empty() {
                    continue;
                }
                if n.role == "Button" {
                    if !buttons.iter().any(|b| b == name) {
                        buttons.push(name.to_string());
                    }
                    if safe.is_none() && safe_to_press(name) {
                        safe = Some((i, n.center()));
                    }
                } else if n.role == "Text" && name != title.trim() && says.len() < 4 {
                    says.push(short(name, 120));
                }
            }
            (buttons, says, safe.map(|s| (u, snap, s)))
        }
        Err(_) => (Vec::new(), Vec::new(), None),
    };
    let what = format!(
        "\"{}\"{}{}",
        short(&title, 60),
        if says.is_empty() { String::new() } else { format!(", which says: {}", says.join(" ")) },
        if buttons.is_empty() { String::new() } else { format!(" (buttons: {})", buttons.join(", ")) }
    );
    crate::live::note(&format!("interruption: a popup {what} is over \"{app}\""));
    let key = title.trim().to_lowercase();
    let closed_before = POPUPS_CLOSED
        .lock()
        .map(|mut v| {
            v.retain(|(_, _, t)| t.elapsed() < Duration::from_secs(15 * 60));
            v.iter().find(|(k, _, _)| *k == key).map_or(0, |(_, n, _)| *n)
        })
        .unwrap_or(0);
    if closed_before >= 2 {
        crate::live::note(&format!("interruption: popup {what} came back after being closed twice, so the agent stopped"));
        return Err(format!(
            "{POPUP_STOP}: {what} kept coming back after I closed it twice, so I stopped. Deal with it yourself, then run the task again"
        ));
    }
    // 1. Esc, with the popup itself in front, so the key can't go anywhere else.
    let mut how = String::new();
    if (input::bring_to_front(h) || input::foreground() == h) && input::foreground() == h {
        let _ = input::press_keys("esc");
        let _ = crate::screen::wait_change(400, &|| false);
        if !input::is_shown(h) {
            how = "Esc".into();
        }
    }
    // 1b. Windows' own panels (Search, Start, a notification) close when the app is put back in
    // front; one opened over Chrome after a click hit the taskbar, and stopped the agent.
    if how.is_empty() {
        let back = input::dialog_of(win.hwnd).map(|d| d.hwnd).unwrap_or(win.hwnd);
        if input::bring_to_front(back) {
            std::thread::sleep(Duration::from_millis(400));
            if !input::is_shown(h) || intruder(win, at).is_none() {
                how = "going back to the app".into();
            }
        }
    }
    // 2. A button that only closes it or puts it off.
    if how.is_empty() {
        if let Some((_u, snap, (id, (cx, cy)))) = &safe {
            let label = snap.nodes.get(*id).map(|n| n.name.trim().to_string()).unwrap_or_default();
            let pressed = matches!(snap.invoke(*id), Ok(true));
            if !pressed && input::window_at(*cx, *cy) == h {
                input::click(*cx, *cy, false, false);
            }
            std::thread::sleep(Duration::from_millis(400));
            if !input::is_shown(h) {
                how = format!("its \"{label}\" button");
            }
        }
    }
    if how.is_empty() {
        crate::live::note(&format!("interruption: popup {what} has no safe way to close it, so the agent stopped"));
        return Err(format!(
            "{POPUP_STOP}: {what}. I didn't press any of its buttons, because none of them is a safe way to close it (I only use Esc, Close, Cancel, Not now or Later). Close it yourself, then run the task again"
        ));
    }
    if let Ok(mut v) = POPUPS_CLOSED.lock() {
        match v.iter_mut().find(|(k, _, _)| *k == key) {
            Some(e) => {
                e.1 += 1;
                e.2 = std::time::Instant::now();
            }
            None => v.push((key, 1, std::time::Instant::now())),
        }
    }
    let target = input::dialog_of(win.hwnd).map(|d| d.hwnd).unwrap_or(win.hwnd);
    let back = input::bring_to_front(target);
    crate::live::note(&format!(
        "interruption: closed popup \"{}\" with {how}{}",
        short(&title, 60),
        if back { format!(", back to \"{app}\"") } else { String::new() }
    ));
    Ok(true)
}

/// Puts the agent's window in front and confirms it, so keystrokes never land in another app.
pub(crate) fn ensure_front(win: &input::WinInfo) -> Result<(), String> {
    // When the app has a dialog open (Save as, a "replace?" question), that dialog is what has to be
    // in front: putting the main window in front behind its back failed and lost the dialog.
    let target = input::dialog_of(win.hwnd).map(|d| d.hwnd).unwrap_or(win.hwnd);
    for _ in 0..3 {
        let front = input::foreground();
        if front == target || (input::owned_by(front, win.hwnd) && input::is_dialog(front)) {
            return Ok(());
        }
        // A system dialog, notification or another app's popup in front: close it safely first.
        clear_popup(win, None)?;
        if input::bring_to_front(target) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Err(format!(
        "couldn't bring \"{}\" to the front, so nothing was typed (it would have gone to another app)",
        win.title
    ))
}

/// How the last screenshot maps onto the real desktop: it was shrunk by `scale`, and the display it
/// shows starts at (ox, oy) (not 0,0 when the app is on a second monitor).
#[derive(Clone, Copy)]
struct Shot {
    scale: f64,
    ox: i32,
    oy: i32,
}

impl Shot {
    /// No picture: any x,y are already real screen pixels.
    const NONE: Shot = Shot { scale: 1.0, ox: 0, oy: 0 };

    /// A point in the picture, as a real screen point.
    fn pt(self, x: i32, y: i32) -> (i32, i32) {
        (
            (f64::from(x) * self.scale).round() as i32 + self.ox,
            (f64::from(y) * self.scale).round() as i32 + self.oy,
        )
    }

    /// A real screen point, in the picture numbers the AI works in (the reverse of `pt`). Everything
    /// the AI is told (the controls list, what a click hit, why a click was refused) goes through
    /// this, so it never sees two kinds of numbers.
    fn back(self, x: i32, y: i32) -> (i32, i32) {
        let s = if self.scale > 0.0 { self.scale } else { 1.0 };
        (
            (f64::from(x - self.ox) / s).round() as i32,
            (f64::from(y - self.oy) / s).round() as i32,
        )
    }

    /// The picture numbers for the display that holds this real screen point.
    fn view(x: i32, y: i32) -> Shot {
        let (scale, ox, oy) = crate::screen::view_at((x, y));
        Shot { scale, ox, oy }
    }
}

/// The controls list with every "@x,y wxh" turned into picture numbers, the same ones the screenshot
/// and the click history use.
fn view_text(text: &str, shot: Shot) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        out.push_str(&view_line(line, shot).unwrap_or_else(|| line.to_string()));
    }
    out
}

fn view_line(line: &str, shot: Shot) -> Option<String> {
    let at = line.rfind(" @")?;
    let (head, tail) = line.split_at(at);
    let body = tail[2..].trim_end_matches(['\n', '\r']);
    let ending = &tail[2 + body.len()..];
    let (pos, size) = body.split_once(' ')?;
    let (x, y) = pos.split_once(',')?;
    let (w, h) = size.split_once('x')?;
    let (x, y, w, h): (i32, i32, i32, i32) = (x.parse().ok()?, y.parse().ok()?, w.parse().ok()?, h.parse().ok()?);
    let (vx, vy) = shot.back(x, y);
    let s = if shot.scale > 0.0 { shot.scale } else { 1.0 };
    let vw = ((f64::from(w) / s).round() as i32).max(1);
    let vh = ((f64::from(h) / s).round() as i32).max(1);
    Some(format!("{head} @{vx},{vy} {vw}x{vh}{ending}"))
}

/// Where a click or scroll goes: the control's centre, or the point picked on a screenshot.
fn click_point(
    action: &brain::Action,
    snap: &crate::uia::Snapshot,
    shot: Shot,
) -> Result<(i32, i32), String> {
    if let Some(n) = action.id.and_then(|i| snap.nodes.get(i)) {
        return Ok(n.center());
    }
    if let (Some(x), Some(y)) = (action.x, action.y) {
        return Ok(shot.pt(x, y));
    }
    Err("needs a control id, or x and y from a screenshot".into())
}

/// A point picked on a shrunk screenshot is a few pixels off, and a toolbar button is only a few
/// dozen wide, so clicks near small controls missed. If the point is on, or right beside, a small
/// button-like control, aim at the middle of that control instead. Big things (a canvas, a page, a
/// text area) are left alone: there the exact point is what was meant.
/// Returns the new point and the name of the control it snapped to, if it moved.
fn snap_to_control(snap: &crate::uia::Snapshot, px: i32, py: i32) -> (i32, i32, Option<String>) {
    const REACH: i32 = 12;
    const CLICKABLE: [&str; 9] = [
        "Button", "MenuItem", "TabItem", "ListItem", "CheckBox", "Hyperlink", "RadioButton",
        "SplitButton", "ComboBox",
    ];
    let mut best: Option<(i64, &crate::uia::Node)> = None;
    for n in &snap.nodes {
        if !CLICKABLE.contains(&n.role.as_str()) || n.w <= 0 || n.h <= 0 {
            continue;
        }
        // Only small controls: a long list row or a wide menu bar is not what is being aimed at.
        if n.w > 260 || n.h > 120 {
            continue;
        }
        // How far the point is outside the control (0 when inside).
        let dx = (n.x - px).max(px - (n.x + n.w)).max(0);
        let dy = (n.y - py).max(py - (n.y + n.h)).max(0);
        if dx > REACH || dy > REACH {
            continue;
        }
        let outside = i64::from(dx * dx + dy * dy);
        let area = i64::from(n.w) * i64::from(n.h);
        // Inside beats beside; among those inside, the smallest (the innermost) wins.
        let score = if outside == 0 { area } else { 1_000_000 + outside * 100 + area };
        if best.map_or(true, |(b, _)| score < b) {
            best = Some((score, n));
        }
    }
    match best {
        Some((_, n)) => {
            let (cx, cy) = n.center();
            let label = if n.name.is_empty() { n.role.clone() } else { format!("{} \"{}\"", n.role, n.name) };
            (cx, cy, Some(label))
        }
        None => (px, py, None),
    }
}

/// What the click hit, in words the agent can use: ` on Button "Oval" (selected)`.
fn what_is_at(uia: &crate::uia::Uia, x: i32, y: i32) -> String {
    uia.describe_at(x, y)
        .map(|d| {
            if d.contains("\"Tandem\"") {
                " on Tandem's own window, NOT the app (the click did not reach the control; try again or use a keyboard shortcut)".to_string()
            } else {
                format!(" on {d}")
            }
        })
        .unwrap_or_default()
}

/// How close to the bottom of the window or of the usable screen a spot counts as "at the edge".
const EDGE_PX: i32 = 70;

/// A spot at the very bottom of the agent's window (or just above the taskbar) with nothing under it
/// but the window itself. That is usually something that shows only while the pointer hovers a link
/// (Chrome's link address at the bottom left) or a result cut off at the edge: clicking it does nothing,
/// and the agent kept clicking it.
fn edge_dead_spot(uia: &crate::uia::Uia, win: &input::WinInfo, x: i32, y: i32) -> bool {
    let bottom = (win.y + win.h).min(input::work_bottom());
    if y < bottom - EDGE_PX {
        return false;
    }
    match uia.describe_at(x, y) {
        Some(d) => d.to_lowercase().starts_with("window"),
        None => false,
    }
}

/// What the agent is told when it aims at such a spot.
fn edge_words(x: i32, y: i32) -> String {
    let (x, y) = Shot::view(x, y).back(x, y);
    format!(
        "did NOT click at {x},{y}: that spot is at the bottom edge of the window and there is no link or button there, only the window. It is probably the link address that shows at the bottom while the pointer hovers a link, or a result cut off at the edge"
    )
}

/// Stops a click that would land on a different app (for example a chat window behind the dialog the
/// agent was aiming for). Those clicks pulled focus away, the dialog vanished, and the agent spiralled.
fn refuse_other_app(win: &input::WinInfo, x: i32, y: i32) -> Result<(), String> {
    let (vx, vy) = Shot::view(x, y).back(x, y);
    // A popup covering the spot (a system dialog, a notification) is closed safely, then checked again.
    if input::click_blocked(win.hwnd, x, y).is_some() && clear_popup(win, Some((x, y)))? {
        let _ = ensure_front(win);
    }
    match input::click_blocked(win.hwnd, x, y) {
        None => Ok(()),
        Some(other) => {
            crate::live::note(&format!("refused click at {x},{y}: it is on {other}, not on \"{}\"", short(&win.title, 40)));
            Err(format!(
                "refused to click at {vx},{vy}: that spot is on {other}, not on this app, so the click was NOT made. What you wanted is not there. Use a control [id] from the list (dialogs are listed first), or look again"
            ))
        }
    }
}

/// A real mouse click in the agent's window, after making sure that window is in front.
fn mouse_click(
    shared: &Shared,
    win: &input::WinInfo,
    x: i32,
    y: i32,
    right: bool,
    double: bool,
) -> Result<(), String> {
    if !shared.cfg.allow_mouse {
        return Err("the mouse is turned off".into());
    }
    {
        let _g = input::INPUT_LOCK.lock();
        ensure_front(win)?;
        refuse_other_app(win, x, y)?;
        input::click(x, y, right, double);
    }
    // Let a menu, popup or page react before the next look.
    std::thread::sleep(Duration::from_millis(250));
    Ok(())
}

fn mouse_scroll(
    shared: &Shared,
    win: &input::WinInfo,
    x: i32,
    y: i32,
    down: i32,
    right: i32,
) -> Result<(), String> {
    if !shared.cfg.allow_mouse {
        return Err("the mouse is turned off".into());
    }
    {
        let _g = input::INPUT_LOCK.lock();
        ensure_front(win)?;
        input::scroll_at(x, y, down, right);
    }
    std::thread::sleep(Duration::from_millis(60));
    Ok(())
}

/// Runs one simple follow-up action (key, type, scroll, wait) with no new look at the screen.
fn quick(
    shared: &Shared,
    win: &input::WinInfo,
    a: &brain::Action,
    shot: Shot,
    uia: &crate::uia::Uia,
) -> Result<String, String> {
    // Points in a follow-up come from the same screenshot as the first action.
    let pt = |x: Option<i32>, y: Option<i32>| -> Result<(i32, i32), String> {
        match (x, y) {
            (Some(x), Some(y)) => Ok(shot.pt(x, y)),
            _ => Err("a follow-up click or drag needs x and y from the screenshot".into()),
        }
    };
    match a.kind.as_str() {
        "click" | "double_click" | "right_click" => {
            let (px, py) = pt(a.x, a.y)?;
            if edge_dead_spot(uia, win, px, py) {
                return Err(format!("{}. Click the link itself in the page, or pick another result or source", edge_words(px, py)));
            }
            mouse_click(shared, win, px, py, a.kind == "right_click", a.kind == "double_click")?;
            let (vx, vy) = shot.back(px, py);
            Ok(format!("{} at {vx},{vy}{}", a.kind.replace('_', " "), what_is_at(uia, px, py)))
        }
        "drag" => {
            if !shared.cfg.allow_mouse {
                return Err("the mouse is turned off".into());
            }
            let (x1, y1) = pt(a.x, a.y)?;
            let (x2, y2) = pt(a.x2, a.y2)?;
            {
                let _g = input::INPUT_LOCK.lock();
                ensure_front(win)?;
                refuse_other_app(win, x1, y1)?;
                refuse_other_app(win, x2, y2)?;
                input::drag(x1, y1, x2, y2);
            }
            let ((a1, b1), (a2, b2)) = (shot.back(x1, y1), shot.back(x2, y2));
            Ok(format!("dragged from {a1},{b1} to {a2},{b2}"))
        }
        "key" => {
            let keys = a.keys.clone().unwrap_or_default();
            let done = {
                let _g = input::INPUT_LOCK.lock();
                ensure_front(win)?;
                press_agent_keys(uia, win, &keys)?
            };
            // A new page or the address bar needs a moment before the next keys land.
            std::thread::sleep(Duration::from_millis(if keys.to_lowercase().contains("enter") { 350 } else { 120 }));
            Ok(done)
        }
        "type" => {
            let text = a.text.clone().unwrap_or_default();
            let how = {
                let _g = input::INPUT_LOCK.lock();
                ensure_front(win)?;
                put_text_in(uia, win, &text)
            };
            let check = check_text(uia, &text);
            Ok(format!("{how} \"{}\" where the focus is{check}", short(&text, 200)))
        }
        "scroll" => {
            let amount = a.amount.unwrap_or(5).clamp(1, 15);
            let dir = a.direction.clone().unwrap_or_else(|| "down".into());
            let (down, right) = match dir.as_str() {
                "up" => (-amount, 0),
                "left" => (0, -amount),
                "right" => (0, amount),
                _ => (amount, 0),
            };
            mouse_scroll(shared, win, win.x + win.w / 2, win.y + win.h / 2, down, right)
                .map(|_| format!("scrolled {dir} {amount}"))
        }
        "wait" => {
            // Until the screen changes and settles, at most half a second.
            let _ = crate::screen::wait_change(500, &|| false);
            Ok("waited".into())
        }
        other => Err(format!("{other} can't follow another action")),
    }
}

/// A controls-list line without its number, position and indentation, so the same control compares
/// equal before and after a click even when the numbering shifted.
fn norm_line(l: &str) -> String {
    let t = l.trim();
    let t = t.split_once("] ").map(|(_, r)| r).unwrap_or(t);
    t.split(" @").next().unwrap_or(t).to_string()
}

fn short(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// A plain-words account of what changed after a click: empty means nothing visibly did.
fn what_changed(old_text: &str, new_text: &str, old_title: &str, hwnd: isize) -> String {
    use std::collections::HashSet;
    let mut parts: Vec<String> = Vec::new();
    if let Some(w) = input::info(hwnd) {
        if !w.title.is_empty() && w.title != old_title {
            parts.push(format!("window title is now \"{}\"", short(&w.title, 80)));
        }
    }
    let front = input::foreground();
    if front != 0 && front != hwnd {
        if let Some(f) = input::info(front) {
            if !f.title.is_empty() {
                parts.push(format!("another window is now in front: \"{}\"", short(&f.title, 80)));
            }
        }
    }
    if !old_text.is_empty() {
        let old: HashSet<String> = old_text.lines().map(norm_line).collect();
        let new: HashSet<String> = new_text.lines().map(norm_line).collect();
        let added: Vec<&String> = new.iter().filter(|l| !old.contains(*l)).collect();
        let gone = old.iter().filter(|l| !new.contains(*l)).count();
        if !added.is_empty() {
            let mut ex: Vec<String> = added.iter().map(|l| short(l, 60)).collect();
            ex.sort();
            parts.push(format!(
                "{} new controls appeared, e.g. {}",
                added.len(),
                ex.iter().take(3).cloned().collect::<Vec<_>>().join(" | ")
            ));
        }
        if gone > 0 {
            parts.push(format!("{gone} controls went away"));
        }
    }
    parts.join("; ")
}

/// After a click the agent stops for this long before doing anything else, so a page, tab or
/// dialog has time to open and the next step looks at the result instead of clicking again.
const CLICK_WAIT_MS: u64 = 3000;
/// The shorter pause when the clicked control reported that it took.
const CLICK_QUICK_MS: u64 = 800;

fn is_click_kind(kind: &str) -> bool {
    matches!(kind, "invoke" | "click" | "double_click" | "right_click")
}

/// How long to wait after the click that was just reported: the full time, unless the control itself
/// said it took ("selected" or "on"), when a short pause is enough.
fn click_wait_ms(history: &[String]) -> u64 {
    let took = history
        .last()
        .map_or(false, |l| l.contains("(selected") || l.contains("(on"));
    if took {
        CLICK_QUICK_MS
    } else {
        CLICK_WAIT_MS
    }
}

/// Waits after a click until the screen has reacted, not for a fixed time (see screen::wait_change).
/// `ms` is the longest wait. Stop still works at once.
fn wait_after_click(shared: &Shared, run_id: u64, ms: u64) {
    let (took, changed) = crate::screen::wait_change(ms, &|| shared.cancelled(run_id));
    crate::metrics::write("click_wait", serde_json::json!({ "ms": took, "changed": changed }));
}

/// A cheap fingerprint of the controls list, to tell whether the screen changed.
#[allow(dead_code)]
fn fp_of(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}


/// Text longer than this is pasted in one go instead of typed key by key. Typing sends one key per
/// letter, and when the PC lags keys get repeated or dropped ("cccorder", "mmmm").
const PASTE_FROM: usize = 3;

/// Puts text where the focus is: pasted when it is long or has line breaks, typed when it is short.
/// Pastes the text in one go and then puts back what was on the clipboard before, so the person's
/// own copied text is not lost. False when the paste could not be done.
pub(crate) fn paste_keeping_clipboard(text: &str) -> bool {
    let before = input::get_clipboard().ok();
    if input::set_clipboard(text).is_err() {
        return false;
    }
    std::thread::sleep(Duration::from_millis(30));
    let ok = input::press_keys("ctrl+v").is_ok();
    // The app reads the clipboard when it handles Ctrl+V: give it a moment before it is put back.
    std::thread::sleep(Duration::from_millis(180));
    if let Some(b) = before.filter(|b| !b.is_empty()) {
        let _ = input::set_clipboard(&b);
    }
    ok
}

/// Returns "pasted" or "typed" for the history. Call with the input lock held.
fn put_text(text: &str) -> &'static str {
    if text.chars().count() > PASTE_FROM || text.contains('\n') {
        if paste_keeping_clipboard(text) {
            return "pasted";
        }
        crate::live::note("paste failed, typing the text key by key instead");
    }
    input::type_text(text);
    std::thread::sleep(Duration::from_millis(80));
    "typed"
}

thread_local! {
    /// This agent's name and goal, for the checks that run deep inside a step.
    static AGENT: std::cell::RefCell<(String, String)> = const { std::cell::RefCell::new((String::new(), String::new())) };
}

fn agent_name() -> String {
    AGENT.with(|a| a.borrow().0.clone())
}

fn agent_goal() -> String {
    AGENT.with(|a| a.borrow().1.to_lowercase())
}

/// The last long text an agent wrote into Notepad (the research summary), so a later paste can
/// check it copied the right thing.
static SUMMARY: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// After a long paste into a window that is not Notepad: that window and how the box must start.
/// Enter is not pressed there while the box shows something else.
static PASTE_WANT: std::sync::Mutex<Option<(isize, String)>> = std::sync::Mutex::new(None);

/// The file open in a Notepad window, from its title ("tandem.log - Notepad" gives "tandem.log",
/// an empty string for an untitled tab). None when the window is not Notepad.
fn notepad_file(title: &str) -> Option<String> {
    let t = title.trim();
    if t.eq_ignore_ascii_case("notepad") {
        return Some(String::new());
    }
    let (f, app) = t.rsplit_once(" - ")?;
    if !app.trim().eq_ignore_ascii_case("notepad") {
        return None;
    }
    Some(f.trim().trim_start_matches('*').trim().to_lowercase())
}

/// A file that is never where an agent's text goes unless the goal names it: the app's own log
/// (tandem.log), any other log, and settings files.
fn not_ours_file(file: &str) -> bool {
    let f = file.trim().trim_start_matches('*').trim().to_lowercase();
    let f = f.split(" (").next().unwrap_or(&f).trim().to_string();
    [".log", ".ini", ".cfg", ".conf", ".json", ".toml", ".yaml", ".yml", ".reg", ".env", ".bat", ".cmd", ".ps1"]
        .iter()
        .any(|e| f.ends_with(e))
}

/// The start of a long text, squashed, used to check that a box or document holds it.
fn text_start(t: &str) -> String {
    squash(t).chars().take(60).collect()
}

/// Notepad sanity check, run just before a long text goes into Notepad (input lock held, Notepad in
/// front). When the open tab is the app's log, another log or settings file, or holds other text,
/// it opens a new tab (ctrl+n) so nothing is written into a file that isn't ours.
fn notepad_new_tab_if_not_ours(uia: &crate::uia::Uia, win: &input::WinInfo, text: &str) -> String {
    let title = input::info(win.hwnd).map(|i| i.title).unwrap_or_else(|| win.title.clone());
    let Some(file) = notepad_file(&title) else { return String::new() };
    let want = text_start(text);
    if want.chars().count() < 40 {
        return String::new();
    }
    let goal = agent_goal();
    if !file.is_empty() && goal.contains(&file) {
        return String::new();
    }
    let have = squash(&uia.document_text(win.hwnd).unwrap_or_default());
    let have_start: String = have.chars().take(60).collect();
    let reason = if not_ours_file(&file) {
        "it is not a file of ours"
    } else if !have.is_empty() && !have.contains(&want) && !want.starts_with(&have_start) && !goal.contains("append") {
        "it already holds other text"
    } else {
        return String::new();
    };
    if input::press_keys("ctrl+n").is_err() {
        return String::new();
    }
    std::thread::sleep(Duration::from_millis(700));
    let shown = if file.is_empty() { "untitled".to_string() } else { file };
    crate::live::note(&format!("{}: opened a new Notepad tab: the open one ({shown}) {reason}", agent_name()));
    format!(" (opened a new Notepad tab first: the open one, {shown}, {reason})")
}

/// Puts a text where the focus is, after the Notepad check. A long text written into Notepad is kept
/// as the summary; a long text put anywhere else makes Enter wait until the box shows it.
/// Call with the input lock held and the window in front.
fn put_text_in(uia: &crate::uia::Uia, win: &input::WinInfo, text: &str) -> String {
    let title = input::info(win.hwnd).map(|i| i.title).unwrap_or_else(|| win.title.clone());
    let in_notepad = notepad_file(&title).is_some();
    let first = if in_notepad { notepad_new_tab_if_not_ours(uia, win, text) } else { String::new() };
    let how = put_text(text);
    let start = text_start(text);
    if start.chars().count() >= 40 {
        if in_notepad {
            if let Ok(mut s) = SUMMARY.lock() {
                *s = Some(text.to_string());
            }
        } else if let Ok(mut w) = PASTE_WANT.lock() {
            *w = Some((win.hwnd, start));
        }
    }
    format!("{how}{first}")
}

/// Finds the Notepad tab that holds the summary: never a log or settings file, and, when an agent
/// wrote a summary this session, the tab that holds it (another tab with text when none does).
/// It may switch Notepad to that tab. Gives the window, the tab's file and its text.
fn find_notepad_text(uia: &crate::uia::Uia) -> Option<(input::WinInfo, String, String)> {
    let pads: Vec<input::WinInfo> = input::windows().into_iter().filter(|w| notepad_file(&w.title).is_some()).collect();
    if pads.is_empty() {
        return None;
    }
    let want = SUMMARY.lock().ok().and_then(|s| s.clone()).map(|s| text_start(&s));
    let good = |file: &str, text: &str, strict: bool| -> bool {
        let t = squash(text);
        if t.chars().count() < 20 || not_ours_file(file) {
            return false;
        }
        match (&want, strict) {
            (Some(w), true) => t.contains(w.as_str()),
            _ => true,
        }
    };
    let passes: &[bool] = if want.is_some() { &[true, false] } else { &[false] };
    for &strict in passes {
        for p in &pads {
            let file = notepad_file(&p.title).unwrap_or_default();
            if let Some(t) = uia.document_text(p.hwnd) {
                if good(&file, &t, strict) {
                    return Some((p.clone(), file, t));
                }
            }
            // The summary may be in another tab: look through the tabs that are not logs.
            let Ok(snap) = uia.snapshot(p.hwnd) else { continue };
            for (i, n) in snap.nodes.iter().enumerate() {
                if n.role != "TabItem" {
                    continue;
                }
                let tab = n.name.trim().trim_start_matches('*').trim().to_lowercase();
                if not_ours_file(&tab) || (!file.is_empty() && tab.starts_with(&file)) {
                    continue;
                }
                if snap.invoke(i).unwrap_or(false) {
                    std::thread::sleep(Duration::from_millis(400));
                    if let Some(t) = uia.document_text(p.hwnd) {
                        if good(&tab, &t, strict) {
                            let w = input::info(p.hwnd).unwrap_or_else(|| p.clone());
                            return Some((w, tab, t));
                        }
                    }
                }
            }
        }
    }
    None
}

/// Goes to the Notepad tab that holds the summary, selects all and copies it, and comes back to
/// `back`, so what gets pasted is a fresh copy and never something left on the clipboard.
/// Call with the input lock held. Gives the copied text.
fn recopy_from_notepad(uia: &crate::uia::Uia, back: &input::WinInfo) -> Result<String, String> {
    let name = agent_name();
    let Some((pad, file, text)) = find_notepad_text(uia) else {
        if let Some(s) = SUMMARY.lock().ok().and_then(|s| s.clone()) {
            input::set_clipboard(&s)?;
            crate::live::note(&format!("{name}: the summary is not open in Notepad any more, so the copy kept from when it was written was used"));
            return Ok(s);
        }
        return Err("couldn't find the text in Notepad to copy (no open tab holds it; tandem.log and other log or settings files don't count). Nothing was pasted".into());
    };
    let mut copied = false;
    if input::bring_to_front(pad.hwnd) {
        std::thread::sleep(Duration::from_millis(300));
        if input::press_keys("ctrl+a").is_ok() {
            std::thread::sleep(Duration::from_millis(80));
            if input::press_keys("ctrl+c").is_ok() {
                std::thread::sleep(Duration::from_millis(250));
                copied = input::get_clipboard().map(|c| text_start(&c) == text_start(&text)).unwrap_or(false);
            }
            let _ = input::press_keys("ctrl+home");
        }
    }
    if !copied {
        // The keys did not reach the document: put the same text on the clipboard directly.
        input::set_clipboard(&text)?;
    }
    ensure_front(back)?;
    std::thread::sleep(Duration::from_millis(300));
    let shown = if file.is_empty() { "untitled".to_string() } else { file };
    crate::live::note(&format!("{name}: went back to Notepad ({shown}), selected all and copied it again"));
    Ok(text)
}

fn is_paste(keys: &str) -> bool {
    matches!(keys.to_lowercase().replace(' ', "").as_str(), "ctrl+v" | "control+v")
}

fn is_enter(keys: &str) -> bool {
    matches!(keys.to_lowercase().trim(), "enter" | "return")
}

/// Whether a paste here should first copy the text again from Notepad: the goal is about Notepad's
/// text and this window is not Notepad.
fn paste_from_notepad(win: &input::WinInfo) -> bool {
    let title = input::info(win.hwnd).map(|i| i.title).unwrap_or_else(|| win.title.clone());
    notepad_file(&title).is_none()
        && agent_goal().contains("notepad")
        && input::windows().iter().any(|w| notepad_file(&w.title).is_some())
}

/// Presses an agent's keys (input lock held, window in front), with two guards:
/// a paste whose text should come from Notepad copies it again from Notepad first, clears the box,
/// pastes, and checks the box shows it (again up to 3 times); Enter is not pressed in a box that
/// was pasted into while it shows something else.
fn press_agent_keys(uia: &crate::uia::Uia, win: &input::WinInfo, keys: &str) -> Result<String, String> {
    let name = agent_name();
    if is_paste(keys) && paste_from_notepad(win) {
        let mut seen = String::new();
        for attempt in 1..=3 {
            let text = recopy_from_notepad(uia, win)?;
            let want = text_start(&text);
            // Clear the box first, so a saved draft or an old paste is not sent with it.
            let before = uia.focused_text().map(|b| squash(&b)).unwrap_or_default();
            if !before.is_empty() {
                input::press_keys("ctrl+a")?;
                std::thread::sleep(Duration::from_millis(60));
                input::press_keys("delete")?;
                std::thread::sleep(Duration::from_millis(120));
            }
            input::press_keys("ctrl+v")?;
            std::thread::sleep(Duration::from_millis(500));
            if let Ok(mut w) = PASTE_WANT.lock() {
                *w = Some((win.hwnd, want.clone()));
            }
            match uia.focused_text().map(|b| squash(&b)) {
                None => {
                    return Ok("copied the text again from Notepad and pasted it (the box could not be read back to check it)".into());
                }
                Some(b) if b.starts_with(&want) => {
                    return Ok("copied the text again from Notepad and pasted it: the box shows it".into());
                }
                Some(b) => {
                    seen = b.chars().take(80).collect();
                    crate::live::note(&format!("{name}: after pasting, the box shows \"{seen}\", not the Notepad text (try {attempt}): clearing it and copying again"));
                    let _ = input::press_keys("ctrl+a");
                    std::thread::sleep(Duration::from_millis(60));
                    let _ = input::press_keys("delete");
                    std::thread::sleep(Duration::from_millis(120));
                }
            }
        }
        return Err(format!(
            "pasted 3 times, but the box still shows \"{seen}\" and not the Notepad text, so it was cleared. Do not press Enter. Click inside the message box, then press ctrl+v again"
        ));
    }
    if is_enter(keys) {
        let want = PASTE_WANT.lock().ok().and_then(|w| w.clone());
        if let Some((h, start)) = want {
            if h == win.hwnd {
                if let Some(b) = uia.focused_text().map(|b| squash(&b)) {
                    if !b.contains(&start) {
                        let shown: String = b.chars().take(80).collect();
                        crate::live::note(&format!("{name}: did not press Enter: the box shows \"{shown}\", not the text that was pasted"));
                        return Err(format!(
                            "Enter was not pressed: the box shows \"{shown}\" and not the text you meant to send. Press ctrl+v (the text is copied again from Notepad first), then check the box"
                        ));
                    }
                }
                if let Ok(mut w) = PASTE_WANT.lock() {
                    *w = None;
                }
            }
        }
    }
    input::press_keys(keys).map(|_| format!("pressed {keys}"))
}

/// The site of a web address, without www ("https://web.telegram.org/k/" gives "web.telegram.org").
fn host_of(url: &str) -> Option<String> {
    let u = url.trim();
    let rest = u.split_once("://").map(|(_, r)| r).unwrap_or(u);
    if rest.contains(' ') || rest.contains('\\') {
        return None;
    }
    let host = rest.split(['/', '?', '#', ':']).next()?.to_lowercase();
    let host = host.trim_start_matches("www.").to_string();
    (host.contains('.')).then_some(host)
}

/// A browser window that is on `host` already: its address bar shows that site, or one of its tabs is
/// called like the app (that tab is brought forward). So a site that is open in a tab is used, not
/// opened again and then looked for by window title.
fn browser_with(host: &str, hint: &str, shared: &Shared) -> Option<input::WinInfo> {
    let uia = crate::uia::Uia::new().ok()?;
    let hint = hint.trim().to_lowercase();
    let label = host.split('.').rev().nth(1).unwrap_or(host).to_string();
    let browsers: Vec<input::WinInfo> = input::windows().into_iter().filter(|w| input::is_browser_title(&w.title)).collect();
    for w in &browsers {
        let Ok(snap) = uia.snapshot(w.hwnd) else { continue };
        if address_bar(&snap).and_then(|u| host_of(&u)).is_some_and(|h| h == host || h.ends_with(&format!(".{host}"))) {
            return Some(w.clone());
        }
    }
    for w in &browsers {
        let Ok(snap) = uia.snapshot(w.hwnd) else { continue };
        for (i, n) in snap.nodes.iter().enumerate() {
            if n.role != "TabItem" {
                continue;
            }
            let nm = n.name.to_lowercase();
            if !((!hint.is_empty() && nm.contains(&hint)) || nm.contains(&label) || nm.contains(host)) {
                continue;
            }
            let _ = snap.invoke(i);
            std::thread::sleep(Duration::from_millis(400));
            let now = input::info(w.hwnd).unwrap_or_else(|| w.clone());
            if now.title.to_lowercase().contains(&hint) || now.title.to_lowercase().contains(&label) {
                return Some(now);
            }
            if shared.cfg.allow_mouse {
                let (cx, cy) = n.center();
                let _g = input::INPUT_LOCK.lock();
                if input::bring_to_front(w.hwnd) {
                    std::thread::sleep(Duration::from_millis(200));
                    input::click(cx, cy, false, false);
                    std::thread::sleep(Duration::from_millis(500));
                }
            }
            return Some(input::info(w.hwnd).unwrap_or_else(|| w.clone()));
        }
    }
    None
}

/// Squashes spaces and line breaks, so "a\r\nb" and "a\nb" compare equal.
fn squash(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A long text that was typed or pasted, as a short key, so the same text is not put in twice.
fn big_text_key(text: &str) -> Option<String> {
    let t = squash(text);
    (t.chars().count() >= 40).then(|| t.chars().take(160).collect())
}

/// Whether the document (or the focused text box) already holds this text.
fn doc_has(uia: &crate::uia::Uia, win: &input::WinInfo, text: &str) -> bool {
    let want: String = squash(text).chars().take(80).collect();
    if want.is_empty() {
        return false;
    }
    [uia.document_text(win.hwnd), uia.focused_text()]
        .into_iter()
        .flatten()
        .any(|got| squash(&got).contains(&want))
}

const ALREADY_TYPED: &str = "SKIPPED: this text was already typed and the document shows it. Do not type it again: move on (save, or finish).";

/// Reads the focused text box back and says whether the text really arrived, so a garbled or lost
/// paste is caught at once instead of the agent typing everything again.
fn check_text(uia: &crate::uia::Uia, text: &str) -> String {
    let want = squash(text);
    if want.is_empty() {
        return String::new();
    }
    for wait in [0u64, 600] {
        std::thread::sleep(Duration::from_millis(wait));
        match uia.focused_text() {
            None => return String::new(),
            Some(got) => {
                if squash(&got).contains(&want) {
                    return " (checked: the text box now shows exactly this text, so it worked. Do not type it again)".into();
                }
                if wait > 0 {
                    let have = squash(&got);
                    let tail: String = have.chars().rev().take(120).collect::<Vec<_>>().into_iter().rev().collect();
                    crate::live::note(&format!("text check failed: wanted {} chars, box ends with \"{}\"", want.chars().count(), short(&tail, 80)));
                    return format!(
                        " (WARNING: read the text box back and it does NOT show this text. It ends with: \"{tail}\". The text may have gone somewhere else or been garbled. Check the screen before typing again, and never type it twice into the same box)"
                    );
                }
            }
        }
    }
    String::new()
}

/// This PC's real folders, read once from Windows. Before this the agent guessed the user folder
/// ("C:\Users\User", "C:\Users\Joe Dean") and every save failed.
struct Folders {
    user: String,
    home: String,
    desktop: String,
    documents: String,
    downloads: String,
}

fn folders() -> &'static Folders {
    static F: std::sync::OnceLock<Folders> = std::sync::OnceLock::new();
    F.get_or_init(|| {
        let home = std::env::var("USERPROFILE").unwrap_or_default();
        let user = std::env::var("USERNAME").unwrap_or_default();
        let shell = shell_folders();
        let pick = |key: &str, fallback: &str| -> String {
            shell
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| format!("{home}{}{fallback}", std::path::MAIN_SEPARATOR))
        };
        Folders {
            desktop: pick("Desktop", "Desktop"),
            documents: pick("Personal", "Documents"),
            downloads: pick("{374DE290-123F-4565-9164-39C4925E467B}", "Downloads"),
            user,
            home,
        }
    })
}

/// The person's own folders, by name, for finding a file they mention ("the movie in my downloads").
pub(crate) fn user_folders() -> Vec<(&'static str, String)> {
    let f = folders();
    vec![
        ("downloads", f.downloads.clone()),
        ("desktop", f.desktop.clone()),
        ("documents", f.documents.clone()),
        ("videos", format!("{}{}Videos", f.home, std::path::MAIN_SEPARATOR)),
        ("music", format!("{}{}Music", f.home, std::path::MAIN_SEPARATOR)),
        ("pictures", format!("{}{}Pictures", f.home, std::path::MAIN_SEPARATOR)),
    ]
}

/// Where Windows says the Desktop, Documents and Downloads folders are (they move when OneDrive
/// backs them up), from the registry's "Shell Folders" list.
fn shell_folders() -> Vec<(String, String)> {
    let mut cmd = std::process::Command::new("reg");
    cmd.args([
        "query",
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders",
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // no console window flashing up
    }
    let Ok(out) = cmd.output() else { return Vec::new() };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let (k, v) = l.trim().split_once("REG_SZ")?;
            Some((k.trim().to_string(), v.trim().to_string()))
        })
        .collect()
}

/// True facts about this PC, put at the top of what the agent reads each step, so it never guesses
/// a user name or a folder, and knows which windows are open.
fn pc_facts(win: &input::WinInfo, dialog: Option<&input::WinInfo>) -> String {
    let f = folders();
    let open: Vec<String> = input::windows()
        .into_iter()
        .take(8)
        .map(|w| short(&w.title, 40))
        .filter(|t| !t.trim().is_empty())
        .collect();
    let mut s = String::from("FACTS ABOUT THIS PC (true, use them exactly, never guess a user name or folder):\n");
    s.push_str(&format!("- Windows user name: {}. Home folder: {}\n", f.user, f.home));
    s.push_str(&format!(
        "- Desktop: {}\n- Documents: {}\n- Downloads: {}\n",
        f.desktop, f.documents, f.downloads
    ));
    s.push_str(&format!("- Your app's window: \"{}\"\n", short(&win.title, 60)));
    if let Some(d) = dialog {
        s.push_str(&format!("- A dialog of your app is open: \"{}\" (its controls are listed first below)\n", short(&d.title, 60)));
    }
    if !open.is_empty() {
        s.push_str(&format!("- Open windows, front first: {}\n", open.join(" | ")));
    }
    s.push_str("- Clicks that would land on another app's window are refused, so aim only at your app or its dialog.\n");
    s.push_str("- To SAVE a file, answer {\"kind\":\"save_as\",\"text\":\"<full path>\"}, for example \"");
    s.push_str(&format!("{}\\\\notes.txt", f.desktop.replace('\\', "\\\\")));
    s.push_str("\". It opens Save as, fills in the name, presses Save, asks the person before replacing a file, and checks the file exists. Do not drive the Save as box yourself.\n");
    if !input::is_browser_title(&win.title) {
        s.push_str("- For FILE and FOLDER jobs and system facts, answer {\"kind\":\"os\",\"op\":\"...\",\"path\":\"...\",\"dest\":\"...\"} instead of clicking: it runs silently and exactly. op is make_folder, make_file (text = what goes in it), rename (dest = the new name only), move or copy (dest = the folder it goes into), list (what is in a folder), open (a folder or file), open_app (path = an installed app's name) or sysinfo (Windows version, PC, memory, disk). Paths are full, or start with Desktop\\, Documents\\ or Downloads\\. It never deletes, installs or changes settings: for those ask the person and do it on screen. Paint drawing and other on-screen work stays on screen. When the person asks to DRAG something (\"drag the file into the Photos folder\"), do it on screen instead: a drag from the file to the folder, in File Explorer's list or its left pane, so they see it happen.\n");
    }
    s.push('\n');
    s
}

/// A file path the agent gave, made full: "recorders.txt" or "Desktop\recorders.txt" go to the real
/// Desktop, "Documents\..." and "Downloads\..." to those folders.
#[cfg(windows)]
pub(crate) fn full_path(raw: &str) -> String {
    let f = folders();
    let t = raw.trim().trim_matches('"').replace('/', "\\");
    if t.len() > 2 && t.as_bytes()[1] == b':' {
        return t;
    }
    let t = t.trim_start_matches("~\\").to_string();
    let lower = t.to_lowercase();
    for (name, dir) in [("desktop\\", &f.desktop), ("documents\\", &f.documents), ("downloads\\", &f.downloads)] {
        // "Downloads" on its own is the folder itself, never Desktop\Downloads.
        if lower == name.trim_end_matches('\\') {
            return dir.to_string();
        }
        if lower.starts_with(name) {
            return format!("{}\\{}", dir, &t[name.len()..]);
        }
    }
    format!("{}\\{}", f.desktop, t)
}

/// A path the AI wrote, made full: absolute paths stay, "~/x", "Desktop/x", "Documents/x" and
/// "Downloads/x" go to those folders, anything else lands on the Desktop. (macOS and Linux.)
#[cfg(not(windows))]
pub(crate) fn full_path(raw: &str) -> String {
    let f = folders();
    let t = raw.trim().trim_matches('"').replace('\\', "/");
    if t.starts_with('/') {
        return t;
    }
    let t = t.trim_start_matches("~/").to_string();
    let lower = t.to_lowercase();
    for (name, dir) in [("desktop/", &f.desktop), ("documents/", &f.documents), ("downloads/", &f.downloads)] {
        if lower == name.trim_end_matches('/') {
            return dir.to_string();
        }
        if lower.starts_with(name) {
            return format!("{}/{}", dir, &t[name.len()..]);
        }
    }
    format!("{}/{}", f.desktop, t)
}

/// Computer jobs done silently, with nothing shown: make, rename, move and copy files and folders
/// and list a folder (plain file calls), open a folder, file or app (Windows' ShellExecute), and
/// read system facts (one hidden PowerShell line). Only these jobs, built by the app itself (the AI never writes the command), only
/// inside the person's own home folder, never replacing anything. Deleting, installing and
/// changing settings are refused here: those need the person's yes. Every command is written to
/// the Logs tab, and after a file job the folder is opened so the person sees the result.
pub(crate) fn os_job(name: &str, op: &str, path: &str, dest: &str, text: &str) -> Result<String, String> {
    let op = op.trim().to_lowercase().replace([' ', '-'], "_");
    let f = folders();
    // A path the job may touch: made full, inside the home folder, no "..", no odd characters.
    let inside = |raw: &str| -> Result<String, String> {
        if raw.trim().is_empty() {
            return Err(format!("{op} needs a path"));
        }
        // %USERPROFILE%\..., ~\..., Pictures\, Music\ and Videos\ live in the home folder.
        let mut r = raw.trim().trim_matches('"').replace('/', "\\");
        for pre in ["%userprofile%", "~"] {
            let head = r.get(..pre.len()).unwrap_or("");
            let rest = r.get(pre.len()..).unwrap_or("x").to_string();
            if head.eq_ignore_ascii_case(pre) && (rest.is_empty() || rest.starts_with('\\')) {
                r = format!("{}{}", f.home, rest);
            }
        }
        let low = r.to_lowercase();
        if ["pictures", "music", "videos"].iter().any(|d| low == *d || low.starts_with(&format!("{d}\\"))) {
            r = format!("{}\\{}", f.home, r);
        }
        let p = full_path(&r);
        let p = p.trim_end_matches('\\').to_string();
        if p.split('\\').any(|part| part == ".." || part == ".")
            || p.chars().any(|c| "\"*?<>|\r\n\t".contains(c) || (c as u32) < 32)
            || p.get(2..).unwrap_or("").contains(':')
        {
            return Err(format!("won't use the path \"{p}\""));
        }
        let home = f.home.trim_end_matches('\\').to_lowercase();
        let low = p.to_lowercase();
        let mine = [&f.home, &f.desktop, &f.documents, &f.downloads]
            .iter()
            .map(|d| d.trim_end_matches('\\').to_lowercase())
            .any(|d| !d.is_empty() && (low == d || low.starts_with(&format!("{d}\\"))));
        if home.is_empty() || !mine {
            return Err(format!("{p} is outside your own folders, so I won't touch it silently"));
        }
        Ok(p)
    };
    let exists = |p: &str| std::path::Path::new(p).exists();
    let parent = |p: &str| p.rsplit_once('\\').map(|(a, _)| a.to_string()).unwrap_or_default();
    // Where a move or copy really lands: inside dest when dest is a folder that exists.
    let landing = |from: &str, to: &str| -> String {
        if std::path::Path::new(to).is_dir() {
            format!("{}\\{}", to, from.rsplit('\\').next().unwrap_or(from))
        } else {
            to.to_string()
        }
    };
    let fail = |what: &str, e: std::io::Error| format!("couldn't {what}: {e}");
    let (out, show): (String, Option<String>) = match op.as_str() {
        "make_folder" | "new_folder" | "create_folder" | "mkdir" => {
            let p = inside(path)?;
            if exists(&p) {
                return Ok(format!("the folder {p} is already there"));
            }
            std::fs::create_dir_all(&p).map_err(|e| fail(&format!("make {p}"), e))?;
            (String::new(), Some(p))
        }
        "make_file" | "new_file" | "create_file" => {
            let p = inside(path)?;
            if exists(&p) {
                // Already made with exactly this text (often by this same job a step earlier): done.
                let now = std::fs::read_to_string(&p).unwrap_or_default();
                if now == text || (now.trim() == text.trim() && !text.trim().is_empty()) {
                    return Ok(format!("{p} is already there with that text, so that part is done"));
                }
                // An empty file is filled in rather than refused.
                if now.is_empty() && !text.is_empty() {
                    std::fs::write(&p, text).map_err(|e| fail(&format!("write {p}"), e))?;
                    return Ok(format!("wrote the text into {p} (it was empty)"));
                }
                return Err(format!("{p} already exists, so I didn't replace it"));
            }
            std::fs::create_dir_all(parent(&p)).map_err(|e| fail(&format!("make the folder for {p}"), e))?;
            std::fs::write(&p, text).map_err(|e| fail(&format!("write {p}"), e))?;
            (String::new(), Some(p))
        }
        "rename" => {
            let p = inside(path)?;
            let new = dest.trim().trim_matches('"');
            if new.is_empty() || new.contains(['\\', '/', ':']) || new == "." || new == ".." {
                return Err("rename needs just the new name in dest, like \"Test\"".into());
            }
            if new.chars().any(|c| "\"*?<>|".contains(c) || (c as u32) < 32) {
                return Err(format!("won't use the name \"{new}\""));
            }
            if !exists(&p) {
                return Err(format!("{p} isn't there, so nothing was renamed"));
            }
            let to = format!("{}\\{}", parent(&p), new);
            if exists(&to) && !to.eq_ignore_ascii_case(&p) {
                return Err(format!("{to} already exists, so I didn't rename over it"));
            }
            std::fs::rename(&p, &to).map_err(|e| fail(&format!("rename {p}"), e))?;
            (String::new(), Some(to))
        }
        "move" | "copy" => {
            let p = inside(path)?;
            let d = inside(dest)?;
            if !exists(&p) {
                return Err(format!("{p} isn't there, so nothing was done"));
            }
            let to = landing(&p, &d);
            if exists(&to) {
                return Err(format!("{to} already exists, so I didn't replace it"));
            }
            if to.to_lowercase().starts_with(&format!("{}\\", p.to_lowercase())) {
                return Err(format!("can't {op} {p} into itself"));
            }
            if op == "move" {
                std::fs::rename(&p, &to).map_err(|e| fail(&format!("move {p}"), e))?;
            } else {
                copy_all(std::path::Path::new(&p), std::path::Path::new(&to)).map_err(|e| fail(&format!("copy {p}"), e))?;
            }
            (String::new(), Some(to))
        }
        "list" | "list_folder" => {
            let p = inside(path)?;
            let mut lines = Vec::new();
            for e in std::fs::read_dir(&p).map_err(|e| fail(&format!("read {p}"), e))?.flatten().take(80) {
                let name = e.file_name().to_string_lossy().to_string();
                match e.metadata() {
                    Ok(m) if m.is_dir() => lines.push(format!("[folder] {name}")),
                    Ok(m) => lines.push(format!("{name}  ({} bytes)", m.len())),
                    Err(_) => lines.push(name),
                }
            }
            (lines.join("\n"), None)
        }
        "open" | "open_folder" | "open_file" => {
            let p = inside(path)?;
            if !exists(&p) {
                return Err(format!("{p} isn't there"));
            }
            let ext = p.rsplit('.').next().unwrap_or("").to_lowercase();
            if !std::path::Path::new(&p).is_dir()
                && ["exe", "msi", "bat", "cmd", "com", "ps1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "scr", "reg", "lnk", "url", "hta", "cpl", "msc", "jar", "appx", "msix"].contains(&ext.as_str())
            {
                return Err(format!("{p} is a program or shortcut, so I won't run it silently: ask the person"));
            }
            crate::shell::open(&p, "")?;
            (format!("opened {p}"), None)
        }
        "open_app" | "start_app" | "launch" => {
            let app = path.trim();
            if app.is_empty() || app.contains(|c: char| ".\\/:&|<>^%\"`\r\n".contains(c)) {
                return Err("open_app needs just an installed app's name, like \"Paint\"".into());
            }
            crate::live::note(&format!("{name}: opening the app \"{app}\" (silent, no window of its own)"));
            // Done once its window shows (at most 1.5 s), not after a fixed wait.
            match crate::apps::find(app) {
                Some(found) => {
                    crate::apps::launch_and_wait(&found, Duration::from_millis(1500))?;
                }
                None => {
                    open(app)?;
                    let _ = crate::screen::wait_change(1500, &|| false);
                }
            }
            return Ok(format!("opened the app {app}"));
        }
        "sysinfo" | "system_info" | "windows_version" => (
            powershell(concat!(
                "$o = Get-CimInstance Win32_OperatingSystem; $c = Get-CimInstance Win32_ComputerSystem; ",
                "$p = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name; ",
                "$d = Get-CimInstance Win32_LogicalDisk -Filter \"DeviceID='C:'\"; ",
                "$v = Get-ItemProperty 'HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion'; ",
                "'Windows: ' + $o.Caption + ' ' + $v.DisplayVersion + ' (build ' + $o.BuildNumber + '.' + $v.UBR + ', ' + $o.OSArchitecture + ')'; ",
                "'Computer name: ' + $env:COMPUTERNAME; 'Maker and model: ' + $c.Manufacturer + ' ' + $c.Model; 'Processor: ' + $p; ",
                "'Memory: ' + [math]::Round($c.TotalPhysicalMemory / 1GB, 1) + ' GB'; ",
                "'Drive C: ' + [math]::Round($d.FreeSpace / 1GB, 1) + ' GB free of ' + [math]::Round($d.Size / 1GB, 1) + ' GB'"
            ))?,
            None,
        ),
        "delete" | "remove" | "erase" | "trash" | "del" | "rm" | "rmdir" => {
            return Err("deleting is never done silently: ask the person first, and only do it on screen if they say yes".into())
        }
        "install" | "uninstall" | "setting" | "settings" | "set" | "registry" | "run" | "command" | "script" => {
            return Err(format!("\"{op}\" is not allowed silently: installing, running commands and changing settings need the person's yes, so ask them"))
        }
        other => {
            return Err(format!(
                "unknown computer job \"{other}\": use make_folder, make_file, rename, move, copy, list, open, open_app or sysinfo"
            ))
        }
    };
    crate::live::note(&format!(
        "{name}: computer job {op} done{}",
        if out.trim().is_empty() { String::new() } else { format!(": {}", short(out.trim(), 300)) }
    ));
    if let Some(p) = show {
        if !exists(&p) {
            return Err(format!("the {op} job ran but {p} is not there"));
        }
        show_in_folder(&p);
        let said = match op.as_str() {
            "rename" => format!("renamed it, it is now {p}"),
            "move" => format!("moved it to {p}"),
            "copy" => format!("copied it to {p}"),
            "make_file" | "new_file" | "create_file" => format!("made the file {p}"),
            _ => format!("made the folder {p}"),
        };
        return Ok(format!("{said} (checked it is there, and opened its folder for the person)"));
    }
    Ok(if out.trim().is_empty() { format!("{op} done") } else { format!("{op}: {}", short(out.trim(), 1200)) })
}

/// Copies a file, or a folder with everything in it.
fn copy_all(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            copy_all(&e.path(), &to.join(e.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

/// A PowerShell single-quoted string: inside one only quote marks mean anything, and a doubled
/// one stands for itself (PowerShell also counts the curly ones as quotes).
#[allow(dead_code)]
fn lit(s: &str) -> String {
    let mut o = String::from("'");
    for c in s.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            o.push(c);
        }
        o.push(c);
    }
    o.push('\'');
    o
}

/// Runs a one-line PowerShell script in a hidden window (never shown). Gives up after 30 seconds.
fn powershell(script: &str) -> Result<String, String> {
    // A plain -Command, never -EncodedCommand: hidden, encoded PowerShell is what malware uses, so
    // antivirus software flags it. The script is one line built by Tandem itself (only system facts
    // are read this way now; files are handled in Rust and opening goes through ShellExecute).
    let full = format!("$ErrorActionPreference = 'Stop'; [Console]::OutputEncoding = [Text.Encoding]::UTF8; {script}");
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &full])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console ever shows
    }
    let mut child = cmd.spawn().map_err(|e| format!("couldn't start PowerShell: {e}"))?;
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() > Duration::from_secs(30) => {
                let _ = child.kill();
                return Err("PowerShell took longer than 30 seconds, so I stopped it".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(format!("PowerShell: {e}")),
        }
    }
    let out = child.wait_with_output().map_err(|e| format!("PowerShell: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    if out.status.success() {
        Ok(text)
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let first = err.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("it gave no reason");
        Err(format!("PowerShell said: {first}"))
    }
}

/// Opens the folder that holds `path` in File Explorer with it selected, so the person sees it.
fn show_in_folder(path: &str) {
    #[cfg(windows)]
    let mut cmd = std::process::Command::new("explorer.exe");
    // Finder with the file selected on a Mac; the folder in the file manager on Linux.
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg("-R");
        c
    };
    #[cfg(target_os = "linux")]
    let mut cmd = std::process::Command::new("xdg-open");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.raw_arg(format!("/select,\"{path}\""));
    }
    #[cfg(target_os = "macos")]
    cmd.arg(path);
    #[cfg(target_os = "linux")]
    cmd.arg(std::path::Path::new(path).parent().map(|p| p.to_path_buf()).unwrap_or_else(|| path.into()));
    let _ = cmd.spawn();
}

fn modified(path: &str) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Saves the app's document to `raw_path` the same way every time, instead of the agent guessing
/// where the file name box and the Save button are: open Save as, put the full path in the File
/// name box, press Save, ask the person before replacing a file, then check the file is on disk.
/// Counts failed saves in a row for the current run, so a save that cannot work is reported
/// instead of retried for ever (even in unlimited test mode).
static SAVE_FAILS: std::sync::Mutex<(u64, u32)> = std::sync::Mutex::new((0, 0));

/// The file a goal asks to save to, as a full path: "save it on my desktop as tandem tips.txt" gives
/// the Desktop folder plus "tandem tips.txt". None when the goal names no file with an extension.
pub(crate) fn save_target(goal: &str) -> Option<String> {
    let low = goal.to_lowercase();
    if !low.contains("save") {
        return None;
    }
    let at = low.rfind(" as ")?;
    let rest = goal[at + 4..].trim();
    // The name runs up to the first word that ends in a short extension (".txt", ".md", ".csv").
    let mut name = Vec::new();
    let mut found = false;
    for w in rest.split_whitespace() {
        let w = w.trim_end_matches([',', ';', '!', '?']);
        let clean = w.trim_end_matches('.');
        name.push(clean.trim_matches(['"', '\'']).to_string());
        if let Some((stem, ext)) = clean.rsplit_once('.') {
            if !stem.is_empty() && (1..=5).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()) {
                found = true;
                break;
            }
        }
        if name.len() > 6 {
            break;
        }
    }
    if !found {
        return None;
    }
    let name = name.join(" ");
    if name.contains(['\\', '/', ':']) {
        return Some(full_path(&name));
    }
    let f = folders();
    let dir = if low.contains("desktop") {
        &f.desktop
    } else if low.contains("download") {
        &f.downloads
    } else {
        &f.documents
    };
    Some(format!("{}\\{name}", dir.trim_end_matches('\\')))
}

pub(crate) fn save_as(
    app: &AppHandle,
    shared: &Shared,
    run_id: u64,
    win: &input::WinInfo,
    uia: &crate::uia::Uia,
    raw_path: &str,
) -> Result<String, String> {
    let r = save_as_inner(app, shared, run_id, win, uia, raw_path);
    let mut g = SAVE_FAILS.lock().unwrap_or_else(|e| e.into_inner());
    if g.0 != run_id {
        *g = (run_id, 0);
    }
    match r {
        Ok(s) => {
            g.1 = 0;
            Ok(s)
        }
        Err(e) => {
            g.1 += 1;
            if g.1 >= 2 {
                Err(format!("{e}. STOP: save_as failed {} times in a row. Do NOT call it again: use the fail action and tell the person what you saw", g.1))
            } else {
                Err(e)
            }
        }
    }
}

fn save_as_inner(
    app: &AppHandle,
    shared: &Shared,
    run_id: u64,
    win: &input::WinInfo,
    uia: &crate::uia::Uia,
    raw_path: &str,
) -> Result<String, String> {
    if raw_path.trim().is_empty() {
        return Err("save_as needs the full file path in text".into());
    }
    let path = full_path(raw_path);
    if let Some(dir) = std::path::Path::new(&path).parent() {
        if !dir.exists() {
            return Err(format!("the folder {} does not exist", dir.display()));
        }
    }
    let before = modified(&path);
    let wait_dialog = |ms: u64| -> Option<input::WinInfo> {
        let mut left = ms;
        loop {
            if let Some(d) = input::dialog_of(win.hwnd) {
                return Some(d);
            }
            if left == 0 || shared.cancelled(run_id) {
                return None;
            }
            std::thread::sleep(Duration::from_millis(150));
            left = left.saturating_sub(150);
        }
    };
    // 1. Open the Save as box, unless it is open already. Apps use different keys for it.
    let mut dialog = input::dialog_of(win.hwnd);
    if dialog.is_none() {
        for keys in ["ctrl+shift+s", "f12", "ctrl+s"] {
            {
                let _g = input::INPUT_LOCK.lock();
                ensure_front(win)?;
                input::press_keys(keys)?;
            }
            dialog = wait_dialog(2500);
            if dialog.is_some() {
                break;
            }
        }
    }
    let Some(d) = dialog else {
        return Err("no Save as box opened (tried ctrl+shift+s, f12 and ctrl+s)".into());
    };
    crate::live::note(&format!("save_as: dialog \"{}\" open, saving to {path}", short(&d.title, 40)));
    // 2. The File name box.
    let snap = uia.snapshot(d.hwnd)?;
    // Two steps, the way Windows expects: type the FOLDER and press Enter (the box jumps there),
    // then type only the file NAME. Pasting a whole path into Notepad's box did not stick: the
    // box kept its own auto-made name and Windows asked to replace some other file.
    let p = std::path::Path::new(&path);
    let dir = p.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
    let fname = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| path.clone());
    let box_text = |t: &str, enter: bool| -> Result<(), String> {
        let _g = input::INPUT_LOCK.lock();
        ensure_front(win)?;
        input::press_keys("alt+n")?; // jumps to the File name box
        std::thread::sleep(Duration::from_millis(150));
        input::press_keys("ctrl+a")?;
        input::type_text(t);
        std::thread::sleep(Duration::from_millis(120));
        if enter {
            input::press_keys("enter")?;
        }
        Ok(())
    };
    if !dir.is_empty() {
        box_text(&dir, true)?;
        // The box moves to that folder: carry on once it has (at most 0.8 s).
        let _ = crate::screen::wait_change(800, &|| false);
        if input::dialog_of(win.hwnd).is_none() {
            return Err(format!("the Save as box closed while I was moving it to {dir}. Nothing was saved. Look at the screen before trying again"));
        }
    }
    let same = |got: &str| got.trim().eq_ignore_ascii_case(fname.trim());
    let mut shown = String::new();
    let mut verified = false;
    let mut ok = false;
    for _ in 0..2 {
        box_text(&fname, false)?;
        std::thread::sleep(Duration::from_millis(300));
        match uia.focused_text() {
            Some(got) if same(&got) => {
                verified = true;
                ok = true;
                break;
            }
            Some(got) => shown = got,
            None => {
                // The box cannot be read back. Go on, but the "replace?" check below and the
                // file check on disk still catch a wrong name, and nothing is replaced unasked.
                ok = true;
                break;
            }
        }
    }
    if !ok {
        crate::live::note(&format!("save_as: the File name box shows \"{}\", not {fname}. Not pressing Save", short(&shown, 80)));
        return Err(format!(
            "the File name box shows \"{}\" instead of {fname}, so I did NOT press Save (it would save under the wrong name). Do not call save_as again. Click the File name box yourself, or tell the person",
            short(&shown, 80)
        ));
    }
    crate::live::note(&format!("save_as: folder {dir}, name {fname}, read back: {}", if verified { "yes" } else { "not readable" }));
    std::thread::sleep(Duration::from_millis(200));
    // 3. Save.
    let save_btn = snap.nodes.iter().position(|n| n.role == "Button" && n.name.trim().eq_ignore_ascii_case("save"));
    let pressed = save_btn.map(|i| snap.invoke(i).unwrap_or(false)).unwrap_or(false);
    if !pressed {
        let _g = input::INPUT_LOCK.lock();
        ensure_front(win)?;
        input::press_keys("enter")?;
    }
    // 4. Wait for the file, answering a "replace it?" question with the person's choice.
    let mut asked = false;
    for _ in 0..40 {
        if shared.cancelled(run_id) {
            return Err("stopped".into());
        }
        std::thread::sleep(Duration::from_millis(200));
        let now = modified(&path);
        let fresh = now.is_some() && now != before;
        let open_dialog = input::dialog_of(win.hwnd);
        if fresh && open_dialog.is_none() {
            let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            crate::live::note(&format!("save_as: saved {path} ({bytes} bytes)"));
            return Ok(format!(
                "saved the file: checked on disk, {path} now exists ({bytes} bytes). Saving is DONE, do not save again"
            ));
        }
        if let Some(q) = open_dialog.filter(|q| q.hwnd != d.hwnd) {
            if asked {
                continue;
            }
            // A second box over the Save as box: Windows asking whether to replace the file.
            let qs = uia.snapshot(q.hwnd)?;
            let yes = qs.nodes.iter().position(|n| n.role == "Button" && n.name.trim().eq_ignore_ascii_case("yes"));
            let no = qs.nodes.iter().position(|n| n.role == "Button" && n.name.trim().eq_ignore_ascii_case("no"));
            if yes.is_none() {
                continue;
            }
            let file = std::path::Path::new(&path).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or(path.clone());
            // The question must be about OUR file. If it names another one, the name box was not
            // what we set: answer No and stop, never replace something else.
            if !qs.text.trim().is_empty() && !qs.text.to_lowercase().contains(&file.to_lowercase()) {
                let done = no.map(|i| qs.invoke(i).unwrap_or(false)).unwrap_or(false);
                if !done {
                    let _g = input::INPUT_LOCK.lock();
                    input::press_keys("alt+n")?;
                }
                std::thread::sleep(Duration::from_millis(300));
                if let Some(sd) = input::dialog_of(win.hwnd) {
                    let _g = input::INPUT_LOCK.lock();
                    if input::bring_to_front(sd.hwnd) {
                        let _ = input::press_keys("esc");
                    }
                }
                crate::live::note(&format!(
                    "save_as: Windows asked about a different file than {file}; said No. Box text: \"{}\"",
                    short(&qs.text.replace(['\r', '\n'], " "), 240)
                ));
                return Err(format!(
                    "Windows asked about replacing a DIFFERENT file than {file}, so the Save as box was not set to {path}. I said No and closed it; nothing was replaced. Do not call save_as again"
                ));
            }
            asked = true;
            let replace = crate::hover::approve(app, shared, run_id, format!("{file} already exists. Replace it?"));
            ui::pill(app, "agents", "", 0);
            let pick = if replace { yes } else { no };
            let done = pick.map(|i| qs.invoke(i).unwrap_or(false)).unwrap_or(false);
            if !done {
                let _g = input::INPUT_LOCK.lock();
                input::press_keys(if replace { "alt+y" } else { "alt+n" })?;
            }
            if !replace {
                std::thread::sleep(Duration::from_millis(300));
                if let Some(sd) = input::dialog_of(win.hwnd) {
                    let _g = input::INPUT_LOCK.lock();
                    if input::bring_to_front(sd.hwnd) {
                        let _ = input::press_keys("esc");
                    }
                }
                return Err(format!("the person chose not to replace {file}, so nothing was saved"));
            }
        }
    }
    let what = input::dialog_of(win.hwnd).map(|q| format!(" A box is still open: \"{}\".", short(&q.title, 50))).unwrap_or_default();
    Err(format!("pressed Save, but {path} did not appear on disk within 8 seconds.{what}"))
}

/// %NAME% replaced by that environment variable, when it is set.
fn expand_vars(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%') {
            Some(j) if j > 0 && after[..j].chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => {
                match std::env::var(&after[..j]) {
                    Ok(v) => out.push_str(&v),
                    Err(_) => out.push_str(&rest[i..i + j + 2]),
                }
                rest = &after[j + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn open(target: &str) -> Result<(), String> {
    // A web address goes straight to the default browser, checked first, with no shell involved
    // (so search links with & and % in them work).
    if crate::web::is_web_address(target) {
        return crate::web::open_url(target.trim());
    }
    // %USERNAME%, %USERPROFILE% and the like become the real folders first ("C:\\Users\\%USERNAME%\\Downloads"
    // used to be refused outright).
    let expanded = expand_vars(target);
    let target = expanded.as_str();
    // The target comes from an AI model, so it never gets to chain commands.
    if target.chars().any(|c| "&|<>^%\"`\r\n".contains(c)) {
        return Err(format!("won't open \"{target}\""));
    }
    // A plain name ("CapCut", "Premiere Pro") is looked up among the apps installed on this PC,
    // so every app works, even ones Windows can't find by name. Links, file paths and file
    // names go straight to Windows.
    let plain = !target.trim().is_empty() && !target.contains(|c: char| ".\\/:".contains(c));
    if plain {
        if let Some(app) = crate::apps::find(target) {
            return crate::apps::launch(&app);
        }
    }
    // Opened the way the Run box does: Windows' own ShellExecute, called directly. Never through
    // cmd (on Windows 11 that pops up a Windows Terminal window) and never through rundll32 or a
    // script (antivirus software flags those). "explorer.exe shell:Downloads" style targets keep their argument.
    let t = target.trim();
    let (file, args) = match t.split_once(' ') {
        Some((f, a)) if f.to_lowercase().ends_with(".exe") => (f, a.trim()),
        _ => (t, ""),
    };
    crate::shell::open(file, args).map_err(|e| format!("couldn't open {target}: {e}"))
}

#[allow(clippy::too_many_arguments)]
fn agent(
    app: &AppHandle,
    shared: &Arc<Shared>,
    run_id: u64,
    id: usize,
    name: &str,
    color: &str,
    spec: &AgentSpec,
    job_uid: &str,
    idx: usize,
) -> Result<AgentOut, String> {
    let run_uid = run_uid_of(job_uid, idx);
    let mut history: Vec<String> = Vec::new();
    let mut at_step: usize = 0;
    let mut checklist: Vec<(String, bool)> = Vec::new();
    log_tasks(shared, job_uid, &run_uid, name, &spec.goal, spec.depends_on.as_deref(), "active", "", &[]);
    if let Some(q) = spec.lookup.as_deref() {
        let how = match spec.looked_up.as_deref() {
            Some("web") => "found the steps on the web",
            Some("saved") => "used the steps saved from an earlier search",
            _ => "found nothing it could use",
        };
        crate::live::note(&format!("{name}: looked up \"{}\" before starting: {how}", short(q, 100)));
    }
    // Research for a write-up, done on the server (a web search and the top pages read side by side):
    // seconds instead of a minute of clicking through pages. The browser is used if it fails.
    if spec.server {
        if let Some(topic) = research_topic(spec) {
            let mode = spec.mode.clone().unwrap_or_else(|| "standard".into());
            ui::pill(app, "agents", format!("Researching {}", short(&topic, 50)), 0);
            crate::live::note(&format!("{name}: researching on the server: {topic}"));
            match brain::server_research(&shared.cfg, &topic, &mode) {
                Ok(s) if !s.text.trim().is_empty() => {
                    crate::live::note(&format!("{name}: research written on the server ({} characters)", s.text.len()));
                    log_tasks(shared, job_uid, &run_uid, name, &spec.goal, spec.depends_on.as_deref(), "done", "", &[]);
                    return Ok(AgentOut { said: format!("Researched {}.", short(&topic, 60)), doc: Some(s.text) });
                }
                Ok(_) => crate::live::note(&format!("{name}: the server found nothing to write, using the browser")),
                Err(e) => crate::live::note(&format!("{name}: server research failed ({}), using the browser", short(&e, 120))),
            }
        }
    }
    // Native apps go through agent-desktop first (controls by reference, not by pixel). If it
    // can't handle this app, the older screenshot and click loop takes over, history kept.
    let first = if crate::webdrv::wants(spec) {
        Some(crate::webdrv::run(app, shared, run_id, id, name, color, spec, &mut history, &mut at_step))
    } else if crate::desk::wants(spec) {
        Some(crate::desk::run(app, shared, run_id, id, name, color, spec, &mut history, &mut at_step))
    } else {
        None
    };
    let r = match first {
        Some(Err(e)) if e.starts_with(crate::desk::FALLBACK) => {
            let why = e.trim_start_matches(crate::desk::FALLBACK).trim().to_string();
            crate::live::note(&format!("{name}: handed over to the screenshot method: {why}"));
            history.push(format!("(Switched to working from the screen: {why}. Carry on from what is on screen now; do not redo finished steps.)"));
            agent_inner(app, shared, run_id, id, name, color, spec, job_uid, &run_uid, &mut history, &mut at_step, &mut checklist)
        }
        Some(other) => other,
        None => agent_inner(app, shared, run_id, id, name, color, spec, job_uid, &run_uid, &mut history, &mut at_step, &mut checklist),
    };
    // Every run is saved to the memory database (when the server has one), so later jobs can see what
    // was tried and what happened. Esc counts too: it is saved as a failure at the step it was on, and
    // the person's next sentence, if it explains what went wrong, is attached to it.
    let (ok, status, outcome) = match &r {
        Ok(out) => {
            let mut o = out.said.clone();
            if let Some(d) = &out.doc {
                o.push_str(&format!(" (wrote a summary of {} characters)", d.chars().count()));
            }
            (true, "done", o)
        }
        Err(e) if e == "stopped" => {
            let last = history.last().map(|l| short(l, 200)).unwrap_or_else(|| "starting".into());
            (false, "stopped", format!("stopped by the person (Esc) at step {at_step} while: {last}"))
        }
        Err(e) => (false, "failed", e.clone()),
    };
    log_tasks(
        shared, job_uid, &run_uid, name, &spec.goal, spec.depends_on.as_deref(),
        if ok { "done" } else { "failed" }, &outcome, &checklist,
    );
    crate::brain::remember(
        &shared.cfg,
        serde_json::json!({
            "agent": name,
            "window": spec.window,
            "goal": spec.goal,
            "ok": ok,
            "status": status,
            "outcome": outcome,
            "steps": history,
            "job_uid": job_uid,
            "run_uid": run_uid,
            "failed_step": if ok { serde_json::Value::Null } else { serde_json::Value::from(at_step) },
            "mode": spec.mode,
            "app": spec.window,
            "playbook_ids": spec.playbook_ids,
        }),
    );
    r
}

/// How long a research run may go and how many sources it reads.
struct Budget {
    /// Most steps (None: no fixed limit, the deadline and the notes decide).
    steps: Option<usize>,
    min_sources: usize,
    target_sources: usize,
    deadline: Option<std::time::Instant>,
}

/// "RESEARCH: best budget phones" -> Some("best budget phones"). A mode set by the planner also
/// makes it research.
fn research_topic(spec: &AgentSpec) -> Option<String> {
    let g = spec.goal.trim();
    if let Some(head) = g.get(..9) {
        if head.eq_ignore_ascii_case("research:") {
            let t = g[9..].trim();
            return Some(t.split("{{").next().unwrap_or(t).trim().to_string());
        }
    }
    spec.mode.as_ref().filter(|m| !m.trim().is_empty()).map(|_| g.to_string())
}

/// The web address in the browser's address bar (with https:// added when the browser hides it).
fn address_bar(snap: &crate::uia::Snapshot) -> Option<String> {
    let i = snap.nodes.iter().position(|n| {
        let nm = n.name.to_lowercase();
        (n.role == "Edit" || n.role == "ComboBox") && (nm.contains("address") || nm.contains("search or enter") || nm.contains("enter address"))
    })?;
    let v = snap.value_of(i)?.trim().to_string();
    if v.is_empty() || v.contains(' ') {
        return None;
    }
    if v.starts_with("http://") || v.starts_with("https://") {
        Some(v)
    } else if v.contains('.') && !v.contains("://") {
        Some(format!("https://{v}"))
    } else {
        None
    }
}

/// The text already in a document window (Notepad and the like), for the top of the controls list.
fn doc_text(uia: &crate::uia::Uia, win: &input::WinInfo) -> String {
    if input::is_browser_title(&win.title) {
        return String::new();
    }
    match uia.document_text(win.hwnd) {
        None => String::new(),
        Some(t) => {
            let t = t.replace("\r\n", "\n");
            let n = t.chars().count();
            if t.trim().is_empty() {
                "DOCUMENT TEXT NOW: (empty)\n".into()
            } else {
                let head: String = t.chars().take(1200).collect();
                format!("DOCUMENT TEXT NOW (first {} of {n} characters):\n{head}\n(end of document text)\n", head.chars().count())
            }
        }
    }
}

/// Writes the research up once enough has been read.
fn finish_research(shared: &Shared, name: &str, topic: &str, mode: &str, sources: &[brain::Source]) -> Result<AgentOut, String> {
    if sources.is_empty() {
        return Err(format!("I couldn't read any sources about {topic}"));
    }
    crate::live::note(&format!("{name}: writing up {} sources about {topic}", sources.len()));
    let sum = brain::synthesize(&shared.cfg, topic, mode, sources)?;
    if sum.text.trim().is_empty() {
        return Err(format!("the notes about {topic} came back empty"));
    }
    Ok(AgentOut {
        said: format!("Read {} sources about {}.", sources.len(), short_topic(&topic)),
        doc: Some(sum.text),
    })
}

/// Steps from a how-to lookup, as one history line.
pub(crate) fn howto_line(h: &brain::HowTo) -> String {
    let steps: Vec<String> = h.steps.iter().enumerate().map(|(i, s)| format!("{}. {}", i + 1, short(s, 160))).collect();
    let mut l = format!("HOW-TO (looked up quietly, use it): {}", steps.join(" "));
    if !h.tips.is_empty() {
        l.push_str(&format!(" Tips: {}", h.tips.iter().map(|t| short(t, 120)).collect::<Vec<_>>().join("; ")));
    }
    l
}

#[allow(clippy::too_many_arguments)]
fn agent_inner(
    app: &AppHandle,
    shared: &Arc<Shared>,
    run_id: u64,
    id: usize,
    name: &str,
    color: &str,
    spec: &AgentSpec,
    job_uid: &str,
    run_uid: &str,
    history: &mut Vec<String>,
    at_step: &mut usize,
    checklist: &mut Vec<(String, bool)>,
) -> Result<AgentOut, String> {
    AGENT.with(|a| *a.borrow_mut() = (name.to_string(), spec.goal.clone()));
    let uia = crate::uia::Uia::new()?;
    let mut win = find_or_launch(spec, run_id, shared)?;
    let mut _working = WorkingIn::new(win.hwnd);
    crate::learn::give(shared, &win, history);
    if let Some(t) = app_tips(&win.title) {
        if !history.iter().any(|h| h.starts_with(APP_TIPS_MARK)) {
            history.push(t);
        }
    }
    crate::replay::app(&win.title);
    let cfg = &shared.cfg;
    brain::log(
        cfg,
        "app",
        serde_json::json!({ "name": win.title, "window": win.title, "kind": if input::is_browser_title(&win.title) { "browser" } else { "native" } }),
        8,
    );
    // Research: read sources one by one, keep notes apart from the step history, write up at the end.
    let topic = research_topic(spec);
    let mode: String = spec
        .mode
        .clone()
        .filter(|m| matches!(m.as_str(), "quick" | "standard" | "deep"))
        .unwrap_or_else(|| "standard".into());
    let unlimited = shared.cfg.unlimited;
    let budget = match (&topic, mode.as_str()) {
        (Some(_), "quick") => Budget { steps: Some(40), min_sources: 3, target_sources: 3, deadline: None },
        (Some(_), "deep") => Budget {
            steps: None,
            min_sources: 15,
            target_sources: 20,
            deadline: Some(std::time::Instant::now() + Duration::from_secs(15 * 60)),
        },
        (Some(_), _) => Budget { steps: Some(100), min_sources: 6, target_sources: 8, deadline: None },
        (None, _) => Budget { steps: if unlimited { None } else { Some(MAX_STEPS) }, min_sources: 0, target_sources: 0, deadline: None },
    };
    let mut sources: Vec<brain::Source> = Vec::new();
    let mut low_streak = 0usize;
    if let Some(t) = &topic {
        sources = brain::resume_notes(cfg, t);
        if !sources.is_empty() {
            let titles: Vec<String> = sources.iter().map(|s| short(if s.title.is_empty() { &s.url } else { &s.title }, 50)).collect();
            history.push(format!(
                "Carrying on from earlier research on this topic: {} sources already read ({}). Do not read them again.",
                sources.len(),
                titles.join("; ")
            ));
        }
    }
    let attached_preview: Option<String> = spec.attached.as_ref().map(|t| t.chars().take(600).collect());
    let mut lookups = 0usize;
    let mut auto_lookup_done = false;
    // What the screen looked like after the last step, so the next step can be told whether the last
    // one actually changed anything (the AI could not tell that a new tab had opened, and kept going).
    let mut last_fp: u64 = 0;
    let mut last_text = String::new();
    let mut last_title = win.title.clone();
    // Pages (window titles) seen so far, and how many screens of the current page were read, so the
    // agent browses like a person: reads one screen at a time and does not revisit or scroll forever.
    let mut visited: Vec<String> = vec![win.title.clone()];
    let mut scrolls_here: u32 = 0;
    let mut pending_effect = false;
    // Set when the last move was meant to finish the job: checked against the next look.
    let mut finish_after: Option<String> = None;
    // Decision 2's look at the screen before saying done: once per agent (see decide.rs).
    let mut d2_checked = false;
    // Notices going round in circles and says so in the next step's history (see guard.rs), and the
    // coarse picture of the last screenshot, so a click that changed only the picture (a canvas, a
    // custom-drawn screen) is still seen to have done something.
    let mut guard = crate::guard::Guard::new();
    let mut last_grid: Option<Vec<u8>> = None;
    let mut last_kind = String::new();
    let mut recent: Vec<String> = Vec::new();
    let mut look_next = false;
    // The last move clicked a bare point on the screenshot (not a control from the list).
    let mut last_point_click = false;
    let mut last_nodes = usize::MAX;
    // How much the last screenshot was shrunk, so clicks on it land on the real screen.
    let mut shot_map = Shot::NONE;
    // The last labelled click, so the same button is not clicked again straight after it worked
    // (a second "Compose" opens a second draft).
    let mut last_click: Option<(String, usize)> = None;
    let mut click_warned = false;
    // The same move made again and again with nothing changing on screen: after three it is refused
    // and the agent must try something else; after six the agent is stopped, even in unlimited mode.
    let mut stuck_move = String::new();
    let mut stuck_at: Option<(i32, i32)> = None;
    let mut stuck_n: usize = 0;
    let mut cycle = crate::tools::Cycle::default();
    // Questions to the person in a row (looking and waiting between them don't count), and the last
    // answer. The third question in a row is not shown: the answer already given stands. The sixth
    // stops the agent, in unlimited mode too.
    let mut asks_in_row: usize = 0;
    let mut last_ask: Option<(String, Option<bool>)> = None;
    // Steps in a row that only waited or looked. Waiting on the screen is no signal (the overlay
    // said "3 agents working" long after the others had finished): after 8 the agent is told to
    // work from what it has, after 20 it is stopped.
    let mut idle_in_row: usize = 0;
    // Look actions in a row (this one included once counted), so canvas apps don't look in circles.
    let mut looks_in_row: usize = 0;
    // Whether the last move that ran changed the screen. Kept across skipped and refused moves (they
    // run nothing, so they say nothing about the screen), so the count is not reset by them.
    let mut last_move_changed = true;
    // Clicks aimed at the bottom edge of the window with nothing there (see edge_dead_spot).
    let mut edge_hits: u32 = 0;
    // Long texts already typed or pasted in this window, so a summary is never put in twice.
    let mut typed_big: Vec<String> = Vec::new();

    let show_window = |win: &input::WinInfo, status: &str| {
        let (x, y) = ui::to_overlay(app, win.x, win.y);
        let (x2, y2) = ui::to_overlay(app, win.x + win.w, win.y + win.h);
        ui::agent_window(
            app,
            AgentWindow {
                id,
                name: name.to_string(),
                color: color.to_string(),
                app: win.title.chars().take(40).collect(),
                x,
                y,
                w: x2 - x,
                h: y2 - y,
                status: status.to_string(),
            },
        );
    };
    let show_cursor = |px: i32, py: i32, label: &str| {
        let (x, y) = ui::to_overlay(app, px, py);
        ui::agent_cursor(
            app,
            AgentCursor {
                id,
                name: name.to_string(),
                color: color.to_string(),
                x,
                y,
                label: label.to_string(),
            },
        );
    };

    // Start the cursor in the middle of its window.
    show_window(&win, "working");
    show_cursor(win.x + win.w / 2, win.y + win.h / 2, "reading");

    let mut last_sig = String::new();
    // Normally an agent gets MAX_STEPS tries. In unlimited test mode it has no limit: it runs until it
    // is done, fails, or the person presses Esc. Research has its own budget (see Budget).
    let mut steps_done: usize = 0;
    // A first move the planner already chose (a shortcut, typing into the box that has the focus):
    // done with no extra AI call. Only moves that need no control from the list are taken.
    let mut first_move = spec.first.clone().filter(crate::brain::first_ok);
    loop {
        let step_no = steps_done;
        steps_done += 1;
        *at_step = steps_done;
        if budget.steps.map_or(false, |cap| step_no >= cap) {
            break;
        }
        if shared.cancelled(run_id) {
            show_window(&win, "failed");
            return Err("stopped".into());
        }
        // Research ends when enough sources are read, time is up, or new pages add nothing new.
        if let Some(t) = &topic {
            let enough = sources.len() >= budget.target_sources;
            let late = budget.deadline.map_or(false, |d| std::time::Instant::now() >= d);
            let saturated = mode == "deep" && sources.len() >= 8 && low_streak >= 3;
            let last_steps = budget.steps.map_or(false, |cap| cap.saturating_sub(step_no) <= 2) && !sources.is_empty();
            if enough || late || saturated || last_steps {
                show_window(&win, "done");
                crate::live::note(&format!(
                    "{name}: research finished ({} sources{}{}{})",
                    sources.len(),
                    if late { ", time is up" } else { "" },
                    if saturated { ", new pages add little" } else { "" },
                    if last_steps { ", out of steps" } else { "" }
                ));
                return finish_research(shared, name, t, &mode, &sources);
            }
        }
        if let Some(w) = input::info(win.hwnd) {
            win = w;
        }
        // The window may have been a popup or notice that has closed since, or a small window of the
        // app standing in for its main window: move to the app's main window.
        if let Some(better) = main_window_instead(&win, &spec.window) {
            crate::live::note(&format!(
                "{name}: moved to the main \"{}\" window ({}x{}) from a small one ({}x{})",
                short(&better.title, 40),
                better.w,
                better.h,
                win.w,
                win.h
            ));
            history.push(format!(
                "(Now working in the main \"{}\" window; the small window before was only a notice or popup. Its screenshot positions are new.)",
                short(&better.title, 40)
            ));
            _working = WorkingIn::new(better.hwnd);
            win = better;
        }
        // Only one agent works from the screen at a time: this step (window to the front, look, ask,
        // act) is its turn. The turn ends with the step, wherever the step ends.
        let mut _turn = match screen_turn(shared, run_id) {
            Ok(t) => t,
            Err(e) => {
                show_window(&win, "failed");
                return Err(e);
            }
        };
        // A system dialog, notification or another app's popup that came up over the app is closed
        // safely before the step, or the agent stops and says what it says.
        let popup = {
            let _g = input::INPUT_LOCK.lock();
            clear_popup(&win, None)
        };
        if let Err(e) = popup {
            show_window(&win, "failed");
            return Err(e);
        }
        show_window(&win, "working");
        // A video editor is worked from its screenshot alone, so it has to be in front when the
        // picture is taken (CapCut sat behind Chrome and the agent only saw the Chrome page).
        if is_video_editor(&win.title.to_lowercase()) && input::foreground() != win.hwnd {
            let _g = input::INPUT_LOCK.lock();
            let _ = ensure_front(&win);
        }
        // Reading the controls and taking the screenshot happen side by side, not one after the other.
        // (A model that can't see pictures gets none: taking and uploading one would be wasted time.)
        // With a model that can see, every step in a normal app comes with a screenshot: canvases,
        // timelines and custom-drawn screens (Paint, video editors) are not in the controls list at
        // all. Browsers are read well from the page itself, so they get one on the first step, when
        // the agent asks to look, or when the page reading came back thin.
        let browser = input::is_browser_title(&win.title);
        // A dialog of the app (Save as, a "replace?" question) is read first, so its controls show.
        let dialog = input::dialog_of(win.hwnd);
        // Apps drawn on a canvas (Paint, editors) always need the picture; a normal app whose controls
        // list was rich last time doesn't, unless the agent asks to look or clicked a bare point.
        let canvas = {
            let t = win.title.to_lowercase();
            ["paint", "photoshop", "illustrator", "canva", "figma", "game"].iter().any(|c| t.contains(c)) || is_video_editor(&t)
        };
        let rich = last_nodes >= 60 && !canvas && !last_point_click;
        // With "Include window images" on, a screenshot comes with every step that may need one. With
        // it off, only when the labels aren't enough to act: the AI asked to look, the window gave
        // almost no labels, or it is drawn by hand (a canvas such as Paint).
        let needed = look_next || canvas || last_point_click || (step_no > 0 && last_nodes < 15);
        // Routine pictures only on the first step and when the controls list is thin. Apps drawn on a
        // canvas still get one every step (needed), and the AI can always ask to look.
        let routine = crate::hover::pixels() && (step_no == 0 || last_nodes < 40);
        let _ = (browser, rich);
        let want_shot = brain::server_vision() && (needed || routine);
        let (snap, shot_result) = std::thread::scope(|sc| {
            // The display the agent's window is on, so clicks are right on a second monitor too.
            let centre = (win.x + win.w / 2, win.y + win.h / 2);
            let shot_job = want_shot.then(|| sc.spawn(move || crate::screen::capture_grid(Some(centre))));
            let snap = uia.snapshot_with(win.hwnd, dialog.as_ref().map(|d| (d.hwnd, d.title.as_str())));
            let shot = shot_job.and_then(|j| j.join().ok());
            (snap, shot)
        });
        let snap = snap?;
        last_nodes = snap.nodes.len();
        let page_url = if input::is_browser_title(&win.title) { address_bar(&snap) } else { None };
        let fp = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            snap.text.hash(&mut h);
            h.finish()
        };
        let mut cur_grid: Option<Vec<u8>> = None;
        let shot = match shot_result {
            Some(Ok((b64, scale, origin, grid))) => {
                shot_map = Shot { scale, ox: origin.0, oy: origin.1 };
                cur_grid = Some(grid);
                Some(b64)
            }
            _ => {
                // No picture this step: any x,y the AI gives are real screen pixels, read from the
                // controls list, so they must not be stretched by an old screenshot's scale.
                shot_map = Shot::view(win.x + win.w / 2, win.y + win.h / 2);
                None
            }
        };
        // The screen as one number (its window title and controls), for spotting a return to a screen
        // already seen.
        let screen_key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            fp.hash(&mut h);
            input::info(win.hwnd).map(|w| w.title).unwrap_or_default().hash(&mut h);
            h.finish()
        };
        // How much the picture changed since the last step, when both steps had a screenshot.
        let pix: Option<usize> = match (&last_grid, &cur_grid) {
            (Some(a), Some(b)) => Some(crate::screen::cells_changed(a, b)),
            _ => None,
        };
        let mut guard_changed = true;
        if pending_effect {
            // What actually changed, so the agent knows whether the click did anything: the window
            // title, another window coming to the front, and which controls appeared or went away.
            let evidence = what_changed(&last_text, &snap.text, &last_title, win.hwnd);
            if let Some(last) = history.last_mut() {
                let took = last.contains("(selected") || last.contains("(on");
                let controls_changed = fp != last_fp || !evidence.is_empty();
                // A few cells move when the pointer or a label moves; more than that is a real change.
                let picture_changed = pix.map_or(false, |n| n >= PIX_CHANGED);
                let changed = controls_changed || picture_changed;
                if let Some(n) = pix {
                    crate::live::note(&format!("{name}: picture check: {n} of {} areas changed", crate::screen::GRID_W * crate::screen::GRID_H));
                }
                if took {
                    last.push_str(" (the control now reports it is selected or on, so it worked: move on to the next thing)");
                } else if controls_changed {
                    last.push_str(" (the screen changed after this, so it worked)");
                } else if picture_changed {
                    last.push_str(&format!(
                        " (no controls changed, but the screenshot is clearly different in {} of {} areas, so the click did something on screen, probably in a canvas or custom-drawn area. Look at the screenshot to see what)",
                        pix.unwrap_or(0),
                        crate::screen::GRID_W * crate::screen::GRID_H
                    ));
                } else {
                    last.push_str(" (nothing changed on screen after this: same window title, no other window, same controls");
                    if pix.is_some() {
                        last.push_str(", and the screenshot looks the same too");
                    }
                    if canvas {
                        last.push_str(". Either it picked an option that shows no change, or the click missed. The screenshot that comes with this step is new: check it before clicking anything else (no look action needed, this app sends one every step). Do NOT go and click other tabs or links hoping for a change)");
                    } else {
                        last.push_str(". Either it picked an option that shows no change, or the click missed. Use a look action to check the screenshot before clicking anything else. Do NOT go and click other tabs or links hoping for a change)");
                    }
                }
                guard_changed = changed;
                if !evidence.is_empty() {
                    last.push_str(&format!(" [after the click: {evidence}]"));
                }
                // A new page: say where we have been, and warn when it is one already visited.
                let title_now = input::info(win.hwnd).map(|w| w.title).unwrap_or_default();
                if !title_now.is_empty() && title_now != last_title {
                    let seen_before = visited.contains(&title_now);
                    visited.push(title_now);
                    if visited.len() > 12 {
                        visited.remove(0);
                    }
                    let trail: Vec<String> = visited.iter().rev().take(5).rev().map(|t| short(t, 40)).collect();
                    last.push_str(&format!(" [pages so far: {}]", trail.join(" > ")));
                    if seen_before {
                        last.push_str(" (you are back on a page you already visited: do not open it again, try something new)");
                    }
                    scrolls_here = 0;
                }
            }
        }
        if pending_effect {
            last_move_changed = guard_changed;
            guard.after(&last_kind, screen_key, guard_changed);
        } else {
            guard.seen(screen_key);
        }
        // The last move was meant to finish the job: if the screen changed (or there is no way to
        // tell), it is done, with no extra call to the AI just to say so.
        if let Some(fin) = finish_after.take() {
            if guard_changed {
                if let Some(note) = crate::decide::not_finished(shared, &spec.goal, &fin, &mut d2_checked) {
                    history.push(note);
                } else {
                    show_window(&win, "done");
                    show_cursor(win.x + win.w - 60, win.y + 50, "done");
                    crate::live::note(&format!("{name}: finished with its last move: {}", short(&fin, 120)));
                    crate::metrics::write("step", serde_json::json!({ "agent": name, "driver": "screen", "action": "finish_local" }));
                    return Ok(AgentOut { said: fin, doc: None });
                }
            } else {
                history.push("The last move was meant to finish the job, but nothing changed on screen: check and carry on.".into());
            }
        }
        if let Some(w) = guard.take() {
            crate::live::note(&format!("{name}: watch out: {w}"));
            if let Some(l) = history.last_mut() {
                l.push_str(&format!(" [watch out: {w}]"));
            }
            // Stuck: once per run, look up quietly how a person does this in this app.
            let wl = w.to_lowercase();
            if !auto_lookup_done && topic.is_none() && (wl.contains("stuck") || wl.contains("loop") || wl.contains("not working")) {
                auto_lookup_done = true;
                lookups += 1;
                if let Ok(h) = brain::lookup(cfg, &spec.window, &win.title, &spec.goal, &spec.goal) {
                    if h.found && !h.steps.is_empty() {
                        crate::live::note(&format!("{name}: looked up how to do it ({} steps)", h.steps.len()));
                        history.push(howto_line(&h));
                    }
                }
            }
        }
        last_fp = fp;
        // Only two steps that both had a screenshot are compared.
        last_grid = cur_grid;
        last_text = snap.text.clone();
        last_title = input::info(win.hwnd).map(|w| w.title).unwrap_or_else(|| last_title.clone());
        pending_effect = false;
        look_next = false;
        let research_status = topic.as_ref().map(|t| {
            let read: Vec<String> = sources.iter().rev().take(12).map(|s| short(&s.url, 80)).collect();
            let mut st = format!(
                "Researching \"{t}\" ({mode}). Sources read: {} (aim for {}, at least {}).",
                sources.len(),
                budget.target_sources,
                budget.min_sources
            );
            if !read.is_empty() {
                st.push_str(&format!(" Already read, do not open again: {}.", read.join(", ")));
            }
            if let Some(d) = budget.deadline {
                let left = d.saturating_duration_since(std::time::Instant::now()).as_secs() / 60;
                st.push_str(&format!(" About {left} minutes left."));
            }
            if let Some(u) = &page_url {
                st.push_str(&format!(" This page: {}.", short(u, 120)));
            }
            st
        });
        let checklist_text = (!checklist.is_empty()).then(|| {
            checklist
                .iter()
                .enumerate()
                .map(|(k, (t, d))| format!("{}. [{}] {}", k + 1, if *d { "x" } else { " " }, t))
                .collect::<Vec<_>>()
                .join("\n")
        });
        let read_shot = if topic.is_some() { shot.clone() } else { None };
        let steps_left = match budget.steps {
            Some(cap) => cap.saturating_sub(step_no),
            None => 99,
        };
        let t_ask = std::time::Instant::now();
        // While this agent waits for the AI (one to three seconds) another agent waiting for the screen
        // takes its turn, unless it works in this same window. The turn is taken back before acting.
        let lent = first_move.is_none() && _turn.is_some() && turn_can_lend(win.hwnd);
        if lent {
            _turn = None;
        }
        let mut action = match first_move.take() {
            Some(a) => {
                crate::live::note(&format!("{name}: first move from the plan ({}), no extra AI call", a.kind));
                a
            }
            None => brain::step(
                cfg,
                &brain::StepRequest {
                    agent: name,
                    goal: &spec.goal,
                    window_title: &win.title,
                    ui_tree: &format!("{}{}{}", pc_facts(&win, dialog.as_ref()), doc_text(&uia, &win), view_text(&snap.text, shot_map)),
                    history: &history,
                    screenshot_jpeg_b64: shot,
                    steps_left,
                    mode: topic.as_ref().map(|_| mode.as_str()),
                    research: research_status,
                    guide: spec.guide.as_deref(),
                    checklist: checklist_text,
                    attached: attached_preview.as_deref(),
                    driver: None,
                    secrets: None,
                },
            )?,
        };
        if lent {
            _turn = match screen_turn(shared, run_id) {
                Ok(t) => t,
                Err(e) => {
                    show_window(&win, "failed");
                    return Err(e);
                }
            };
            if let Some(w) = input::info(win.hwnd) {
                win = w;
            }
        }
        last_point_click = action.id.is_none() && action.x.is_some() && action.y.is_some();
        {
            // The older screen loop: only the time spent asking is recorded here.
            let ask_ms = crate::metrics::ms(t_ask);
            crate::metrics::write(
                "step",
                serde_json::json!({
                    "agent": name, "driver": "screen", "step": step_no + 1, "action": action.kind,
                    "ask_ms": ask_ms, "model_ms": action.model_ms,
                    "net_ms": action.model_ms.map(|m| ask_ms.saturating_sub(m)),
                    "then": action.then.len(),
                }),
            );
        }
        if shared.cancelled(run_id) {
            return Err("stopped".into());
        }
        // The attached text (the research summary) is typed in full wherever the agent wrote
        // {{ATTACHED}}; the server only ever sees its first lines.
        if let Some(doc) = spec.attached.as_deref() {
            let fill = |t: &mut Option<String>| {
                if let Some(x) = t.as_mut() {
                    if x.contains("{{ATTACHED}}") {
                        *x = x.replace("{{ATTACHED}}", doc);
                    }
                }
            };
            fill(&mut action.text);
            for n in action.then.iter_mut() {
                fill(&mut n.text);
            }
        } else if action.text.as_deref().is_some_and(|t| t.contains("{{ATTACHED}}"))
            || action.then.iter().any(|n| n.text.as_deref().is_some_and(|t| t.contains("{{ATTACHED}}")))
        {
            // No text was handed to this agent: the text to send is the one in Notepad, copied
            // fresh, never the words "{{ATTACHED}}" and never whatever is on the clipboard.
            let fresh = if agent_goal().contains("notepad") {
                let _g = input::INPUT_LOCK.lock();
                recopy_from_notepad(&uia, &win).ok()
            } else {
                None
            };
            match fresh {
                Some(doc) => {
                    let fill = |t: &mut Option<String>| {
                        if let Some(x) = t.as_mut() {
                            *x = x.replace("{{ATTACHED}}", &doc);
                        }
                    };
                    fill(&mut action.text);
                    for n in action.then.iter_mut() {
                        fill(&mut n.text);
                    }
                }
                None => {
                    history.push("FAILED: there is no attached text in this task, so {{ATTACHED}} means nothing here. Copy the text from where it is (select all, copy), then paste it with ctrl+v".into());
                    continue;
                }
            }
        }
        // YouTube sorted by views: the search address does it in one go (sp=CAMSAhAB = videos, most
        // viewed first). The Search filters menu kept getting stuck.
        if wants_most_viewed(&spec.goal) {
            let sort = |t: &mut Option<String>| {
                if let Some(x) = t.as_mut() {
                    if let Some(y) = youtube_by_views(x) {
                        *x = y;
                    }
                }
            };
            sort(&mut action.text);
            for n in action.then.iter_mut() {
                sort(&mut n.text);
            }
            if matches!(action.kind.as_str(), "click" | "invoke" | "double_click")
                && win.title.to_lowercase().contains("youtube")
                && action.label.to_lowercase().contains("filter")
            {
                crate::live::note(&format!("{name}: sent to the sorted search address instead of Search filters"));
                history.push("NOT DONE: do not use Search filters to sort by views. Press ctrl+l and go to youtube.com/results?search_query=THE+SEARCH+WORDS&sp=CAMSAhAB (that address lists videos with the most viewed first), then press enter.".into());
                continue;
            }
        }
        // A note is written from what was found, never with gaps to fill in later.
        let gap = |t: &Option<String>| t.as_deref().is_some_and(has_placeholder);
        if (action.kind == "type" && gap(&action.text)) || action.then.iter().any(|n| n.kind == "type" && gap(&n.text)) {
            crate::live::note(&format!("{name}: refused to write text with placeholders like \"not yet gathered\""));
            history.push("REFUSED: that text has placeholders like \"not yet gathered\", so it was NOT written. Write only facts you have from the ATTACHED TEXT or the screen. If a fact is missing, finish with fail and say which one is missing.".into());
            continue;
        }
        // The person's tabs and unsaved text are never thrown away: no "Don't save" (the button
        // often has no readable name, so the agent's own note is checked too), and no closing tabs
        // or the whole window in Notepad. A new tab is the way to an empty page.
        let in_notepad = win.title.to_lowercase().contains("notepad");
        // Unless the person asked to close it ("close Notepad"): then Alt+F4 is theirs to press.
        let asked_close = {
            let g = spec.goal.to_lowercase();
            ["close", "quit", "exit"].iter().any(|w| g.contains(w))
        };
        let closes = |a: &brain::Action| {
            a.kind == "key"
                && a.keys.as_deref().is_some_and(|k| {
                    let k = k.trim().to_lowercase().replace(' ', "");
                    matches!(k.as_str(), "ctrl+w" | "ctrl+f4" | "alt+f4" | "alt+n")
                })
        };
        if (is_click_kind(action.kind.as_str()) || action.kind == "key") && action.note.as_deref().is_some_and(means_dont_save)
            || (in_notepad && !asked_close && (closes(&action) || action.then.iter().any(|n| closes(n))))
        {
            crate::live::note(&format!("{name}: refused to discard or close the person's tab"));
            history.push("REFUSED: never choose \"Don't save\" and never close the person's tabs or window: their unsaved text would be lost. If a save prompt is open, press Cancel (or Esc). Then press ctrl+n for a new empty tab and write there.".into());
            continue;
        }
        // Calculator works only with figures that were handed to it, written the same way: a figure
        // that is not in the attached text (2,256,000 where the page said 1,099,000) is refused.
        if win.title.to_lowercase().contains("calculator") {
            if let Some(doc) = spec.attached.as_deref() {
                // Figures handed over, the same figures written as "1.2M" or "350K", and any figure
                // already in the goal or this agent's own steps (a result it worked out before).
                let mut known = big_numbers(doc);
                known.extend(scaled_numbers(doc));
                known.extend(big_numbers(&spec.goal));
                known.extend(history.iter().flat_map(|h| big_numbers(h)));
                let typed: Vec<String> = std::iter::once(&action)
                    .chain(action.then.iter())
                    .filter(|a| a.kind == "type")
                    .flat_map(|a| big_numbers(a.text.as_deref().unwrap_or("")))
                    .collect();
                let unknown: Vec<&String> = typed.iter().filter(|n| !known.contains(n)).collect();
                if !unknown.is_empty() {
                    let list: Vec<String> = unknown.iter().map(|n| n.to_string()).collect();
                    crate::live::note(&format!("{name}: refused figures not in the attached text: {}", list.join(", ")));
                    history.push(format!(
                        "REFUSED: {} is not a figure in the ATTACHED TEXT, so nothing was typed. Use the figures exactly as the attached text gives them (figures there: {}). For a price, take the price of ONE unit of the same product from each source; if a source only gives a bundle or several items, finish with fail and say so.",
                        list.join(", "),
                        if known.is_empty() { "none".to_string() } else { known.iter().take(12).cloned().collect::<Vec<_>>().join(", ") }
                    ));
                    continue;
                }
            }
        }
        // The agent's own checklist: set on the first step, ticked off as it goes.
        if checklist.is_empty() && !action.subtasks.is_empty() {
            *checklist = action.subtasks.iter().take(6).map(|t| (short(t, 200), false)).collect();
            log_tasks(shared, job_uid, run_uid, name, &spec.goal, spec.depends_on.as_deref(), "active", "", checklist);
        }
        if let Some(k) = action.subtask_done {
            if let Some(item) = k.checked_sub(1).and_then(|k| checklist.get_mut(k)) {
                if !item.1 {
                    item.1 = true;
                    log_tasks(shared, job_uid, run_uid, name, &spec.goal, spec.depends_on.as_deref(), "active", "", checklist);
                }
            }
        }
        // Research runs without questions: the agent decides which pages to open itself.
        if topic.is_some() && action.kind == "ask" && !action.risky {
            history.push("You did not ask: research runs without questions. Decide yourself and carry on.".into());
            continue;
        }

        let label = if action.label.trim().is_empty() {
            action.kind.clone()
        } else {
            action.label.clone()
        };
        // The same move again with nothing changing on screen since it last ran: the third try is
        // refused, and so is every one after it; the sixth stops the agent, in unlimited mode too.
        // Skipped and refused tries count, and a click at the same spot (within a few pixels) is the
        // same move whatever note the agent attached to it.
        // Moving through a list or form with arrow keys, Tab or Page Down is meant to be repeated.
        let stepping_key = action.kind == "key"
            && action.keys.as_deref().map_or(false, |k| {
                matches!(
                    k.trim().to_lowercase().as_str(),
                    "tab" | "shift+tab" | "down" | "up" | "left" | "right" | "pagedown" | "pageup" | "page_down" | "page_up"
                )
            });
        if action.kind == "ask" {
            asks_in_row += 1;
            let said = match &last_ask {
                Some((q, Some(true))) => format!("YES to \"{q}\""),
                Some((q, Some(false))) => format!("NO to \"{q}\""),
                Some((q, None)) => format!("nothing (no answer) to \"{q}\""),
                None => "nothing yet".to_string(),
            };
            if asks_in_row >= 6 {
                show_window(&win, "failed");
                crate::live::note(&format!(
                    "agent stopped (stuck): asked the person {asks_in_row} times in a row; last answer: {said}; steps: {}",
                    history.iter().rev().take(10).rev().cloned().collect::<Vec<_>>().join(" | ")
                ));
                return Err("it kept asking you the same thing instead of acting on your answer, so I stopped it".into());
            }
            if asks_in_row >= 3 {
                crate::live::note(&format!("{name}: refused question {asks_in_row} in a row (not shown); last answer: {said}"));
                history.push(format!(
                    "REFUSED: you have asked the person {} times in a row and they answered {said}. That answer stands: act on it now (do it after a yes, finish without it after a no). Do NOT ask again: {} more question(s) in a row will stop the task.",
                    asks_in_row - 1,
                    6 - asks_in_row
                ));
                continue;
            }
        } else if !matches!(action.kind.as_str(), "look" | "wait") {
            asks_in_row = 0;
        }
        looks_in_row = if action.kind == "look" { looks_in_row + 1 } else { 0 };
        if matches!(action.kind.as_str(), "look" | "wait") {
            idle_in_row += 1;
            if idle_in_row >= 20 {
                show_window(&win, "failed");
                crate::live::note(&format!("agent stopped (stuck): only waited or looked for {idle_in_row} steps in a row"));
                return Err("it only waited and looked for 20 steps in a row without doing anything, so I stopped it".into());
            }
            if idle_in_row == 8 {
                history.push(format!(
                    "You have only waited or looked for {idle_in_row} steps in a row. Nothing more is coming: the overlay and other windows are not a signal, and everything handed to you is in the ATTACHED TEXT{}. Do the task now with what you have, or finish with fail and say what is missing. 12 more steps of only waiting or looking stop the task.",
                    if spec.attached.is_some() { "" } else { " (there is none in this task)" }
                ));
            }
        } else {
            idle_in_row = 0;
        }
        if !stepping_key && !matches!(action.kind.as_str(), "look" | "wait" | "scroll" | "ask") {
            let point = match (action.id, action.x, action.y) {
                (None, Some(x), Some(y)) => Some((x, y)),
                _ => None,
            };
            let key = if point.is_some() {
                format!("{}|{:?}|{:?}", action.kind, action.keys, action.text)
            } else {
                format!("{}|{:?}|{:?}|{:?}|{}", action.kind, action.id, action.keys, action.text, label.to_lowercase())
            };
            let near = match (point, stuck_at) {
                (Some((x, y)), Some((sx, sy))) => (x - sx).abs() <= 15 && (y - sy).abs() <= 15,
                (None, None) => true,
                _ => false,
            };
            if key == stuck_move && near && !last_move_changed {
                stuck_n += 1;
            } else {
                stuck_move = key;
                stuck_at = point;
                stuck_n = 1;
            }
            let what = match point {
                Some((x, y)) => format!("{} at {x},{y}", action.kind),
                None => match action.id {
                    Some(i) => format!("{} [{i}] \"{label}\"", action.kind),
                    None => format!("{} \"{label}\"", action.kind),
                },
            };
            if stuck_n >= 6 {
                show_window(&win, "failed");
                crate::live::note(&format!(
                    "agent stopped (stuck): tried the same move {stuck_n} times with nothing changing on screen: {what}; steps: {}",
                    history.iter().rev().take(10).rev().cloned().collect::<Vec<_>>().join(" | ")
                ));
                return Err(format!(
                    "it kept trying the same move ({what}) with nothing changing on screen, so I stopped it"
                ));
            }
            if stuck_n >= 3 {
                crate::live::note(&format!(
                    "{name}: refused a repeated move ({what}): try {stuck_n}, nothing changed on screen"
                ));
                history.push(format!(
                    "REFUSED: you tried this exact move ({what}) {stuck_n} times and nothing changed on screen, so it was NOT made. Do something different: look at the screenshot, use another control, scroll, or pick another result or source. Trying it {} more time(s) will stop the task.",
                    6 - stuck_n
                ));
                continue;
            }
            // The same move made again and again from the same screen (it opens, then closes, the same thing).
            if matches!(action.kind.as_str(), "click" | "invoke" | "toggle" | "press" | "double_click") && cycle.repeat(fp, &stuck_move) {
                crate::live::note(&format!("{name}: refused a flip-flop move: {what}"));
                history.push(crate::tools::cycle_note(step_no + 1, &what));
                continue;
            }
        }
        if matches!(action.kind.as_str(), "invoke" | "click") && !action.label.trim().is_empty() {
            let l = action.label.to_lowercase();
            let mut skip = false;
            if let Some((pl, ps)) = &last_click {
                if *pl == l && step_no.saturating_sub(*ps) <= 3 && !click_warned {
                    skip = true;
                }
            }
            if skip {
                click_warned = true;
                history.push(format!(
                    "SKIPPED: you already clicked \"{}\" a moment ago and it worked. Do the next part of the goal instead. If you really need to click it again, repeat the action.",
                    action.label
                ));
                continue;
            }
            click_warned = false;
            last_click = Some((l, step_no));
        }
        // Keep it on task: stop instead of looping, repeating itself or undoing its own work.
        let sig = format!(
            "{}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
            action.kind, action.id, action.text, action.keys, action.x, action.y,
            action.to_id, action.x2, action.y2
        );
        let plain = !matches!(action.kind.as_str(), "look" | "wait" | "scroll");
        // The same move again, even if the control's number shifted (a "+" button that moves each
        // time a tab is added): kind plus keys or label, three times in the last six steps.
        let coarse = format!(
            "{}|{}|{}|{}",
            action.kind,
            action.keys.as_deref().unwrap_or("").to_lowercase(),
            action.text.as_deref().unwrap_or(""),
            label.to_lowercase()
        );
        // Only the fourth identical move in eight steps counts as going in circles. Doing the same
        // kind of thing a few times (typing, clicking next) is normal.
        let again = plain && recent.iter().filter(|c| **c == coarse).count() >= 3;
        guard.chose(&coarse, plain);
        recent.push(coarse);
        if recent.len() > 8 {
            recent.remove(0);
        }
        let repeated = (plain && sig == last_sig) || again;
        last_sig = sig;
        let goal_lc = spec.goal.to_lowercase();
        let self_undo = action.kind == "key"
            && action.keys.as_deref().map_or(false, |k| {
                let k = k.to_lowercase();
                k == "ctrl+z" || k == "ctrl+y"
            })
            && !goal_lc.contains("undo")
            && !goal_lc.contains("redo");
        let hard = action.kind == "save_as" && repeated;
        if unlimited && (repeated || self_undo) && !hard {
            // Test mode: let it carry on, but leave a line so the loop can be read afterwards.
            crate::live::note(&format!(
                "{name}: same step again, not stopping (unlimited mode): {} id {:?} at {:?},{:?} keys {:?} text {:?}",
                action.kind, action.id, action.x, action.y, action.keys, action.text
            ));
        }
        if (repeated || self_undo) && (!unlimited || hard) {
            // It was going in circles. Say so honestly instead of claiming success.
            show_window(&win, "failed");
            // Leave the steps in the log, so the cause can be read next time.
            crate::live::note(&format!(
                "agent stopped ({}): last action {} id {:?} at {:?},{:?} {:?} {:?}; steps: {}",
                if repeated { "repeating" } else { "undo" },
                action.kind,
                action.id,
                action.x,
                action.y,
                action.keys,
                action.text,
                history.iter().rev().take(10).rev().cloned().collect::<Vec<_>>().join(" | ")
            ));
            return Err(if repeated {
                "it started repeating the same step, so I stopped it".into()
            } else {
                "it tried to undo its own work, so I stopped it".into()
            });
        }
        let target = action.id.and_then(|i| snap.nodes.get(i).cloned());
        // In a Save as box, clicking a file in the list copies that file's name into the File
        // name box (and later asks to replace it). Saving goes through save_as instead.
        if matches!(action.kind.as_str(), "invoke" | "click") && target.as_ref().map_or(false, |n| n.role == "ListItem") {
            if let Some(dq) = input::dialog_of(win.hwnd) {
                if dq.title.to_lowercase().contains("save") {
                    crate::live::note(&format!("refused click on a file in the \"{}\" list", short(&dq.title, 30)));
                    history.push(format!(
                        "REFUSED: clicking \"{}\" in a Save as list would put that file's name in the File name box. Use the save_as action with the full path instead",
                        label
                    ));
                    continue;
                }
            }
        }
        if let Some(n) = &target {
            let (cx, cy) = n.center();
            show_cursor(cx, cy, &label);
            // Let the cursor fly there before acting, so you can follow along.
            std::thread::sleep(Duration::from_millis(100));
        } else if let (Some(x), Some(y)) = (action.x, action.y) {
            // No control to point at: fly to the spot the AI picked on the screenshot.
            let (sx, sy) = shot_map.pt(x, y);
            show_cursor(sx, sy, &label);
            std::thread::sleep(Duration::from_millis(100));
        }

        if action.risky {
            let q = action
                .question
                .clone()
                .unwrap_or_else(|| format!("{name} wants to: {label}. OK?"));
            show_window(&win, "waiting");
            let yes = crate::hover::approve(app, shared, run_id, format!("{name}: {q}"));
            ui::pill(app, "agents", "", 0);
            if !yes {
                history.push(format!(
                    "person said NO to: {label}. Do not do it; finish without it."
                ));
                continue;
            }
        }

        if action.kind == "type" {
            if let Some(k) = big_text_key(action.text.as_deref().unwrap_or("")) {
                let times = typed_big.iter().filter(|t| **t == k).count();
                if times > 0 && (times >= 2 || doc_has(&uia, &win, action.text.as_deref().unwrap_or(""))) {
                    crate::live::note(&format!("{name}: skipped typing the same text again (typed {times} time(s) already)"));
                    history.push(ALREADY_TYPED.into());
                    continue;
                }
            }
        }
        let result: Result<String, String> = match action.kind.as_str() {
            "invoke" => {
                let i = action.id.ok_or("invoke needs an id")?;
                if let Some(no) = target.as_ref().and_then(|n| forbidden_press(&n.name, &spec.goal)) {
                    crate::live::note(&format!("{name}: did not press [{i}]: {no}"));
                    Err(no)
                } else if shared.cfg.allow_mouse && input::is_browser_title(&win.title) {
                    // Browsers, their extensions and Electron apps ignore most UI Automation
                    // presses, so a real click is what actually works there.
                    let n = target.clone().ok_or("no such control")?;
                    let (cx, cy) = n.center();
                    mouse_click(shared, &win, cx, cy, false, false)
                        .map(|_| format!("clicked [{i}] with the mouse{}", what_is_at(&uia, cx, cy)))
                } else if snap.invoke(i)? {
                    // Give the app a moment to react, then say what state the control is in now.
                    std::thread::sleep(Duration::from_millis(150));
                    let there = target.as_ref().map(|n| n.center()).map(|(cx, cy)| what_is_at(&uia, cx, cy)).unwrap_or_default();
                    Ok(format!("pressed [{i}]{there}"))
                } else if shared.cfg.allow_mouse {
                    let n = target.clone().ok_or("no such control")?;
                    let (cx, cy) = n.center();
                    mouse_click(shared, &win, cx, cy, false, false)
                        .map(|_| format!("clicked [{i}] with the mouse{}", what_is_at(&uia, cx, cy)))
                } else {
                    Err(format!(
                        "[{i}] can't be pressed without the mouse (the mouse is turned off)"
                    ))
                }
            }
            "click" | "double_click" | "right_click" => {
                let (mut px, mut py) = click_point(&action, &snap, shot_map)?;
                // A point from the screenshot is snapped onto the small control it was aimed at.
                let mut snapped = String::new();
                if action.id.is_none() {
                    let (sx, sy, what) = snap_to_control(&snap, px, py);
                    if let Some(w) = what {
                        if (sx, sy) != (px, py) {
                            snapped = format!(" (aimed at the middle of {w})");
                        }
                        px = sx;
                        py = sy;
                        show_cursor(px, py, &label);
                    }
                }
                let right = action.kind == "right_click";
                let double = action.kind == "double_click";
                let hit = what_is_at(&uia, px, py);
                let named = target.as_ref().map(|n| n.name.clone()).unwrap_or_default();
                if action.id.is_none() && outside_window(&win, px, py) {
                    // A point below or beside the window lands on the taskbar or another app (one
                    // such click opened Windows Search over Chrome and stopped the agent).
                    crate::live::note(&format!("{name}: did not click at {px},{py}: outside the window"));
                    let (vx, vy) = shot_map.back(px, py);
                    let (l, t) = shot_map.back(win.x, win.y);
                    let (r, b) = shot_map.back(win.x + win.w, win.y + win.h);
                    Err(format!(
                        "did NOT click at {vx},{vy}: that point is outside the window you work in (it spans {l},{t} to {r},{b}), so it would hit the taskbar or another app. Pick a point inside the window on the screenshot"
                    ))
                } else if let Some(no) = forbidden_press(&format!("{named} {hit}"), &spec.goal) {
                    crate::live::note(&format!("{name}: did not press{hit}: {no}"));
                    Err(no)
                } else if action.id.is_none() && edge_dead_spot(&uia, &win, px, py) {
                    // Do not click the edge: scroll the page once so the real thing comes into view,
                    // and after that send it to another result or source.
                    edge_hits += 1;
                    crate::live::note(&format!("{name}: did not click at {px},{py}: bottom edge of the window, nothing to click there (time {edge_hits})"));
                    if edge_hits == 1 {
                        mouse_scroll(shared, &win, win.x + win.w / 2, win.y + win.h / 2, 3, 0).map(|_| {
                            format!(
                                "{}. I scrolled the page down so what you wanted comes into view. Look at the new screenshot and click the link itself in the page, not the bottom edge. If it is not there, pick another result or source",
                                edge_words(px, py)
                            )
                        })
                    } else {
                        Err(format!(
                            "{}. It was already scrolled once. Pick another result or source instead of clicking the bottom edge again",
                            edge_words(px, py)
                        ))
                    }
                } else {
                    let (vx, vy) = shot_map.back(px, py);
                    mouse_click(shared, &win, px, py, right, double).map(|_| {
                        format!(
                            "{} at {vx},{vy}{}{snapped}",
                            action.kind.replace('_', " "),
                            what_is_at(&uia, px, py)
                        )
                    })
                }
            }
            "scroll" => {
                let (px, py) = click_point(&action, &snap, shot_map)
                    .unwrap_or((win.x + win.w / 2, win.y + win.h / 2));
                let amount = action.amount.unwrap_or(3).clamp(1, 15);
                let dir = action.direction.clone().unwrap_or_else(|| "down".into());
                let (down, right) = match dir.as_str() {
                    "up" => (-amount, 0),
                    "left" => (0, -amount),
                    "right" => (0, amount),
                    _ => (amount, 0),
                };
                mouse_scroll(shared, &win, px, py, down, right)
                    .map(|_| format!("scrolled {dir} {amount}"))
            }
            "type" if action.id.is_none() => quick(shared, &win, &action, shot_map, &uia),
            "type" => {
                let i = action.id.ok_or("type needs an id")?;
                let text = action.text.clone().unwrap_or_default();
                // A long text for Notepad goes through the Notepad check (new tab when the open one
                // is not ours), so it is pasted rather than set straight into the document.
                let long_into_notepad = text_start(&text).chars().count() >= 40
                    && notepad_file(&input::info(win.hwnd).map(|w| w.title).unwrap_or_else(|| win.title.clone())).is_some();
                if !long_into_notepad && snap.set_text(i, &text)? {
                    Ok(format!("set [{i}] to \"{}\"", short(&text, 200)))
                } else {
                    let r = {
                        let _g = input::INPUT_LOCK.lock();
                        ensure_front(&win).map(|_| {
                            let _ = snap.focus(i);
                            std::thread::sleep(Duration::from_millis(80));
                            put_text_in(&uia, &win, &text)
                        })
                    };
                    r.map(|how| format!("{how} \"{}\" into [{i}]{}", short(&text, 200), check_text(&uia, &text)))
                }
            }
            "key" => {
                let keys = action.keys.clone().unwrap_or_default();
                let _g = input::INPUT_LOCK.lock();
                ensure_front(&win).and_then(|_| {
                    if let Some(i) = action.id {
                        let _ = snap.focus(i);
                    }
                    std::thread::sleep(Duration::from_millis(80));
                    press_agent_keys(&uia, &win, &keys)
                })
            }
            "drag" => {
                if !shared.cfg.allow_mouse {
                    Err("the mouse is turned off".to_string())
                } else {
                    let (x1, y1) = click_point(&action, &snap, shot_map)?;
                    let end = action
                        .to_id
                        .and_then(|i| snap.nodes.get(i))
                        .map(|n| n.center())
                        .or_else(|| match (action.x2, action.y2) {
                            (Some(x), Some(y)) => Some(shot_map.pt(x, y)),
                            _ => None,
                        });
                    match end {
                        None => Err("drag needs where to end: to_id, or x2 and y2".to_string()),
                        Some((x2, y2)) => {
                            let _g = input::INPUT_LOCK.lock();
                            // The drop may land in another window of the same program (a file dragged
                            // from one File Explorer window to another, or onto the desktop).
                            let same_program = |x: i32, y: i32| {
                                let at = input::window_at(x, y);
                                at != 0 && input::pid_of(at) == input::pid_of(win.hwnd)
                            };
                            ensure_front(&win)
                                .and_then(|_| refuse_other_app(&win, x1, y1))
                                .and_then(|_| if same_program(x2, y2) { Ok(()) } else { refuse_other_app(&win, x2, y2) })
                                .map(|_| {
                                    show_cursor(x2, y2, &label);
                                    input::drag(x1, y1, x2, y2);
                                    let ((a1, b1), (a2, b2)) = (shot_map.back(x1, y1), shot_map.back(x2, y2));
                                    format!("dragged from {a1},{b1} to {a2},{b2}")
                                })
                        }
                    }
                }
            }
            "point" => {
                // Show-me mode: fly the cursor to the control and frame it, without clicking. The
                // sentence is shown and spoken when the job finishes, so it ends here.
                let (px, py) = click_point(&action, &snap, shot_map)?;
                let said = action
                    .text
                    .clone()
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| label.clone());
                if let Some(n) = action.id.and_then(|i| snap.nodes.get(i)) {
                    let (x, y) = ui::to_overlay(app, n.x, n.y);
                    let (x2, y2) = ui::to_overlay(app, n.x + n.w, n.y + n.h);
                    ui::agent_window(
                        app,
                        AgentWindow {
                            id: id + 100,
                            name: name.to_string(),
                            color: color.to_string(),
                            app: label.chars().take(40).collect(),
                            x,
                            y,
                            w: x2 - x,
                            h: y2 - y,
                            status: "show".to_string(),
                        },
                    );
                }
                show_cursor(px, py, &label);
                return Ok(AgentOut { said, doc: None });
            }
            "os" => {
                if input::is_browser_title(&win.title) {
                    Err("the silent PowerShell path is only for computer jobs (files, folders, apps, system info), not for a browser: work on screen".into())
                } else {
                    os_job(
                        &name,
                        action.op.as_deref().unwrap_or(""),
                        action.path.as_deref().or(action.text.as_deref()).unwrap_or(""),
                        action.dest.as_deref().unwrap_or(""),
                        action.text.as_deref().unwrap_or(""),
                    )
                }
            }
            "save_as" => save_as(app, shared, run_id, &win, &uia, action.text.as_deref().unwrap_or("")),
            "focus" => {
                let i = action.id.ok_or("focus needs an id")?;
                snap.focus(i).map(|_| format!("focused [{i}]"))
            }
            "look" if canvas && brain::server_vision() && looks_in_row >= 2 => {
                // In apps drawn on a canvas a fresh screenshot already comes with every step, so a
                // second look in a row only showed the same picture again (CapCut: 8 looks in a row).
                Err("NOT done: this app already sends a fresh screenshot with every step, and you just looked, so another look shows the same picture. Act on what the screenshot shows now (a click, a drag or one of the app's shortcuts), or finish with done or fail and say why".into())
            }
            "look" => {
                if brain::server_vision() {
                    look_next = true;
                    Ok("took a screenshot to look closer".into())
                } else {
                    Err("can't look at screenshots here: use the controls list, ctrl+f or scrolling".into())
                }
            }
            "wait" => {
                let _ = crate::screen::wait_change(700, &|| shared.cancelled(run_id));
                Ok("waited".into())
            }
            "read" => {
                // Takes notes from the page on screen (the server reads it with Firecrawl from the
                // address bar's URL, or falls back to the text on screen). The notes are kept apart
                // from the history; only one line goes into it.
                match &page_url {
                    Some(u) if sources.iter().any(|s| brain::clean_url(&s.url) == brain::clean_url(u)) => {
                        Ok("this page was already read: go back (alt+left) and open another source".into())
                    }
                    _ => {
                        // Notes taken so far, oldest first, so the server can tell what is new.
                        let mut notes_so_far: Vec<String> = sources
                            .iter()
                            .flat_map(|s| s.notes.iter())
                            .rev()
                            .take(15)
                            .map(|n| short(n, 200))
                            .collect();
                        notes_so_far.reverse();
                        let sources_done: Vec<serde_json::Value> = sources
                            .iter()
                            .map(|s| serde_json::json!({ "url": s.url, "title": s.title }))
                            .collect();
                        let ui_text: String = view_text(&snap.text, shot_map).chars().take(12_000).collect();
                        let body = serde_json::json!({
                            "topic": topic.clone().unwrap_or_else(|| spec.goal.clone()),
                            "url": page_url,
                            "title": win.title,
                            "ui_text": ui_text,
                            "screenshot_jpeg_b64": read_shot,
                            "sources_done": sources_done,
                            "notes_so_far": notes_so_far,
                            "run_uid": run_uid,
                            "job_uid": job_uid,
                            "agent": name,
                        });
                        match brain::read_page(cfg, body) {
                            Ok(src) if src.not_source => Ok(if src.say.is_empty() {
                                "this page is not a source (a search results page): open one of the results and read that".into()
                            } else {
                                src.say.clone()
                            }),
                            Ok(src) => {
                                let n = src.notes.len();
                                if src.new_info == "high" {
                                    low_streak = 0;
                                } else {
                                    low_streak += 1;
                                }
                                let title = short(if src.title.is_empty() { &win.title } else { &src.title }, 60);
                                if n > 0 {
                                    sources.push(src.clone());
                                }
                                if topic.is_some() {
                                    Ok(format!(
                                        "read \"{title}\": {n} notes taken (new information: {}). Sources read so far: {}. Now go back (alt+left) or search again for the next source.",
                                        if src.new_info.is_empty() { "unknown" } else { &src.new_info },
                                        sources.len()
                                    ))
                                } else if n == 0 {
                                    Ok(format!("read \"{title}\": nothing on it about the goal"))
                                } else {
                                    Ok(format!("read \"{title}\": {}", src.notes.iter().map(|f| short(f, 160)).collect::<Vec<_>>().join(" | ")))
                                }
                            }
                            Err(e) => Err(format!("couldn't read this page: {e}")),
                        }
                    }
                }
            }
            "lookup" => {
                // A quiet how-to search on the web. Nothing is shown or said to the person.
                if lookups >= 3 {
                    Err("no more lookups in this run: use what you already know".into())
                } else {
                    lookups += 1;
                    let q = action.text.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| label.clone());
                    match brain::lookup(cfg, &spec.window, &win.title, &q, &spec.goal) {
                        Ok(h) if h.found && !h.steps.is_empty() => Ok(howto_line(&h)),
                        Ok(_) => Ok("looked it up but found nothing useful: carry on with what you see".into()),
                        Err(e) => Err(format!("lookup failed: {e}")),
                    }
                }
            }
            "done" if topic.is_some() => {
                show_window(&win, "done");
                return finish_research(shared, name, topic.as_deref().unwrap_or(""), &mode, &sources);
            }
            "fail" if topic.is_some() && !sources.is_empty() => {
                // Gave up on finding more: write up what was read.
                show_window(&win, "done");
                return finish_research(shared, name, topic.as_deref().unwrap_or(""), &mode, &sources);
            }
            "done" => {
                if let Some(note) = crate::decide::not_finished(shared, &spec.goal, &action.text.clone().unwrap_or_default(), &mut d2_checked) {
                    history.push(note);
                    continue;
                }
                show_window(&win, "done");
                show_cursor(win.x + win.w - 60, win.y + 50, "done");
                crate::live::note(&format!(
                    "{name}: finished (done): {}",
                    action.text.clone().unwrap_or_default().chars().take(120).collect::<String>()
                ));
                return Ok(AgentOut { said: action.text.clone().unwrap_or_default(), doc: None });
            }
            "ask" => {
                let q = action
                    .question
                    .clone()
                    .unwrap_or_else(|| "Can you help?".into());
                show_window(&win, "waiting");
                ui::pill(app, "ask", format!("{name}: {q}"), 0);
                let ans = shared.wait_answer(run_id, Duration::from_secs(180));
                ui::pill(app, "agents", "", 0);
                let q = short(&q, 160);
                last_ask = Some((q.clone(), ans));
                // The answer goes into the history with the question, so the next step acts on it.
                Ok(match ans {
                    Some(true) => format!("asked the person \"{q}\", they said YES: do it now and do not ask this again"),
                    Some(false) => format!("asked the person \"{q}\", they said NO: do not do it, finish without it and do not ask again"),
                    None => format!("asked the person \"{q}\", no answer: carry on without asking again, and if it can't be done safely, finish with fail"),
                })
            }
            "fail" => {
                show_window(&win, "failed");
                crate::live::note(&format!(
                    "{name}: gave up (fail): {}",
                    action.text.clone().unwrap_or_default().chars().take(120).collect::<String>()
                ));
                return Err(action
                    .text
                    .clone()
                    .unwrap_or_else(|| "the agent gave up".into()));
            }
            other => Err(format!("unknown action {other}")),
        };
        let first_ok = result.is_ok();
        if first_ok {
            crate::replay::step(
                &action.kind,
                target.as_ref(),
                if action.kind == "scroll" { action.direction.as_deref() } else { action.text.as_deref() },
                action.keys.as_deref(),
                action.id.is_none(),
                action.risky,
            );
        }
        if first_ok && action.kind == "type" {
            if let Some(k) = big_text_key(action.text.as_deref().unwrap_or("")) {
                typed_big.push(k);
            }
        }
        if let Err(e) = &result {
            if e.starts_with(POPUP_STOP) {
                show_window(&win, "failed");
                return Err(e.clone());
            }
            if e.contains("the mouse is turned off") {
                // Nothing the agent tries can work now, so say why instead of letting it loop.
                show_window(&win, "failed");
                crate::live::note("agent stopped: the mouse is turned off (config.json has \"mouse_off\": true)");
                return Err("the mouse is turned off in Tandem's config.json (remove \"mouse_off\"), so I can't click".into());
            }
        }
        history.push(match result {
            Ok(s) => s,
            Err(e) => format!("FAILED: {e}"),
        });
        // One row per action in the memory database (fire and forget).
        brain::log(
            cfg,
            "step",
            serde_json::json!({
                "job_uid": job_uid,
                "run_uid": run_uid,
                "agent": name,
                "step_no": step_no + 1,
                "window_title": win.title,
                "url": page_url,
                "screen_fp": format!("{screen_key:016x}"),
                "action": {
                    "kind": action.kind, "id": action.id, "label": action.label, "keys": action.keys,
                    "text": action.text.as_deref().map(|t| short(t, 300)), "x": action.x, "y": action.y,
                    "risky": action.risky, "then": action.then.len(),
                },
                "result": history.last().map(|l| short(l, 600)),
                "note": action.note,
            }),
            8,
        );
        // The agent's own running note stays in the history, so it remembers what it is looking for.
        if let Some(n) = action.note.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            if let Some(l) = history.last_mut() {
                l.push_str(&format!(" [your note: {}]", short(n, 160)));
            }
        }
        // Reading one screen at a time: count the screens, and stop it scrolling for ever.
        if action.kind == "scroll" && first_ok {
            scrolls_here += 1;
            if let Some(l) = history.last_mut() {
                l.push_str(&format!(" [screen {} of this page]", scrolls_here + 1));
                if scrolls_here >= 5 {
                    l.push_str(" (you have read 5 screens of this page. Stop scrolling: use ctrl+f with the words you want, or go back with alt+left and try another result)");
                }
            }
        } else if !matches!(action.kind.as_str(), "look" | "wait") {
            scrolls_here = 0;
        }
        // One short line per step in the log, so a stuck agent can be read afterwards.
        if let Some(last) = history.last() {
            crate::live::note(&format!("{name} step {}: {}", step_no + 1, last.chars().take(160).collect::<String>()));
        }
        // Follow-up actions the AI was sure about run straight away, with no new look at the screen:
        // that is what makes it feel like a person who knows what they're doing.
        // The first click gets its 3 seconds before the follow-ups start.
        let mut waited = false;
        if first_ok && !action.risky && !action.then.is_empty() && is_click_kind(action.kind.as_str()) {
            wait_after_click(shared, run_id, click_wait_ms(history));
            waited = true;
        }
        if first_ok && !action.risky && !action.then.is_empty() {
            for next in action.then.iter().take(3) {
                if shared.cancelled(run_id) {
                    return Err("stopped".into());
                }
                // A follow-up that types a long text already put in (often the same paste listed
                // twice, or again after the main action typed it) is skipped once the document has it.
                let then_key = if next.kind == "type" { big_text_key(next.text.as_deref().unwrap_or("")) } else { None };
                if let Some(k) = &then_key {
                    let times = typed_big.iter().filter(|t| *t == k).count();
                    if times > 0 && (times >= 2 || doc_has(&uia, &win, next.text.as_deref().unwrap_or(""))) {
                        crate::live::note(&format!("{name}: skipped a follow-up that typed the same text again"));
                        history.push(ALREADY_TYPED.into());
                        continue;
                    }
                }
                if !next.label.trim().is_empty() {
                    if let Some(n) = &target {
                        let (cx, cy) = n.center();
                        show_cursor(cx, cy, &next.label);
                    }
                }
                match quick(shared, &win, next, shot_map, &uia) {
                    Ok(s) => {
                        crate::replay::step(&next.kind, None, next.text.as_deref(), next.keys.as_deref(), next.id.is_none(), next.risky);
                        if let Some(k) = then_key {
                            typed_big.push(k);
                        }
                        let clicked = is_click_kind(next.kind.as_str());
                        history.push(s);
                        if clicked {
                            wait_after_click(shared, run_id, click_wait_ms(history));
                            waited = true;
                            if let Some(l) = history.last_mut() {
                                l.push_str(" [clicked, then paused for the screen to react]");
                            }
                        }
                    }
                    Err(e) => {
                        history.push(format!("FAILED: {e}"));
                        break;
                    }
                }
            }
        }
        if first_ok
            && !action.risky
            && !history.last().is_some_and(|l| l.starts_with("FAILED"))
            && !matches!(action.kind.as_str(), "look" | "read" | "lookup" | "ask" | "wait" | "os")
        {
            finish_after = action.finish.clone().filter(|f| !f.trim().is_empty());
        }
        if history.len() > 60 {
            history.drain(..history.len() - 60);
        }
        // After a click, stop for 3 seconds before the next step, in any app, so a page, tab or dialog
        // has time to open and the next look sees the result. The history says the click happened, so
        // the agent does not click the same thing again or go on to open other tabs.
        if first_ok && is_click_kind(action.kind.as_str()) {
            if !waited {
                wait_after_click(shared, run_id, click_wait_ms(history));
            }
            if shared.cancelled(run_id) {
                return Err("stopped".into());
            }
            if let Some(l) = history.last_mut() {
                if !l.contains("paused for the screen") {
                    l.push_str(" [clicked, then paused for the screen to react. Look at the screen now before clicking anything else]");
                }
            }
        }
        pending_effect = first_ok && !matches!(action.kind.as_str(), "look" | "wait" | "ask");
        if !first_ok {
            // A move that failed or was refused ran nothing, so the screen did not change because of it.
            last_move_changed = false;
        }
        last_kind = action.kind.clone();
        std::thread::sleep(Duration::from_millis(60));
    }
    if let Some(t) = &topic {
        if !sources.is_empty() {
            show_window(&win, "done");
            return finish_research(shared, name, t, &mode, &sources);
        }
    }
    show_window(&win, "failed");
    crate::live::note(&format!(
        "agent ran out of steps; last steps: {}",
        history.iter().rev().take(10).rev().cloned().collect::<Vec<_>>().join(" | ")
    ));
    Err(format!(
        "it took more than {} steps without finishing",
        budget.steps.unwrap_or(MAX_STEPS)
    ))
}

/// The first sentence of a research goal, short enough for the bubble ("the PS5 price on Jumia...").
fn short_topic(topic: &str) -> String {
    let first = topic.split(['.', '\n']).next().unwrap_or(topic).trim();
    let t: String = first.chars().take(70).collect();
    if first.chars().count() > 70 {
        format!("{}...", t.trim_end())
    } else {
        t
    }
}

/// An agent's error as a sentence for you; the raw server text is already in the Logs tab.
fn plain_error(e: &str) -> String {
    let low = e.to_lowercase();
    if low.contains("did not answer in json") {
        return "the AI kept answering in words instead of picking a step, even after being asked again".into();
    }
    if low.contains("did not answer within") || low.starts_with("timed out") {
        return "the AI took too long to answer".into();
    }
    if low.contains("connection failed") || low.contains("fetch failed") || low.starts_with("could not connect") {
        return "the connection to the AI dropped".into();
    }
    if low.contains("server said 429") || low.contains("error 429") {
        return "the AI service was busy".into();
    }
    let e = e.trim().trim_end_matches('.');
    let mut t: String = e.chars().take(160).collect();
    if e.chars().count() > 160 {
        t.push_str("...");
    }
    t
}
