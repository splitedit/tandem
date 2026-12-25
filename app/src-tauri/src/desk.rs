//! Desktop driver: works a native Windows app through agent-desktop (Vercel Labs, Apache-2.0),
//! which reads the app's controls with UI Automation and acts on them by reference (@snap:e8)
//! instead of by pixel. The AI sees a list of controls with stable references, says which one to
//! click, type into or set, and gets told after each move what changed.
//!
//! Anything this driver can't handle returns an error that starts with FALLBACK, and the caller
//! carries on with the older screenshot and click loop in agents.rs, history kept, so a job that
//! worked before still works.

use crate::agents::{self, AgentOut};
use crate::brain::{self, AgentSpec};
use crate::input;
use crate::state::Shared;
use crate::tools::{self, DeskErr};
use crate::ui::{self, AgentCursor, AgentWindow};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tauri::AppHandle;

/// Errors that start with this mean: let the older loop take over.
pub const FALLBACK: &str = "FALLBACK:";

const SNAP_LINES: usize = 320;
/// A window whose full list is at least this long is read as a short map instead, and drilled into.
const LAYER_LINES: usize = 150;
const MAP_NOTE: &str = "OVERVIEW OF A BIG APP: only its main regions are listed, each marked (+N inside). Controls shown here can be used directly. To reach one that is not shown, drill into the region that holds it (ref of that region). Say zoom_out to come back here.\n";

/// Whether this agent should be driven through agent-desktop.
pub fn wants(spec: &AgentSpec) -> bool {
    if !tools::desktop_ready() {
        return false;
    }
    let goal = spec.goal.trim_start().to_uppercase();
    if goal.starts_with("RESEARCH:") || goal.contains("SHOW ONLY") {
        return false;
    }
    let w = spec.window.to_lowercase();
    let l = spec.launch.clone().unwrap_or_default().to_lowercase();
    // Browsers and web apps go to the browser driver or the older loop.
    let web = ["chrome", "edge", "firefox", "brave", "opera", "http", "www.", ".com", "telegram web", "youtube", "gmail"];
    if web.iter().any(|b| w.contains(b) || l.contains(b)) {
        return false;
    }
    if w.trim().is_empty() {
        return false;
    }
    // Drawing apps need drags on the canvas, which this driver can't do: the screen loop draws.
    let draw = ["paint", "mspaint", "paint 3d", "photoshop", "illustrator", "krita", "gimp", "canva", "figma", "whiteboard"];
    if draw.iter().any(|d| w.contains(d) || l.contains(d)) {
        return false;
    }
    // Video editors (CapCut and the like) draw their own timeline and panels: this driver can't see
    // their window and Windows refuses its actions there, so they go straight to the screen loop
    // instead of losing a step or two to a hand-over every job.
    if crate::agents::is_video_editor(&w) || crate::agents::is_video_editor(&l) {
        return false;
    }
    // An app where this driver handed over twice and never finished a job keeps the older loop.
    let m = memo_get(&app_key(spec));
    !(m.fallbacks >= 2 && m.ok == 0)
}

/// What this driver has learned about one app, kept in %APPDATA%\Tandem\desk_memory.json.
#[derive(serde::Serialize, serde::Deserialize, Default, Clone)]
struct Memo {
    #[serde(default)]
    ok: u32,
    #[serde(default)]
    fallbacks: u32,
    /// Moves that were part of finished jobs ("click button \"Save\""), newest last.
    #[serde(default)]
    worked: Vec<String>,
}

fn app_key(spec: &AgentSpec) -> String {
    spec.window.trim().to_lowercase()
}

fn memo_path() -> Option<std::path::PathBuf> {
    Some(crate::config::path()?.parent()?.join("desk_memory.json"))
}

fn memo_all() -> HashMap<String, Memo> {
    memo_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn memo_get(key: &str) -> Memo {
    memo_all().get(key).cloned().unwrap_or_default()
}

fn memo_update(key: &str, f: impl FnOnce(&mut Memo)) {
    let mut all = memo_all();
    let m = all.entry(key.to_string()).or_default();
    f(m);
    if let (Some(p), Ok(t)) = (memo_path(), serde_json::to_string_pretty(&all)) {
        let _ = std::fs::write(p, t);
    }
}

/// One control from a snapshot.
#[derive(Clone, Debug, Default)]
struct Ctl {
    r: String,
    role: String,
    name: String,
    x: i32,
    y: i32,
}

struct Snap {
    lines: Vec<String>,
    by_ref: HashMap<String, Ctl>,
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

fn n(v: &Value, k: &str) -> i64 {
    v.get(k).and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64))).unwrap_or(0)
}

