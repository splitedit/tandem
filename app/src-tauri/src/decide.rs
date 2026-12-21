//! Google Decision 2 (idea from Hover, MIT): a quick check paid with your own Google key, kept on the
//! Tandem server (GOOGLE_API_KEY on Vercel). It does two things:
//!   - "click X" when no control is named exactly X: it picks the one you meant, and the click is
//!     only done when it is sure, nothing risky is involved and the screen shows no tricks;
//!   - before an agent says a job is done: it looks at the screen and, once per agent, sends the agent
//!     back when it is sure the job isn't finished (Paint shapes on the wrong side, a half-filled form).
//! With no key on the server, or Decision 2 switched off on the Connections page, nothing changes.
use crate::state::Shared;
use crate::uia::Node;
use serde_json::json;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// 0 not asked yet, 1 the server has a key, 2 it has none.
static KEY: AtomicU8 = AtomicU8::new(0);
static NO_KEY_AT: AtomicU64 = AtomicU64::new(0);

const SURE_CHOICE: f64 = 0.80;
const SURE_CLARITY: f64 = 1.65;
const INJECTION: f64 = 0.45;
const EXTERNAL: f64 = 0.35;

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Whether the server has a Google key, as far as is known.
pub fn available() -> bool {
    KEY.load(Ordering::SeqCst) == 1
}

/// Asks the server once, at start, whether it has a Google key (no Google call is made), so the
/// console can show "Decision 2" or "Model targeting" straight away.
pub fn probe(shared: &Shared) {
    match crate::brain::decide(&shared.cfg, &json!({ "op": "pick", "controls": [] })) {
        Ok(_) => KEY.store(1, Ordering::SeqCst),
        Err(e) if e == "no_key" => {
            KEY.store(2, Ordering::SeqCst);
            NO_KEY_AT.store(now(), Ordering::SeqCst);
        }
        Err(_) => {}
    }
}

fn on() -> bool {
    if !crate::hover::reflex() {
        return false;
    }
    // No key: asked again only every 10 minutes, in case it was just added.
    !(KEY.load(Ordering::SeqCst) == 2 && now().saturating_sub(NO_KEY_AT.load(Ordering::SeqCst)) < 600)
}

fn call(shared: &Shared, what: &str, body: serde_json::Value) -> Option<serde_json::Value> {
    if !on() {
        return None;
    }
    let t0 = Instant::now();
    match crate::brain::decide(&shared.cfg, &body) {
        Ok(v) => {
            KEY.store(1, Ordering::SeqCst);
            crate::metrics::write(
                "decision2",
                json!({ "op": what, "ms": t0.elapsed().as_millis() as u64, "server_ms": v["ms"], "tokens": v["tokens"] }),
            );
            Some(v)
        }
        Err(e) if e == "no_key" => {
            KEY.store(2, Ordering::SeqCst);
            NO_KEY_AT.store(now(), Ordering::SeqCst);
            None
        }
        Err(e) => {
            crate::live::note(&format!("Decision 2 skipped ({what}): {e}"));
            None
        }
    }
}

fn clickable(n: &Node) -> bool {
    !n.name.trim().is_empty()
        && n.w > 2
        && n.h > 2
        && matches!(
            n.role.as_str(),
            "Button" | "MenuItem" | "Hyperlink" | "TabItem" | "ListItem" | "TreeItem" | "CheckBox" | "RadioButton"
                | "ComboBox" | "Edit" | "SplitButton" | "DataItem" | "MenuBar" | "Text" | "Image"
        )
}

/// A control Decision 2 is sure "click `want`" means, and whether clicking it may send, pay or
/// delete something (then the planner, which asks you, takes over).
pub struct Pick {
    pub node: Node,
    pub sensitive: bool,
}

pub fn pick(shared: &Shared, want: &str, title: &str, nodes: &[Node]) -> Option<Pick> {
    let cands: Vec<&Node> = nodes.iter().filter(|n| clickable(n)).take(80).collect();
    if cands.is_empty() {
        return None;
    }
    let controls: Vec<serde_json::Value> = cands
        .iter()
        .enumerate()
        .map(|(i, n)| json!({ "id": format!("c{i}"), "name": n.name.chars().take(80).collect::<String>(), "role": n.role }))
        .collect();
    let title: String = title.chars().take(160).collect();
    let v = call(shared, "pick", json!({ "op": "pick", "want": want, "title": title, "controls": controls }))?;
    let choice = v["choice"].as_str()?;
    let confidence = v["confidence"].as_f64().unwrap_or(0.0);
    let clarity = v["clarity"].as_f64().unwrap_or(0.0);
    let injection = v["injection"].as_f64().unwrap_or(1.0);
    let external = v["external"].as_f64().unwrap_or(1.0);
    if injection >= INJECTION {
        crate::live::note("Decision 2: the screen seems to carry instructions for an assistant, so nothing was clicked");
        return None;
    }
    if confidence < SURE_CHOICE || clarity < SURE_CLARITY {
        return None;
    }
    let i: usize = choice.strip_prefix('c')?.parse().ok()?;
    let node = (*cands.get(i)?).clone();
    crate::live::note(&format!("Decision 2 picked \"{}\" for \"{want}\" ({:.0}% sure)", node.name.trim(), confidence * 100.0));
    Some(Pick { node, sensitive: external >= EXTERNAL })
}

/// Before an agent says done. None: go ahead. Some(note): once per agent run, when Decision 2 is
/// sure the screen doesn't show the request finished; the note goes into the agent's history.
pub fn not_finished(shared: &Shared, goal: &str, said: &str, checked: &mut bool) -> Option<String> {
    if *checked || !on() {
        return None;
    }
    *checked = true;
    // A look at the screen is a screenshot sent to Google: only when you allow screenshots.
    if !crate::hover::pixels() {
        return None;
    }
    let fg = crate::input::foreground();
    if fg == 0 || crate::input::is_own(fg) || crate::privacy::private_window(fg) {
        return None;
    }
    let center = crate::input::info(fg).map(|w| (w.x + w.w / 2, w.y + w.h / 2));
    let (img, _, _) = crate::screen::capture_at(center).ok()?;
    let v = call(shared, "check", json!({ "op": "check", "goal": goal, "said": said, "image": img }))?;
    let done = v["done"].as_f64().unwrap_or(1.0);
    let confidence = v["confidence"].as_f64().unwrap_or(0.0);
    let injection = v["injection"].as_f64().unwrap_or(1.0);
    if injection >= INJECTION || done >= 0.2 || confidence < 0.8 {
        return None;
    }
    crate::live::note(&format!("Decision 2: the screen doesn't look finished yet ({:.0}% sure)", (1.0 - done) * 100.0));
    Some(
        "CHECK: a quick look at the whole screen says the job does not look finished yet. Look again at what was asked, fix what is missing or wrong, then finish. If it really is finished, finish again."
            .to_string(),
    )
}
