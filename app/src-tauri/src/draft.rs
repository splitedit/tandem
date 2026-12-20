//! The drafting brain: the plan is asked for while you are still finishing your sentence.
//! The speech service says early that you have probably finished ("EagerEndOfTurn" with Flux, a
//! short pause with Nova). Tandem then reads the screen and asks the planner straight away, while
//! the last words are confirmed. When the final words are the same, that plan is used and the job
//! starts a second or two sooner; when you kept talking or said something else, it is thrown away.
//! While you are still talking, the plan is also redrafted as your words come in (at most about
//! twice a second, and only when the words changed), so for most requests it is already there
//! when you stop. A plan only says what to do: nothing is opened, typed or sent until the job
//! itself runs.
use crate::brain::Plan;
use crate::state::Shared;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

type Slot = Arc<(Mutex<Option<Result<Plan, String>>>, Condvar)>;

struct Draft {
    key: String,
    started: Instant,
    slot: Slot,
}

static CURRENT: Mutex<Option<Draft>> = Mutex::new(None);

fn key(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Requests that never reach the planner (they are done right away) are not drafted.
fn worth_drafting(text: &str) -> bool {
    let k = key(text);
    let words = k.split_whitespace().count();
    words >= 2
        && words <= 60
        && crate::web::url_for(text).is_none()
        && !crate::fast::is_stop(text)
        && !crate::fast::is_negation(text)
        && !["type ", "dictate ", "close ", "quit ", "when i say ", "remember ", "forget ", "run benchmark", "stop listening", "start listening"]
            .iter()
            .any(|p| k.starts_with(p) || k == p.trim_end())
}

/// Starts drafting a plan for `text`, unless the same words are already being drafted.
pub fn start(shared: &Arc<Shared>, text: &str) {
    let text = crate::cleanup::clean(text);
    if !worth_drafting(&text) {
        return;
    }
    let k = key(&text);
    let slot: Slot = Arc::new((Mutex::new(None), Condvar::new()));
    {
        let Ok(mut cur) = CURRENT.lock() else { return };
        if cur.as_ref().is_some_and(|d| d.key == k && d.started.elapsed() < Duration::from_secs(8)) {
            return;
        }
        *cur = Some(Draft { key: k, started: Instant::now(), slot: slot.clone() });
    }
    let shared = shared.clone();
    std::thread::spawn(move || {
        let t = Instant::now();
        let previous = shared.talk_snapshot();
        let req = crate::flow::plan_request(&shared, &text, previous);
        let r = crate::brain::plan(&shared.cfg, &req);
        crate::metrics::write(
            "draft",
            serde_json::json!({ "ms": crate::metrics::ms(t), "ok": r.is_ok(), "words": text.split_whitespace().count() }),
        );
        let (m, cv) = &*slot;
        if let Ok(mut g) = m.lock() {
            *g = Some(r);
        }
        cv.notify_all();
    });
}

/// When the last draft from words still coming in was started, and how many words it had.
static LAST_SOON: Mutex<Option<(Instant, usize)>> = Mutex::new(None);
/// When you last stopped speaking, for the timing log.
static SPEECH_END: Mutex<Option<Instant>> = Mutex::new(None);

/// A draft from words still coming in: at most one every half second, and only when the words
/// changed since the last one.
pub fn maybe_start(shared: &Arc<Shared>, text: &str) {
    let words = key(text).split_whitespace().count();
    if let Ok(mut last) = LAST_SOON.lock() {
        if let Some((t, n)) = *last {
            if t.elapsed() < Duration::from_millis(500) || n == words {
                return;
            }
        }
        *last = Some((Instant::now(), words));
    }
    start(shared, text);
}

/// You stopped speaking (the timing log measures from here to the first action).
pub fn mark_speech_end() {
    if let Ok(mut e) = SPEECH_END.lock() {
        *e = Some(Instant::now());
    }
    if let Ok(mut last) = LAST_SOON.lock() {
        *last = None;
    }
}

/// Milliseconds since you stopped speaking, if that was in the last 30 seconds.
pub fn since_speech_end() -> Option<u64> {
    let e = SPEECH_END.lock().ok()?;
    let t = (*e)?;
    let ms = crate::metrics::ms(t);
    if ms < 30_000 { Some(ms) } else { None }
}

/// The drafted plan for exactly these words, waiting up to `wait` if it is still on its way.
/// None when there is no matching draft (then the plan is asked for as usual).
pub fn take(text: &str, wait: Duration) -> Option<Result<Plan, String>> {
    let k = key(&crate::cleanup::clean(text));
    let slot = {
        let mut cur = CURRENT.lock().ok()?;
        let d = cur.take()?;
        if d.key != k || d.started.elapsed() > Duration::from_secs(20) {
            return None;
        }
        d.slot
    };
    let (m, cv) = &*slot;
    let g = m.lock().ok()?;
    let (mut g, _) = cv.wait_timeout_while(g, wait, |v| v.is_none()).ok()?;
    let r = g.take();
    if r.is_some() {
        crate::metrics::write("draft", serde_json::json!({ "event": "used" }));
    }
    r
}

/// Drops a draft that no longer fits (you kept talking).
pub fn drop_draft() {
    if let Ok(mut cur) = CURRENT.lock() {
        *cur = None;
    }
}
