//! The benchmark: say or type "run benchmark" and Tandem runs a set list of jobs one after another,
//! times each, and writes %APPDATA%\Tandem\bench-<time>.csv (job, seconds, how it ended, what Tandem
//! said). The list is %APPDATA%\Tandem\benchmarks.json, written with 23 safe starter jobs the first
//! time: edit it to add your own (Premiere jobs, for example). Esc stops the benchmark.
//! Every step of every job is also in metrics.jsonl, so slow jobs can be taken apart afterwards.
use crate::state::Shared;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::AppHandle;

#[derive(Serialize, Deserialize, Clone)]
pub struct Task {
    pub name: String,
    pub say: String,
    /// The job only counts as worked if agents did something, not just opened the app.
    #[serde(default)]
    pub needs_agent: bool,
}

/// Starter jobs whose work happens inside the app, so opening it is not enough.
const NEEDS_AGENT: [&str; 7] = [
    "notepad type", "notepad write note", "calculator multiply", "calculator percent", "paint rectangle",
    "settings version", "notepad date",
];

/// Jobs added in build 96 to time clicks done with no AI; also added to a list written earlier.
const ADDED_96: [&str; 3] = ["chrome click", "chrome back", "settings click"];

/// Safe starter jobs: nothing is sent, bought or deleted. Several open apps, so close them after.
const DEFAULT_TASKS: [(&str, &str); 23] = [
    ("open notepad", "open Notepad"),
    ("notepad type", "open Notepad and type hello world"),
    ("notepad write note", "open Notepad and write a two line note about the weather in Lagos"),
    ("calculator multiply", "open Calculator and work out 37 times 49"),
    ("calculator percent", "open Calculator and work out 15 percent of 2400"),
    ("open website", "open youtube.com"),
    ("youtube search", "search YouTube for lofi music"),
    ("chrome search", "open Chrome and search for jollof rice recipe"),
    ("chrome site", "open Chrome and go to github.com"),
    ("chrome click", "click the search bar"),
    ("chrome back", "go back"),
    ("wikipedia search", "open wikipedia.org and search for Lagos"),
    ("question", "what is the capital of Ghana"),
    ("explorer downloads", "open File Explorer and go to my Downloads folder"),
    ("make folder", "make a folder called Tandem Bench on my desktop"),
    ("paint rectangle", "open Paint and draw a rectangle"),
    ("settings version", "open Settings and tell me my Windows version"),
    ("settings click", "click Bluetooth & devices"),
    ("open task manager", "open Task Manager"),
    ("open snipping tool", "open Snipping Tool"),
    ("open store", "open the Microsoft Store"),
    ("notepad date", "open Notepad and type today's date"),
    ("close calculator", "close Calculator"),
];

fn dir() -> Option<std::path::PathBuf> {
    Some(crate::config::path()?.parent()?.to_path_buf())
}

/// "run benchmark", "run the benchmark", "start benchmark".
pub fn is_command(text: &str) -> bool {
    let t: String = text
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    matches!(
        t.as_str(),
        "run benchmark" | "run the benchmark" | "start benchmark" | "start the benchmark" | "run benchmarks"
            | "tandem run benchmark"
    )
}

/// The jobs to run: benchmarks.json, or the starter list (saved there the first time).
pub fn load() -> Vec<Task> {
    let Some(d) = dir() else { return defaults() };
    let p = d.join("benchmarks.json");
    if let Some(v) = std::fs::read_to_string(&p).ok().and_then(|s| serde_json::from_str::<Vec<Task>>(&s).ok()) {
        let defaults = defaults();
        let v: Vec<Task> = v
            .into_iter()
            .filter(|t| !t.say.trim().is_empty())
            .map(|mut t| {
                // A list written by an older build has no needs_agent: take it from the starter job.
                if !t.needs_agent {
                    t.needs_agent = defaults.iter().any(|d| d.needs_agent && d.say.eq_ignore_ascii_case(&t.say));
                }
                t
            })
            .collect();
        if !v.is_empty() {
            // Click jobs added in build 96 go into an older list too, after the job they follow.
            let mut v = v;
            let mut added = false;
            for (i, d) in defaults.iter().enumerate() {
                if !ADDED_96.contains(&d.name.as_str()) || v.iter().any(|t| t.name == d.name) {
                    continue;
                }
                let after = if i > 0 { defaults[i - 1].name.clone() } else { String::new() };
                let at = v.iter().position(|t| t.name == after).map(|k| k + 1).unwrap_or(v.len());
                v.insert(at, d.clone());
                added = true;
            }
            if added {
                if let Ok(s) = serde_json::to_string_pretty(&v) {
                    let _ = std::fs::write(&p, s);
                }
            }
            return v;
        }
    }
    let v = defaults();
    let _ = std::fs::create_dir_all(&d);
    if let Ok(s) = serde_json::to_string_pretty(&v) {
        let _ = std::fs::write(&p, s);
    }
    v
}