fn flatten(node: &Value, depth: usize, out: &mut Snap) {
    if out.lines.len() >= SNAP_LINES {
        return;
    }
    let r = s(node, "ref_id");
    let role = s(node, "role");
    let name = s(node, "name");
    let value = s(node, "value");
    if !r.is_empty() || !name.is_empty() || !value.is_empty() {
        let mut line = String::new();
        line.push_str(&"  ".repeat(depth.min(8)));
        if !r.is_empty() {
            line.push_str(&r);
            line.push(' ');
        }
        line.push_str(if role.is_empty() { "item" } else { &role });
        if !name.is_empty() {
            line.push_str(&format!(" \"{}\"", tools::short(&name, 80)));
        }
        if !value.is_empty() {
            line.push_str(&format!(" value=\"{}\"", tools::short(&value.replace('\n', "\\n"), 300)));
        }
        if let Some(st) = node.get("states").and_then(|x| x.as_array()) {
            let st: Vec<&str> = st.iter().filter_map(|x| x.as_str()).collect();
            if !st.is_empty() {
                line.push_str(&format!(" [{}]", st.join(",")));
            }
        }
        // In a map of a big app, a region that was cut short says how much is inside it.
        let more = n(node, "children_count");
        if more > 0 && node.get("subtree_truncated").and_then(|x| x.as_bool()).unwrap_or(true) {
            line.push_str(&format!(" (+{more} inside)"));
        }
        out.lines.push(line);
        if !r.is_empty() {
            let b = node.get("bounds").cloned().unwrap_or(Value::Null);
            let (x, y, w, h) = (n(&b, "x"), n(&b, "y"), n(&b, "width"), n(&b, "height"));
            out.by_ref.insert(
                r.clone(),
                Ctl { r, role, name, x: (x + w / 2) as i32, y: (y + h / 2) as i32 },
            );
        }
    }
    if let Some(kids) = node.get("children").and_then(|x| x.as_array()) {
        for k in kids {
            flatten(k, depth + 1, out);
        }
    }
}

fn snapshot(app_name: &str, wid: &str) -> Result<Snap, DeskErr> {
    let mut a = tools::args(&["snapshot", "-i", "--compact", "--include-bounds", "--window-id", wid]);
    if !app_name.is_empty() {
        a.push("--app".into());
        a.push(app_name.into());
    }
    match read_snap(a.clone()) {
        // Electron apps (Claude, Slack, VS Code) build their controls list only when asked to: the
        // Claude app came back "thin" and the job went to screenshots straight away.
        Err(e) if e.line().contains("force-electron-a11y") => {
            a.push("--force-electron-a11y".into());
            read_snap(a)
        }
        r => r,
    }
}

fn read_snap(a: Vec<String>) -> Result<Snap, DeskErr> {
    let data = tools::desktop(&a, None, Duration::from_secs(20))?;
    let mut out = Snap { lines: Vec::new(), by_ref: HashMap::new() };
    if let Some(t) = data.get("tree") {
        flatten(t, 0, &mut out);
    }
    if out.lines.len() >= SNAP_LINES {
        out.lines.push("(more controls not shown: scroll or use a menu to reach them)".into());
    }
    Ok(out)
}

/// A shallow map of a big app: its main regions, each marked with how much is inside.
fn snapshot_skeleton(app_name: &str, wid: &str) -> Result<Snap, DeskErr> {
    let mut a = tools::args(&["snapshot", "--skeleton", "-i", "--compact", "--include-bounds", "--window-id", wid]);
    if !app_name.is_empty() {
        a.push("--app".into());
        a.push(app_name.into());
    }
    read_snap(a)
}

/// One region of the app read in full, from a region reference taken in an earlier snapshot.
fn snapshot_root(root: &str) -> Result<Snap, DeskErr> {
    read_snap(tools::args(&["snapshot", "--root", root, "-i", "--compact", "--include-bounds"]))
}

/// The agent-desktop window that matches the window the agent works in, and any other windows of
/// the same program (its dialogs).
struct DeskWin {
    id: String,
    app: String,
    pid: i64,
}

fn windows() -> Vec<Value> {
    tools::desktop(&tools::args(&["list-windows"]), None, Duration::from_secs(10))
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
}

fn match_window(title: &str) -> Option<DeskWin> {
    let all = windows();
    let t = title.trim().to_lowercase();
    let pick = all
        .iter()
        .find(|w| s(w, "title").trim().to_lowercase() == t)
        .or_else(|| {
            all.iter().find(|w| {
                let wt = s(w, "title").to_lowercase();
                !wt.is_empty() && (wt.contains(&t) || t.contains(&wt))
            })
        })?;
    Some(DeskWin { id: s(pick, "id"), app: s(pick, "app_name"), pid: n(pick, "pid") })
}

/// A dialog of the same program in front of its main window (Save as, a question).
fn dialog_of(dw: &DeskWin) -> Option<(String, String)> {
    windows()
        .into_iter()
        .filter(|w| n(w, "pid") == dw.pid && s(w, "id") != dw.id)
        .filter(|w| w.get("visible").and_then(|x| x.as_bool()).unwrap_or(true))
        .filter(|w| !w.get("minimized").and_then(|x| x.as_bool()).unwrap_or(false))
        .find(|w| w.get("is_focused").and_then(|x| x.as_bool()).unwrap_or(false) || !s(w, "title").is_empty())
        .map(|w| (s(&w, "id"), s(&w, "title")))
}