fn defaults() -> Vec<Task> {
    DEFAULT_TASKS
        .iter()
        .map(|(n, s)| Task { name: n.to_string(), say: s.to_string(), needs_agent: NEEDS_AGENT.contains(n) })
        .collect()
}

fn csv(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "''").replace(['\r', '\n'], " "))
}

/// Runs every job in turn and returns a one-line summary for the pill.
pub fn run(app: &AppHandle, shared: &Arc<Shared>) -> String {
    let tasks = load();
    let run0 = shared.run_id();
    let stamp = crate::metrics::now_ms() / 1000;
    let Some(d) = dir() else { return "The benchmark needs %APPDATA%.".into() };
    let out = d.join(format!("bench-{stamp}.csv"));
    let mut lines = vec!["n,job,said,seconds,ended,passed,cause,route,ai_seconds,tandem_said".to_string()];
    let (mut passed, mut total_ms, mut ran) = (0usize, 0u64, 0usize);
    crate::live::note(&format!("benchmark: starting {} jobs", tasks.len()));
    crate::metrics::write("bench", serde_json::json!({ "event": "start", "jobs": tasks.len(), "file": out.display().to_string() }));
    for (i, t) in tasks.iter().enumerate() {
        if shared.cancelled(run0) {
            break;
        }
        crate::ui::say(app, "agents", &format!("Benchmark {}/{}: {}", i + 1, tasks.len(), t.say));
        // Each job starts fresh: what the last job said must not steer this one.
        shared.talk_clear();
        let agents_before = crate::flow::AGENT_RUNS.load(std::sync::atomic::Ordering::SeqCst);
        crate::flow::clear_route();
        let t0 = Instant::now();
        let (ended, said) = crate::flow::job_text_outcome(app, shared, t.say.clone());
        let ms = crate::metrics::ms(t0);
        let agents_ran = crate::flow::AGENT_RUNS.load(std::sync::atomic::Ordering::SeqCst) > agents_before;
        if ended == "stopped" || shared.cancelled(run0) {
            break;
        }
        ran += 1;
        total_ms += ms;
        let (route, ai_ms) = crate::flow::last_route();
        // A job finished by a route that does the whole thing itself (a sum in Calculator, typing in
        // Notepad) needs no agent: only a plan that just opened an app counts as "only opened".
        let whole = matches!(route.as_str(), "direct" | "quick" | "replay" | "dictate" | "macro");
        let only_opened = ended == "done" && t.needs_agent && !agents_ran && !whole;
        let ok = ended == "done" && !only_opened;
        if ok {
            passed += 1;
        }
        let cause = if ok {
            ""
        } else if only_opened {
            "only_opened_no_agent"
        } else {
            crate::metrics::cause(&said)
        };
        crate::metrics::write(
            "bench",
            serde_json::json!({ "event": "job", "n": i + 1, "job": t.name, "ms": ms, "ended": ended, "passed": ok, "cause": cause, "route": route, "ai_ms": ai_ms }),
        );
        lines.push(format!(
            "{},{},{},{:.1},{},{},{},{},{:.1},{}",
            i + 1,
            csv(&t.name),
            csv(&t.say),
            ms as f64 / 1000.0,
            ended,
            if ok { "yes" } else { "no" },
            cause,
            csv(&route),
            ai_ms as f64 / 1000.0,
            csv(&said.chars().take(200).collect::<String>())
        ));
        // Written after every job, so a stopped benchmark still leaves its results.
        let _ = std::fs::write(&out, lines.join("\r\n"));
        // A short gap so windows settle before the next job reads the screen.
        std::thread::sleep(Duration::from_secs(3));
    }
    let avg = if ran > 0 { total_ms as f64 / ran as f64 / 1000.0 } else { 0.0 };
    let msg = format!(
        "Benchmark: {passed} of {ran} jobs worked, {avg:.1} s each on average. Results are in {}.",
        out.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()
    );
    crate::live::note(&msg);
    crate::metrics::write("bench", serde_json::json!({ "event": "end", "ran": ran, "passed": passed, "avg_s": avg }));
    msg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hears_the_command() {
        assert!(is_command("Run benchmark."));
        assert!(is_command("run the benchmark"));
        assert!(!is_command("run the benchmark for my essay"));
    }

    #[test]
    fn twenty_starter_jobs() {
        assert_eq!(defaults().len(), 23);
        assert_eq!(defaults().iter().filter(|t| t.needs_agent).count(), 7);
    }
}