/// What changed between two snapshots, in a line for the history.
fn diff(before: &[String], after: &[String]) -> String {
    let strip = |l: &String| -> String {
        // References change from one snapshot to the next: compare the rest of the line.
        let t = l.trim_start();
        match t.split_once(' ') {
            Some((r, rest)) if r.starts_with('@') => rest.to_string(),
            _ => t.to_string(),
        }
    };
    let b: Vec<String> = before.iter().map(strip).collect();
    let a: Vec<String> = after.iter().map(strip).collect();
    let added: Vec<&String> = a.iter().filter(|l| !b.contains(l)).collect();
    let gone: Vec<&String> = b.iter().filter(|l| !a.contains(l)).collect();
    if added.is_empty() && gone.is_empty() {
        return "NOTHING CHANGED".into();
    }
    let mut parts = Vec::new();
    for l in added.iter().take(5) {
        parts.push(format!("+ {}", tools::short(l, 120)));
    }
    for l in gone.iter().take(3) {
        parts.push(format!("- {}", tools::short(l, 120)));
    }
    let more = added.len().saturating_sub(5) + gone.len().saturating_sub(3);
    if more > 0 {
        parts.push(format!("({more} more changes)"));
    }
    format!("changed: {}", parts.join(" | "))
}

/// Puts saved secrets and the attached text into what is typed. Returns the text and whether it
/// holds a secret (then it is never logged).
fn fill(text: &str, spec: &AgentSpec) -> Result<(String, bool), String> {
    let mut t = text.to_string();
    if t.contains("{{ATTACHED}}") {
        t = t.replace("{{ATTACHED}}", spec.attached.as_deref().unwrap_or(""));
    }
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

fn run_cmd(cmd: &str, r: &str, extra: &[String], stdin: Option<&str>) -> Result<Value, DeskErr> {
    let mut a = vec![cmd.to_string()];
    if !r.is_empty() {
        a.push(r.to_string());
    }
    a.extend_from_slice(extra);
    tools::desktop(&a, stdin, Duration::from_secs(30))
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
    let mut worked: Vec<String> = Vec::new();
    let r = run_inner(app, shared, run_id, id, name, color, spec, history, at_step, &mut worked);
    let key = app_key(spec);
    match &r {
        Ok(_) => memo_update(&key, |m| {
            m.ok += 1;
            for w in worked {
                m.worked.retain(|x| *x != w);
                m.worked.push(w);
            }
            let extra = m.worked.len().saturating_sub(30);
            m.worked.drain(..extra);
        }),
        Err(e) if e.starts_with(FALLBACK) => memo_update(&key, |m| m.fallbacks += 1),
        Err(_) => {}
    }
    r
}

#[allow(clippy::too_many_arguments)]
fn run_inner(
    app: &AppHandle,
    shared: &Arc<Shared>,
    run_id: u64,
    id: usize,
    name: &str,
    color: &str,
    spec: &AgentSpec,
    history: &mut Vec<String>,
    at_step: &mut usize,
    worked: &mut Vec<String>,
) -> Result<AgentOut, String> {
    let cfg = &shared.cfg;
    let before = memo_get(&app_key(spec)).worked;
    let win = agents::find_or_launch(spec, run_id, shared)?;
    let _working = agents::WorkingIn::new(win.hwnd);
    crate::learn::give(shared, &win, history);
    let Some(dw) = match_window(&win.title) else {
        return Err(format!("{FALLBACK} agent-desktop could not see the window \"{}\"", win.title));
    };
    crate::live::note(&format!("{name}: desktop driver on \"{}\" ({} {})", win.title, dw.app, dw.id));

    let show_window = |status: &str| {
        let w = input::info(win.hwnd).unwrap_or_else(|| win.clone());
        let (x, y) = ui::to_overlay(app, w.x, w.y);
        let (x2, y2) = ui::to_overlay(app, w.x + w.w, w.y + w.h);
        ui::agent_window(
            app,
            AgentWindow {
                id,
                name: name.to_string(),
                color: color.to_string(),
                app: w.title.chars().take(40).collect(),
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
            AgentCursor { id, name: name.to_string(), color: color.to_string(), x, y, label: label.to_string() },
        );
    };
    show_window("working");
    show_cursor(win.x + win.w / 2, win.y + win.h / 2, "reading");

    let attached_preview: Option<String> = spec.attached.as_ref().map(|t| t.chars().take(600).collect());
    let secrets = crate::vault::list();
    let secrets_line = if secrets.is_empty() { None } else { Some(secrets.join(", ")) };
    let cap: usize = if cfg.unlimited { 300 } else { agents::MAX_STEPS };
    let mut prev: Option<Vec<String>> = None;
    let mut tool_errs = 0usize;
    // Clicks agent-desktop refused because the control has look-alike copies (Electron apps such as
    // Claude list hidden duplicates). Those never start working, so after two the screenshot method
    // takes over instead of retrying the same click fifteen times.
    let mut ambiguous = 0usize;
    let mut denied = 0usize;
    let mut stuck_key = String::new();
    let mut stuck_n = 0usize;
    let mut cycle = tools::Cycle::default();
    let mut asks_in_row = 0usize;
    // The box the agent last typed into or clicked, so Enter there can be checked like a Send button.
    let mut last_box = String::new();
    let mut lookups = 0usize;
    let mut first = true;
    // Big apps (Slack, VS Code) are read as a short map and drilled into, instead of a long list
    // every step. TANDEM_NO_LAYERS=1 turns this off; any failure falls back to the full list.
    let layers_ok = std::env::var("TANDEM_NO_LAYERS").is_err();
    let mut layered = false;
    let mut skel_bad = false;
    let mut region: Option<(String, String)> = None;
    let mut last_view = String::new();
    // Set when the last move was meant to finish the job: checked against the next look.
    let mut finish_after: Option<String> = None;
    // Decision 2's look at the screen before saying done: once per agent (see decide.rs).
    let mut d2_checked = false;

    for step_no in 0..cap {
        if shared.cancelled(run_id) {
            return Err("stopped".into());
        }
        *at_step = step_no + 1;
        let t_step = std::time::Instant::now();
        // Read the window, and the program's own dialog first when one is open.
        let dlg = dialog_of(&dw);
        // Which view of the app this step shows: the whole list, a map of a big app, or one region.
        let mut view = String::from("full");
        let mut view_note = String::new();
        let mut layered_main: Option<Snap> = None;
        if layers_ok {
            if let Some((root, rname)) = region.clone() {
                match snapshot_root(&root) {
                    Ok(s) if !s.lines.is_empty() => {
                        view = format!("region:{root}");
                        view_note = format!("ZOOMED INTO \"{}\". Say zoom_out to see the whole app again.\n", tools::short(&rname, 60));
                        layered_main = Some(s);
                    }
                    _ => {
                        region = None;
                        history.push(format!("{}. the region \"{}\" changed or is gone: back to the overview", step_no + 1, tools::short(&rname, 40)));
                    }
                }
            }
            if layered_main.is_none() && layered && !skel_bad {
                match snapshot_skeleton(&dw.app, &dw.id) {
                    Ok(s) if s.by_ref.len() >= 2 => {
                        view = "map".into();
                        view_note = MAP_NOTE.into();
                        layered_main = Some(s);
                    }
                    _ => {
                        layered = false;
                        skel_bad = true;
                    }
                }
            }
        }
        let mut main = match layered_main {
            Some(s) => s,
            None => match snapshot(&dw.app, &dw.id) {
                Ok(s) => s,
                Err(e) => {
                    if first {
                        return Err(format!("{FALLBACK} could not read the app's controls: {}", e.line()));
                    }
                    tool_errs += 1;
                    if tool_errs >= 3 {
                        return Err(format!("{FALLBACK} reading the controls kept failing: {}", e.line()));
                    }
                    std::thread::sleep(Duration::from_millis(500));
                    continue;
                }
            },
        };
        first = false;
        // A long full list: switch to the map from here on.
        if layers_ok && !skel_bad && !layered && view == "full" && main.lines.len() >= LAYER_LINES {
            match snapshot_skeleton(&dw.app, &dw.id) {
                Ok(s) if s.by_ref.len() >= 2 => {
                    layered = true;
                    view = "map".into();
                    view_note = MAP_NOTE.into();
                    main = s;
                }
                _ => skel_bad = true,
            }
        }
        // Lines from a different view are not compared: the whole list would look like a change.
        if view != last_view {
            prev = None;
            last_view = view.clone();
        }
        let mut lines: Vec<String> = Vec::new();
        let mut by_ref = main.by_ref;
        if let Some((did, dtitle)) = &dlg {
            if let Ok(d) = snapshot(&dw.app, did) {
                lines.push(format!("DIALOG IN FRONT \"{}\" (deal with it first):", tools::short(dtitle, 60)));
                lines.extend(d.lines);
                by_ref.extend(d.by_ref);
                lines.push("MAIN WINDOW (behind the dialog):".into());
            }
        }
        lines.extend(main.lines);
        if lines.is_empty() {
            return Err(format!("{FALLBACK} the app shows no controls agent-desktop can use"));
        }
        // Tell the AI what the last move changed.
        let changed = match &prev {
            Some(p) => diff(p, &lines),
            None => String::new(),
        };
        if !changed.is_empty() {
            if let Some(last) = history.last_mut() {
                last.push_str(&format!(" -> {changed}"));
            }
        }
        let nothing = changed == "NOTHING CHANGED";
        prev = Some(lines.clone());
        // The last move was meant to finish the job: if the app changed, it is done, with no
        // extra call to the AI (that call cost 1.5 to 3 seconds on every job).
        if let Some(fin) = finish_after.take() {
            if !nothing {
                if let Some(note) = crate::decide::not_finished(shared, &spec.goal, &fin, &mut d2_checked) {
                    history.push(format!("{}. {note}", step_no + 1));
                } else {
                    show_window("done");
                    crate::live::note(&format!("{name}: finished with its last move: {}", tools::short(&fin, 120)));
                    crate::metrics::write("step", serde_json::json!({ "agent": name, "driver": "desktop", "action": "finish_local", "snap_ms": crate::metrics::ms(t_step) }));
                    return Ok(AgentOut { said: fin, doc: None });
                }
            } else {
                history.push(format!("{}. the last move was meant to finish the job, but nothing changed: check and carry on", step_no + 1));
            }
        }

        let steps_left = cap.saturating_sub(step_no);
        let tree = format!(
            "{}{}CONTROLS NOW ({}):\n{}",
            if before.is_empty() { String::new() } else { format!("MOVES THAT WORKED IN THIS APP BEFORE (find the same controls by name):\n{}\n\n", before.iter().rev().take(12).cloned().collect::<Vec<_>>().join("\n")) },
            view_note,
            dw.app,
            lines.join("\n")
        );
        let snap_ms = crate::metrics::ms(t_step);
        let t_ask = std::time::Instant::now();
        let action = brain::step(
            cfg,
            &brain::StepRequest {
                agent: name,
                goal: &spec.goal,
                window_title: &win.title,
                ui_tree: &tree,
                history: &history[..],
                screenshot_jpeg_b64: None,
                steps_left: if cfg.unlimited { 99 } else { steps_left },
                mode: None,
                research: None,
                guide: spec.guide.as_deref(),
                checklist: None,
                attached: attached_preview.as_deref(),
                driver: Some("desktop"),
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
        let mut rec = crate::metrics::StepRec::new(name, "desktop", step_no + 1, kind, snap_ms, crate::metrics::ms(t_ask), action.model_ms);
        let r = action.ref_id.clone().unwrap_or_default();
        let ctl = by_ref.get(&r).cloned();
        let label = Some(action.label.clone())
            .filter(|l| !l.trim().is_empty())
            .unwrap_or_else(|| match &ctl {
                Some(c) => format!("{kind} {}", tools::short(&c.name, 30)),
                None => kind.to_string(),
            });
        if let Some(c) = &ctl {
            if c.x > 0 || c.y > 0 {
                show_cursor(c.x, c.y, &label);
            }
        }
        if !matches!(kind, "ask") {
            asks_in_row = 0;
        }
        // The same move again on a screen that did not change: refused at 3, stopped at 6.
        let key = format!("{kind}|{}|{}|{}", ctl.as_ref().map(|c| c.name.as_str()).unwrap_or(""), action.text.clone().unwrap_or_default(), action.keys.clone().unwrap_or_default());
        if key == stuck_key && nothing {
            stuck_n += 1;
        } else if key != stuck_key {
            stuck_key = key;
            stuck_n = 1;
        }
        if stuck_n >= 6 {
            show_window("failed");
            return Err(format!("{name} kept doing \"{label}\" and nothing changed, so it stopped"));
        }
        if stuck_n >= 3 && !matches!(kind, "done" | "fail" | "ask" | "wait") {
            history.push(format!("{}. REFUSED: \"{label}\" again would change nothing (tried {stuck_n} times). Do something else.", step_no + 1));
            continue;
        }
        // The same move made again and again from the same screen (it opens, then closes, the same thing).
        if matches!(kind, "click" | "toggle" | "expand" | "collapse" | "press") && cycle.repeat(tools::screen_key(&lines.join("\n")), &stuck_key) {
            crate::live::note(&format!("{name}: refused a flip-flop move: {label}"));
            history.push(tools::cycle_note(step_no + 1, &label));
            continue;
        }

        // Buy, Pay, Send, Delete and the like always wait for the person's OK, whatever the AI said.
        if matches!(kind, "click" | "type" | "set" | "focus") {
            if let Some(c) = &ctl {
                last_box = c.name.clone();
            }
        }
        let guarded = (kind == "click" && tools::needs_ok(&ctl.as_ref().map(|c| c.name.clone()).unwrap_or_default(), &cfg.confirm_words))
            || (kind == "press" && tools::enter_sends(&action.keys.clone().or(action.text.clone()).unwrap_or_default(), &last_box));
        if (action.risky || guarded) && !matches!(kind, "done" | "fail" | "ask") {
            let q = action.question.clone().unwrap_or_else(|| format!("{name} wants to: {label}. OK?"));
            show_window("waiting");
            let yes = crate::hover::approve(app, shared, run_id, format!("{name}: {q}"));
            ui::pill(app, "agents", "", 0);
            show_window("working");
            if !yes {
                history.push(format!("{}. person said NO to: {label}. Do not do it; finish without it.", step_no + 1));
                continue;
            }
        }

        let needs_ref = matches!(kind, "click" | "type" | "set" | "clear" | "select" | "toggle" | "expand" | "collapse" | "scroll" | "focus" | "drill");
        if needs_ref && ctl.is_none() {
            history.push(format!("{}. {kind} {r}: no such control in CONTROLS NOW. Copy a reference exactly from the list.", step_no + 1));
            continue;
        }
        let ctl = ctl.unwrap_or_default();
        let mut logged = label.clone();
        rec.act_start = Some(std::time::Instant::now());
        let res: Result<String, String> = match kind {
            "done" => {
                if let Some(note) = crate::decide::not_finished(shared, &spec.goal, &action.text.clone().unwrap_or_default(), &mut d2_checked) {
                    history.push(format!("{}. {note}", step_no + 1));
                    continue;
                }
                show_window("done");
                crate::live::note(&format!("{name}: finished (done): {}", tools::short(&action.text.clone().unwrap_or_default(), 120)));
                return Ok(AgentOut { said: action.text.clone().unwrap_or_default(), doc: None });
            }
            "fail" => {
                show_window("failed");
                crate::live::note(&format!("{name}: gave up (fail): {}", tools::short(&action.text.clone().unwrap_or_default(), 120)));
                return Err(action.text.clone().unwrap_or_else(|| "the agent gave up".into()));
            }
            "ask" => {
                asks_in_row += 1;
                if asks_in_row >= 6 {
                    return Err(format!("{name} kept asking and could not go on"));
                }
                let q = action.question.clone().unwrap_or_else(|| "Can you help?".into());
                show_window("waiting");
                ui::pill(app, "ask", format!("{name}: {q}"), 0);
                let ans = shared.wait_answer(run_id, Duration::from_secs(180));
                ui::pill(app, "agents", "", 0);
                show_window("working");
                let q = tools::short(&q, 160);
                Ok(match ans {
                    Some(true) => format!("asked the person \"{q}\", they said YES: do it now and do not ask this again"),
                    Some(false) => format!("asked the person \"{q}\", they said NO: do not do it, finish without it and do not ask again"),
                    None => format!("asked the person \"{q}\", no answer: carry on without asking again, and if it can't be done safely, finish with fail"),
                })
            }
            "wait" => {
                // Until the screen changes and settles, at most 1.2 s.
                let _ = crate::screen::wait_change(1200, &|| shared.cancelled(run_id));
                Ok("waited".into())
            }
            "lookup" => {
                lookups += 1;
                if lookups > 3 {
                    Ok("lookup refused: already looked up 3 times, work from what you have".into())
                } else {
                    let q = action.text.clone().or(action.question.clone()).unwrap_or_default();
                    match brain::lookup(cfg, &spec.window, &win.title, &q, &spec.goal) {
                        Ok(h) => Ok(agents::howto_line(&h)),
                        Err(e) => Ok(format!("lookup failed: {e}")),
                    }
                }
            }
            "os" => agents::os_job(
                name,
                action.op.as_deref().unwrap_or(""),
                action.path.as_deref().unwrap_or(""),
                action.dest.as_deref().unwrap_or(""),
                action.text.as_deref().unwrap_or(""),
            ),
            "save_as" => {
                let uia = crate::uia::Uia::new()?;
                agents::save_as(app, shared, run_id, &win, &uia, action.path.as_deref().or(action.text.as_deref()).unwrap_or(""))
            }
            "press" => {
                let keys = action.keys.clone().or(action.text.clone()).unwrap_or_default();
                let low_keys = keys.to_lowercase();
                // Save as with a file the goal names: Tandem's own save does it (fills the box, presses
                // Save, checks the file is there). Driving the dialog by keys lost focus and the
                // benchmark file was never saved.
                let save_to = if ["ctrl+shift+s", "ctrl+s", "f12"].iter().any(|k| low_keys.split_whitespace().any(|w| w == *k)) {
                    agents::save_target(&spec.goal)
                } else {
                    None
                };
                // Keys go to whatever is in front, so this window waits for its turn on the screen first.
                let _turn = agents::screen_turn(shared, run_id)?;
                if let Some(path) = save_to {
                    crate::live::note(&format!("{name}: saving with Tandem's save as: {path}"));
                    crate::uia::Uia::new().and_then(|uia| agents::save_as(app, shared, run_id, &win, &uia, &path))
                } else if let Err(e) = agents::ensure_front(&win) {
                    Err(e)
                } else {
                    let mut out = Ok(format!("pressed {keys}"));
                    // Alt+F4 is blocked unless the person asked to close something ("close Notepad",
                    // "quit it"): then it is pressed, and the app can still ask to save.
                    let asked_close = {
                        let g = spec.goal.to_lowercase();
                        ["close", "quit", "exit", "shut "].iter().any(|w| g.contains(w))
                    };
                    for combo in keys.split_whitespace() {
                        let mut extra = vec!["--window-id".to_string(), dw.id.clone()];
                        if asked_close && combo.eq_ignore_ascii_case("alt+f4") {
                            extra.push("--force".into());
                        }
                        if let Err(e) = act(&mut denied, "press", combo, &extra, None, &ctl, &dw) {
                            out = Err(e);
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(120));
                    }
                    out
                }
            }
            "type" | "set" => {
                let raw = action.text.clone().or(action.value.clone()).unwrap_or_default();
                match fill(&raw, spec) {
                    Err(e) => Err(e),
                    Ok((text, secret)) => {
                        if secret {
                            logged = format!("{kind} a saved secret into {}", tools::short(&ctl.name, 30));
                        } else {
                            logged = format!("{kind} {} characters into {}", text.chars().count(), tools::short(&ctl.name, 30));
                        }
                        // type inserts at the caret and is echo-paced; set-value replaces the whole value.
                        let cmd = if kind == "set" || text.len() > 9000 { "set-value" } else { "type" };
                        let extra = vec!["--stdin".to_string()];
                        act(&mut denied, cmd, &ctl.r, &extra, Some(&text), &ctl, &dw).map(|_| logged.clone())
                    }
                }
            }
            "clear" | "toggle" | "expand" | "collapse" | "focus" | "click" => {
                act(&mut denied, kind, &ctl.r, &[], None, &ctl, &dw).map(|v| match v.get("effect").and_then(|e| e.as_str()) {
                    Some("not_observed") => format!("{label} (the app showed no reaction)"),
                    _ => label.clone(),
                })
            }
            "select" => {
                let v = action.value.clone().or(action.text.clone()).unwrap_or_default();
                act(&mut denied, "select", &ctl.r, &[v.clone()], None, &ctl, &dw).map(|_| format!("selected {v}"))
            }
            "drill" => {
                if layers_ok {
                    region = Some((ctl.r.clone(), ctl.name.clone()));
                    Ok(format!("zoomed into \"{}\"", tools::short(&ctl.name, 40)))
                } else {
                    Err("drill is not available; use the controls listed".into())
                }
            }
            "zoom_out" => {
                region = None;
                Ok("zoomed out to the overview".into())
            }
            "scroll" => {
                let d = action.direction.clone().unwrap_or_else(|| "down".into());
                let amt = action.amount.unwrap_or(3).to_string();
                let extra = vec!["--direction".to_string(), d.clone(), "--amount".to_string(), amt];
                act(&mut denied, "scroll", &ctl.r, &extra, None, &ctl, &dw).map(|_| format!("scrolled {d}"))
            }
            other => Err(format!("{other} is not a move this driver knows; use one from the list")),
        };
        if denied >= 2 {
            return Err(format!("{FALLBACK} Windows refused agent-desktop's actions in this app"));
        }
        rec.finish(res.as_ref().err().cloned());
        // Follow-up moves the AI was sure of run straight away, with no new look: press keys, or type
        // into the same box (click a box, type, press enter). A key that could send waits.
        let mut res = res;
        let mut then_failed = false;
        if res.is_ok() && !action.risky && !action.then.is_empty() && matches!(kind, "click" | "focus" | "type" | "set" | "press") {
            for t in action.then.iter().take(3) {
                if shared.cancelled(run_id) {
                    return Err("stopped".into());
                }
                let r: Result<String, String> = match t.kind.as_str() {
                    "press" | "key" => {
                        let keys = t.keys.clone().or(t.text.clone()).unwrap_or_default();
                        if keys.trim().is_empty() {
                            continue;
                        }
                        if tools::enter_sends(&keys, &last_box) {
                            history.push(format!("{}. a follow-up {keys} was held back: it may send. Do it as its own move, risky with a question", step_no + 1));
                            then_failed = true;
                            break;
                        }
                        let _turn = agents::screen_turn(shared, run_id)?;
                        match agents::ensure_front(&win) {
                            Err(e) => Err(e),
                            Ok(()) => {
                                let mut out = Ok(format!("pressed {keys}"));
                                for combo in keys.split_whitespace() {
                                    let extra = vec!["--window-id".to_string(), dw.id.clone()];
                                    if let Err(e) = act(&mut denied, "press", combo, &extra, None, &ctl, &dw) {
                                        out = Err(e);
                                        break;
                                    }
                                    std::thread::sleep(Duration::from_millis(120));
                                }
                                out
                            }
                        }
                    }
                    "type" | "set" if !ctl.r.is_empty() => {
                        let raw = t.text.clone().or(t.value.clone()).unwrap_or_default();
                        match fill(&raw, spec) {
                            Err(e) => Err(e),
                            Ok((text, secret)) => {
                                let cmd = if t.kind == "set" || text.len() > 9000 { "set-value" } else { "type" };
                                let extra = vec!["--stdin".to_string()];
                                let what = if secret { "a saved secret".to_string() } else { format!("{} characters", text.chars().count()) };
                                act(&mut denied, cmd, &ctl.r, &extra, Some(&text), &ctl, &dw).map(|_| format!("typed {what}"))
                            }
                        }
                    }
                    other => Err(format!("a follow-up {other} is not allowed: only press, or type into the same box")),
                };
                match r {
                    Ok(s) => {
                        if let Ok(said) = res.as_mut() {
                            said.push_str(&format!(", then {s}"));
                        }
                    }
                    Err(e) => {
                        if let Ok(said) = res.as_mut() {
                            said.push_str(&format!(", then a follow-up FAILED: {}", tools::short(&e, 120)));
                        }
                        then_failed = true;
                        break;
                    }
                }
            }
        }
        if res.is_ok()
            && !then_failed
            && !action.risky
            && !matches!(kind, "ask" | "lookup" | "wait" | "drill" | "zoom_out" | "os")
        {
            finish_after = action.finish.clone().filter(|f| !f.trim().is_empty());
        }
        match res {
            Ok(said) => {
                // Looking around (drill, zoom out, wait) is not progress: only a real move clears the
                // count of failed ones, or a click that fails between two zooms loops for ever.
                if !matches!(kind, "drill" | "zoom_out" | "wait" | "lookup") {
                    tool_errs = 0;
                }
                if matches!(kind, "click" | "select" | "toggle" | "expand" | "collapse" | "press") {
                    let what = if kind == "press" {
                        format!("press {}", action.keys.clone().unwrap_or_default())
                    } else {
                        format!("{kind} {} \"{}\"", ctl.role, tools::short(&ctl.name, 40))
                    };
                    if !worked.contains(&what) {
                        worked.push(what);
                    }
                }
                crate::live::note(&format!("{name}: {said}"));
                history.push(format!("{}. {said}", step_no + 1));
            }
            Err(e) => {
                if e.starts_with(FALLBACK) || e == "stopped" || e.starts_with("STOP") {
                    return Err(e);
                }
                tool_errs += 1;
                if e.contains("AMBIGUOUS_TARGET") {
                    ambiguous += 1;
                }
                crate::live::note(&format!("{name}: {logged} failed: {}", tools::short(&e, 200)));
                if ambiguous >= 2 {
                    return Err(format!("{FALLBACK} this app lists look-alike copies of its controls, so they can't be clicked by name: {}", tools::short(&e, 120)));
                }
                history.push(format!("{}. FAILED {logged}: {}", step_no + 1, tools::short(&e, 240)));
                if tool_errs >= 3 && matches!(kind, "click" | "type" | "set" | "press" | "select" | "scroll" | "toggle" | "expand" | "collapse" | "clear" | "focus") {
                    return Err(format!("{FALLBACK} three desktop actions in a row failed: {}", tools::short(&e, 160)));
                }
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    show_window("failed");
    Err(format!("{name} ran out of steps"))
}

/// Runs one agent-desktop action, with the retry its error allows: a stale or ambiguous reference
/// is found again in a fresh snapshot by its role and name, and a safe-to-retry error is tried
/// once more.
fn act(
    denied: &mut usize,
    cmd: &str,
    r: &str,
    extra: &[String],
    stdin: Option<&str>,
    ctl: &Ctl,
    dw: &DeskWin,
) -> Result<Value, String> {
    let first = run_cmd(cmd, r, extra, stdin);
    let e = match first {
        Ok(v) => return Ok(v),
        Err(e) => e,
    };
    match e.code.as_str() {
        "POLICY_DENIED" => {
            *denied += 1;
            return Err(e.line());
        }
        // Typing that Windows dropped is never typed twice, so nothing ends up in the box twice.
        "TEXT_DROPPED" => return Err(format!("{} Check the box and type only what is missing.", e.line())),
        "STALE_REF" | "SNAPSHOT_NOT_FOUND" | "AMBIGUOUS_TARGET" if !ctl.name.is_empty() => {
            if let Ok(fresh) = snapshot(&dw.app, &dw.id) {
                if let Some(c) = fresh.by_ref.values().find(|c| c.role == ctl.role && c.name == ctl.name) {
                    return run_cmd(cmd, &c.r, extra, stdin).map_err(|e| e.line());
                }
            }
            Err(format!("{} (the control is gone; read CONTROLS NOW again)", e.line()))
        }
        _ if e.retry_safe => {
            std::thread::sleep(Duration::from_millis(300));
            run_cmd(cmd, r, extra, stdin).map_err(|e| e.line())
        }
        _ => Err(e.line()),
    }
}
