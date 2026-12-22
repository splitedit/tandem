// What happens from the moment you hold the Windows key to the moment the agents finish.
//
// You don't have to finish talking first. Every pause in your speech hands the phrase you just
// said straight to the planner while the microphone keeps listening, and you can ask for more
// while earlier requests are still running (they run side by side).
use crate::hotkey::Key;
use crate::state::Shared;
use crate::{agents, brain, input, live, screen, ui, voice};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tauri::AppHandle;

/// How the last job was done ("open_app", "direct", "ai"...) and how long its AI plan took, for the
/// benchmark's columns.
static LAST_ROUTE: std::sync::Mutex<(String, u64)> = std::sync::Mutex::new((String::new(), 0));

/// When a request last acted on a web page, so "search Burna Boy" said after "open YouTube" still
/// searches that YouTube tab when Tandem's own window has taken the focus in between.
static WEB_AT: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

fn set_route(route: &str, ai_ms: u64) {
    if let Ok(mut g) = LAST_ROUTE.lock() {
        *g = (route.to_string(), ai_ms);
    }
    if matches!(route, "url" | "tabs" | "browser_search" | "direct" | "here_search") {
        if let Ok(mut g) = WEB_AT.lock() {
            *g = Some(std::time::Instant::now());
        }
    }
}

/// A web page was worked on in the last three minutes.
fn web_recent() -> bool {
    WEB_AT.lock().ok().and_then(|g| *g).is_some_and(|t| t.elapsed().as_secs() <= 180)
}

/// The route of the last job and its AI plan time, cleared by `clear_route`.
pub fn last_route() -> (String, u64) {
    LAST_ROUTE.lock().map(|g| g.clone()).unwrap_or_default()
}

pub fn clear_route() {
    set_route("", 0);
}

/// How many jobs have started agents (the benchmark checks that a job did more than open an app).
pub static AGENT_RUNS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How long you pause before what you said so far is acted on.
const PAUSE_MS: u64 = 380;

pub fn on_key(app: &AppHandle, shared: &Arc<Shared>, k: Key) {
    match k {
        Key::Press => {
            crate::metrics::write("key", serde_json::json!({ "event": "press" }));
            start_listening(app, shared)
        }
        Key::Release => {
            crate::metrics::write("key", serde_json::json!({ "event": "release" }));
            let rec = shared.recorder.lock().ok().and_then(|mut r| r.take());
            if let Some(rec) = rec {
                // Ends the pause watcher and tells the live stream to wrap up.
                let session = shared.listen.fetch_add(1, Ordering::SeqCst);
                let spoke = shared.vad.spoke();
                shared.vad.clear_spoke();
                // The live stream already has every word; it hands over the last command itself.
                let handled_live = !live::claim(session);
                let app = app.clone();
                let shared = shared.clone();
                std::thread::spawn(move || match rec.stop() {
                    _ if handled_live => {}
                    Ok(w) if spoke && voice::seconds(&w) >= 0.3 => job(&app, &shared, w),
                    _ => settle(&app, &shared),
                });
            }
        }
        Key::Cancel => {
            shared.listen.fetch_add(1, Ordering::SeqCst);
            if let Some(rec) = shared.recorder.lock().ok().and_then(|mut r| r.take()) {
                let _ = rec.stop();
            }
            shared.vad.clear_spoke();
            settle(app, shared);
        }
        Key::Escape => {
            // Esc inside the type box only closes the box; it must not also stop the agents.
            if ui::typebox_visible(app) {
                return;
            }
            if shared.busy.load(Ordering::SeqCst) {
                stop_all(app, shared);
            }
        }
    }
}

/// The key is held and the microphone is open.
pub fn listening(shared: &Shared) -> bool {
    shared
        .recorder
        .lock()
        .map(|r| r.is_some())
        .unwrap_or(false)
}

/// Pill after listening ends: hidden when nothing is running, otherwise "working".
pub fn settle(app: &AppHandle, shared: &Shared) {
    let n = shared.jobs.load(Ordering::SeqCst);
    if n == 0 {
        ui::pill(app, "idle", "", 0);
    } else {
        ui::pill(app, "agents", "Working…", n);
    }
}

fn start_listening(app: &AppHandle, shared: &Arc<Shared>) {
    // Talking while it works is fine: new requests run next to the old ones. Esc stops all.
    shared
        .foreground
        .store(input::foreground(), Ordering::SeqCst);
    shared.vad.reset();
    let session = shared.listen.fetch_add(1, Ordering::SeqCst) + 1;

    // Read the list of installed apps while you talk, so "open CapCut" is instant.
    crate::apps::refresh_in_background();

    // Wake the server and open the connection while you are still talking.
    {
        let sh = shared.clone();
        std::thread::spawn(move || brain::warm(&sh.cfg));
    }

    let a = app.clone();
    let sh = shared.clone();
    match voice::Recorder::start(move |v| {
        ui::level(&a, v);
        sh.vad.feed(v);
    }) {
        Ok(r) => {
            if let Ok(mut slot) = shared.recorder.lock() {
                *slot = Some(r);
            }
            ui::pill(app, "listening", "Listening…", 0);
            let tap = shared
                .recorder
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|r| r.live_tap()));
            let app = app.clone();
            let shared = shared.clone();
            std::thread::spawn(move || {
                // Stream your words live and act on each command as soon as it's said. If the
                // stream can't start, fall back to sending each phrase when you pause.
                let streaming = tap.is_some_and(|t| live::start(&app, &shared, session, t));
                if !streaming {
                    pause_watcher(app, shared, session);
                }
            });
        }
        Err(e) => ui::pill(app, "error", format!("Microphone: {e}"), 0),
    }
}

/// While the key is held: whenever you pause after speaking, hand that phrase over right away.
fn pause_watcher(app: AppHandle, shared: Arc<Shared>, session: u64) {
    loop {
        std::thread::sleep(Duration::from_millis(40));
        if shared.listen.load(Ordering::SeqCst) != session {
            return;
        }
        if !shared.vad.paused(PAUSE_MS) {
            continue;
        }
        let wav = match shared.recorder.lock() {
            Ok(g) => match g.as_ref() {
                Some(r) => r.take_wav(),
                None => return,
            },
            Err(_) => return,
        };
        shared.vad.clear_spoke();
        if let Some(w) = wav {
            if voice::seconds(&w) >= 0.3 {
                let app = app.clone();
                let shared = shared.clone();
                std::thread::spawn(move || job(&app, &shared, w));
            }
        }
    }
}

enum Said {
    Audio(Vec<u8>),
    Words(String),
}

fn job(app: &AppHandle, shared: &Arc<Shared>, wav: Vec<u8>) {
    run_job(app, shared, Said::Audio(wav));
}

/// A command that was already heard live, as words.
pub fn job_text(app: &AppHandle, shared: &Arc<Shared>, text: String) {
    run_job(app, shared, Said::Words(text));
}

/// Runs a typed request and returns what Tandem said at the end (for scheduled agents and
/// Telegram).
pub fn job_text_result(app: &AppHandle, shared: &Arc<Shared>, text: String) -> String {
    run_job(app, shared, Said::Words(text))
}

fn run_job(app: &AppHandle, shared: &Arc<Shared>, said: Said) -> String {
    run_job_outcome(app, shared, said).1
}

/// Runs a typed request and returns how it ended ("done", "error", "idle" or "stopped") and what
/// Tandem said (for the benchmark).
pub fn job_text_outcome(app: &AppHandle, shared: &Arc<Shared>, text: String) -> (&'static str, String) {
    run_job_outcome(app, shared, Said::Words(text))
}

fn run_job_outcome(app: &AppHandle, shared: &Arc<Shared>, said: Said) -> (&'static str, String) {
    let goal = match &said {
        Said::Audio(_) => "(spoken request)".to_string(),
        Said::Words(t) => t.clone(),
    };
    crate::hover::job_start(&goal);
    let (state, msg) = run_job_outcome_inner(app, shared, said);
    if state == "done" {
        crate::workflows::job_done(app, &shared.cfg, &goal);
    }
    crate::hover::job_end(state, &msg);
    (state, msg)
}

fn run_job_outcome_inner(app: &AppHandle, shared: &Arc<Shared>, said: Said) -> (&'static str, String) {
    let t0 = std::time::Instant::now();
    let (source, said_text) = match &said {
        Said::Audio(_) => ("voice_after_pause", String::new()),
        Said::Words(t) => ("words", t.chars().take(120).collect::<String>()),
    };
    let run_id = shared.run_id();
    shared.busy.store(true, Ordering::SeqCst);
    shared.jobs.fetch_add(1, Ordering::SeqCst);
    let r = job_inner(app, shared, said, run_id);
    if shared.cancelled(run_id) {
        crate::metrics::write(
            "job",
            serde_json::json!({ "source": source, "said": said_text, "total_ms": crate::metrics::ms(t0), "state": "stopped", "cause": "stopped_by_you" }),
        );
        // Stop already reset the screen and the counters.
        return ("stopped", "Stopped.".into());
    }
    let left = shared.jobs.fetch_sub(1, Ordering::SeqCst).saturating_sub(1);
    if left == 0 {
        shared.busy.store(false, Ordering::SeqCst);
    }
    let (state, msg, wait) = match r {
        Ok(Some(m)) => ("done", m, 5),
        Ok(None) => ("idle", String::new(), 0),
        Err(e) => ("error", e, 6),
    };
    let result = msg.clone();
    crate::metrics::write(
        "job",
        serde_json::json!({
            "source": source, "said": said_text, "total_ms": crate::metrics::ms(t0), "state": state,
            "cause": (state == "error").then(|| crate::metrics::cause(&msg)),
            "result": msg.chars().take(160).collect::<String>(),
        }),
    );
    // Just finished something: you'll likely say what's next, so Tandem keeps listening without
    // the wake word for a while.
    if state != "idle" {
        crate::ears::keep_awake();
    }
    if state == "idle" {
        if left == 0 && !listening(shared) {
            ui::pill(app, "idle", "", 0);
        }
        return (state, result);
    }
    // Never talk while the microphone is open, or it would hear itself as a new command.
    if state == "done" && !msg.starts_with("Opened ") && !msg.starts_with("Searched ") && !listening(shared) {
        crate::speak::say(&shared.cfg, &crate::speak::brief(&msg));
    }
    if listening(shared) {
        ui::say(app, state, &msg);
    } else {
        ui::pill(app, state, msg, 0);
    }
    if left == 0 {
        std::thread::sleep(Duration::from_secs(wait));
        if shared.jobs.load(Ordering::SeqCst) == 0 && !shared.cancelled(run_id) && !listening(shared)
        {
            ui::clear_agents(app);
            ui::pill(app, "idle", "", 0);
        }
    }
    (state, result)
}

/// Only look at the screen for requests that are about it. "Open GitHub" doesn't need it, and
/// skipping the screenshot and the controls list saves most of a second.
/// What the planner is shown: the window you were in, the open windows, and that window's controls
/// (and a screenshot when vision is on) when the request is about what is on screen.
pub(crate) fn plan_request(shared: &Shared, text: &str, previous: Vec<String>) -> brain::PlanRequest {
    let fg = shared.foreground.load(Ordering::SeqCst);
    let fg_info = input::info(fg);
    let windows: Vec<String> = input::windows()
        .into_iter()
        .map(|w| if crate::privacy::private_title(&w.title) { "[private window]".to_string() } else { w.title })
        .take(30)
        .collect();
    let (ui_tree, shot) = if needs_screen(text) {
        let tree = std::thread::spawn(move || {
            crate::uia::Uia::new()
                .and_then(|u| u.snapshot(fg))
                .map(|s| s.text)
                .unwrap_or_default()
        })
        .join()
        .unwrap_or_default();
        (tree, if brain::vision() { screen::capture_jpeg_b64().ok() } else { None })
    } else {
        (String::new(), None)
    };
    brain::PlanRequest {
        transcript: text.to_string(),
        foreground: fg_info.map(|w| w.title).unwrap_or_default(),
        windows,
        ui_tree,
        screenshot_jpeg_b64: shot,
        previous,
    }
}

fn needs_screen(text: &str) -> bool {
    let t = text.to_lowercase();
    [
        "screen", "this", "these", "here", "selected", "summar", "explain", "read ", "what's on",
        "whats on", "look at", "that ", "page", "window", "tab",
    ]
    .iter()
    .any(|w| t.contains(w))
}

fn job_inner(
    app: &AppHandle,
    shared: &Arc<Shared>,
    said: Said,
    run_id: u64,
) -> Result<Option<String>, String> {
    let text = match said {
        Said::Words(t) => t,
        Said::Audio(wav) => {
            if voice::seconds(&wav) < 0.3 {
                return Ok(None);
            }
            brain::transcribe(&shared.cfg, wav)?
        }
    };
    if text.is_empty() || shared.cancelled(run_id) {
        return Ok(None);
    }
    // Learn mode: "teach me" / "stop teaching", and "this is split" names the button clicked last.
    if let Some(reply) = crate::teach::command(&text).or_else(|| crate::teach::label_command(&text)) {
        set_route("teach", 0);
        crate::hover::teach_changed(app, shared);
        shared.talk_push(format!("Person: {text}"));
        shared.talk_push(format!("Tandem: {reply}"));
        return Ok(Some(reply));
    }
    // "Shut down my PC" (asks first), "restart the computer", "lock my PC", "put my laptop to sleep":
    // through Windows itself, never by pressing keys in the app in front.
    if let Some(reply) = crate::fast::power(&text) {
        set_route("power", 0);
        shared.talk_push(format!("Person: {text}"));
        shared.talk_push(format!("Tandem: {reply}"));
        return Ok(Some(reply));
    }
    // "Start listening" / "stop listening": always-on listening (ears.rs).
    if let Some(reply) = crate::ears::resume_command(app, &text) {
        return Ok(Some(reply));
    }
    if crate::ears::pause_command(app, &text) {
        return Ok(Some("Listening paused. Say \"start listening\" with the Windows key held, or use the tray, to turn it back on.".into()));
    }
    // "Remember that ..." / "forget that ..." edit the notes about the person, no agents needed.
    if let Some(reply) = crate::sched::fact_command(&text) {
        return Ok(Some(reply));
    }
    // "Run benchmark": the set jobs, each timed (see bench.rs).
    // "Run benchmark 2": the harder list (several apps, files, the web, agents side by side).
    if crate::bench::is_command_2(&text) {
        return Ok(Some(crate::bench::run_2(app, shared)));
    }
    if crate::bench::is_command(&text) {
        return Ok(Some(crate::bench::run(app, shared)));
    }
    if listening(shared) {
        ui::pill(app, "listening", format!("“{text}”"), 0);
    } else {
        ui::pill(app, "thinking", crate::fast::describe(&text), 0);
    }
    let previous = shared.talk_snapshot();
    shared.talk_push(format!("Person: {text}"));
    // "Remember the word n8n": a word for listening, not a job.
    if let Some(reply) = crate::vocab::teach(&text) {
        set_route("word", 0);
        shared.talk_push(format!("Tandem: {reply}"));
        return Ok(Some(reply));
    }

    // "good", "you failed at this step because ...", or the reason after an Esc: that is feedback on
    // the last job, saved for learning, not a new request.
    if let Some(reply) = feedback(shared, &text) {
        shared.talk_push(format!("Tandem: {reply}"));
        return Ok(Some(reply));
    }

    // "Search burna boy" while you are on YouTube: searched right there, on that site, in the same
    // tab. A follow-up acts where you are; it never opens Google in a new tab.
    if let Some(q) = crate::web::bare_search(&text) {
        // A follow-up goes where the last request worked: the tab in front, or, when Tandem's own
        // window (or nothing) is in front, or a browser is in front and the last request was on the
        // web a moment ago, the Chrome tab used last. A request that names another site starts fresh instead.
        let fg = shared.foreground.load(Ordering::SeqCst);
        let browser_front = crate::input::info(fg).is_some_and(|w| crate::input::is_browser_title(&w.title));
        let follow_on = fg == 0 || crate::input::is_own(fg) || (web_recent() && browser_front);
        let tab = crate::chrome_debug::tab_in(fg).or_else(|| if follow_on { crate::chrome_debug::front_tab() } else { None });
        if let Some(tab) = tab {
            let hit = crate::web::search_on_host(&tab.host(), &q).or_else(|| crate::web::google_hit(&q));
            if let Some(hit) = hit {
                if crate::chrome_debug::navigate(&tab, &hit.url).is_ok() {
                    set_route("here_search", 0);
                    crate::metrics::write("fast", serde_json::json!({ "route": "here_search", "site": tab.host() }));
                    let msg = format!("Searched {}.", hit.label);
                    shared.talk_push(format!("Tandem: {msg} (in the same tab)"));
                    return Ok(Some(msg));
                }
            }
        }
    }

    // "Let's talk": a live two-way conversation (talk.rs), when the Tandem server has live voice on.
    if crate::talk::is_start_command(&text) {
        set_route("live_voice", 0);
        if crate::talk::active() {
            return Ok(Some("We're already talking.".into()));
        }
        crate::hover::set_voice(app, shared, "live");
        return Ok(Some("Starting a live conversation.".into()));
    }

    // "Play Burna Boy on YouTube" (the first video, playing), "open the Microsoft Store and search for
    // WhatsApp": done here before the web-address routes, with no AI.
    if let Some(r) = crate::direct::early(&text) {
        set_route("direct", 0);
        crate::metrics::write("fast", serde_json::json!({ "route": "direct_early", "said": text.chars().take(120).collect::<String>(), "ok": r.is_ok() }));
        let msg = match &r { Ok(m) | Err(m) => m.clone() };
        shared.talk_push(format!("Tandem: {msg}"));
        return r.map(Some);
    }

    // "Open three tabs: github.com, wikipedia.org and youtube.com": each one opened, no AI.
    if let Some(hits) = crate::web::tab_list(&text) {
        let opened = hits.iter().filter(|h| crate::web::open_in("chrome.exe", &h.url).is_ok()).count();
        if opened == hits.len() {
            set_route("tabs", 0);
            crate::metrics::write("fast", serde_json::json!({ "route": "tabs", "count": opened }));
            let names: Vec<&str> = hits.iter().map(|h| h.label.as_str()).collect();
            let msg = format!("Opened {} tabs: {}.", opened, names.join(", "));
            shared.talk_push(format!("Tandem: {msg}"));
            return Ok(Some(msg));
        }
    }

    // "Open Chrome and search jollof rice": the search page, opened straight in that browser.
    if let Some(b) = crate::web::browser_search(&text) {
        if crate::web::open_in(b.exe, &b.hit.url).is_ok() {
            set_route("browser_search", 0);
            crate::metrics::write("fast", serde_json::json!({ "route": "browser_search", "said": text.chars().take(120).collect::<String>() }));
            let msg = format!("Opened {} in {}.", b.hit.label, b.browser);
            shared.talk_push(format!("Tandem: {msg}"));
            return Ok(Some(msg));
        }
    }

    // "Play the movie Obsession in my downloads", "double click Obsession" in File Explorer: the
    // file is found in the person's folders and opened in its own app, with no clicking.
    {
        let front = crate::input::info(crate::input::foreground()).map(|w| w.title).unwrap_or_default();
        if let Some(msg) = crate::fast::open_file(&text, &front) {
            set_route("open_file", 0);
            crate::metrics::write("fast", serde_json::json!({ "route": "open_file" }));
            crate::live::note(&format!("open file: {msg}"));
            shared.talk_push(format!("Tandem: {msg}"));
            return Ok(Some(msg));
        }
    }
    // "Open the Claude app", "open WhatsApp": an app installed on this PC comes before its website
    // when the name is exactly that app, or the person said "app".
    if let Some(name) = crate::live::open_target(&text) {
        let said_app = format!(" {} ", text.to_lowercase()).contains(" app ") || text.to_lowercase().trim_end_matches(['.', '!', '?']).ends_with(" app");
        let found = if said_app { crate::apps::find(name) } else { crate::apps::find_exact(name) };
        if let Some(found) = found {
            if let Ok(seen) = crate::apps::launch_and_wait(&found, Duration::from_millis(3000)) {
                set_route("open_app", 0);
                let _ = seen;
                crate::metrics::write("fast", serde_json::json!({ "route": "open_app", "app": found.name }));
                let msg = format!("Opened {}.", found.name);
                shared.talk_push(format!("Tandem: {msg}"));
                return Ok(Some(msg));
            }
        }
    }
    // "Search YouTube for X", "open github.com": just an address. No AI, no agent, no screen reading.
    if let Some(hit) = crate::web::url_for(&text) {
        if crate::web::open_url(&hit.url).is_ok() {
            set_route("url", 0);
            crate::metrics::write("fast", serde_json::json!({ "route": "url", "said": text.chars().take(120).collect::<String>() }));
            let msg = format!("Opened {}.", hit.label);
            shared.talk_push(format!("Tandem: {msg}"));
            return Ok(Some(msg));
        }
    }

    // App shortcuts said out loud ("cut here" in Premiere Pro), and teaching new ones.
    {
        let fg_now = shared.foreground.load(Ordering::SeqCst);
        if let Some(msg) = crate::macros::teach(fg_now, &text).or_else(|| crate::macros::run(fg_now, &text)) {
            set_route("macro", 0);
            crate::metrics::write("fast", serde_json::json!({ "route": "macro", "said": text.chars().take(80).collect::<String>() }));
            shared.talk_push(format!("Tandem: {msg}"));
            return Ok(Some(msg));
        }
        // A button the person showed Tandem in learn mode: "click split", or the name they gave it.
        if let Some(msg) = crate::teach::click_command(fg_now, &text) {
            set_route("taught", 0);
            crate::metrics::write("fast", serde_json::json!({ "route": "taught" }));
            shared.talk_push(format!("Tandem: {msg}"));
            return Ok(Some(msg));
        }
    }

    // "Type hello world": typed straight into the window you are in, no AI.
    if let Some(msg) = crate::fast::dictate(shared.foreground.load(Ordering::SeqCst), &text) {
        set_route("dictate", 0);
        crate::metrics::write("fast", serde_json::json!({ "route": "dictate", "words": text.split_whitespace().count() }));
        shared.talk_push(format!("Tandem: {msg}"));
        return Ok(Some(msg));
    }

    // "Close Calculator": closed right here, no AI (browsers excepted, so no tabs are lost).
    if let Some(msg) = crate::fast::close_all(&text) {
        set_route("close", 0);
        crate::metrics::write("fast", serde_json::json!({ "route": "close_all" }));
        shared.talk_push(format!("Tandem: {msg}"));
        return Ok(Some(msg));
    }
    if let Some(msg) = crate::fast::close_app(&text) {
        set_route("close", 0);
        crate::metrics::write("fast", serde_json::json!({ "route": "close", "said": text.chars().take(120).collect::<String>() }));
        shared.talk_push(format!("Tandem: {msg}"));
        return Ok(Some(msg));
    }
    // "Open Notepad", "launch the Microsoft Store": an installed app, opened here with no AI. Done
    // when its window shows, not when it has finished loading.
    if let Some(found) = crate::live::open_target(&text).and_then(crate::apps::find) {
        if let Ok(seen) = crate::apps::launch_and_wait(&found, Duration::from_millis(3000)) {
            set_route("open_app", 0);
            crate::metrics::write("fast", serde_json::json!({ "route": "open_app", "said": text.chars().take(120).collect::<String>(), "window": seen }));
            let msg = if seen { format!("Opened {}.", found.name) } else { format!("Opening {}.", found.name) };
            shared.talk_push(format!("Tandem: {msg}"));
            return Ok(Some(msg));
        }
    }
    // "Save this workflow as Morning news", "delete workflow Morning news" (saved in Supabase).
    if let Some(cmd) = crate::workflows::command(&text) {
        set_route("workflow", 0);
        return crate::workflows::run_command(&shared.cfg, cmd).map(Some);
    }
    // "Click Sign in", "press enter", "pick the sixth one", "scroll down", "go back": matched against
    // the controls in the window in front and done here, with no AI.
    if let Some(r) = crate::quick::run(shared, &text) {
        set_route("quick", 0);
        let msg = match &r { Ok(m) | Err(m) => m.clone() };
        shared.talk_push(format!("Tandem: {msg}"));
        return r.map(Some);
    }
    // A job that worked before, for exactly these words: its moves are done again, with no AI.
    if let Some(r) = crate::replay::run(shared, &text) {
        set_route("replay", 0);
        let msg = match &r { Ok(m) | Err(m) => m.clone() };
        shared.talk_push(format!("Tandem: {msg}"));
        return r.map(Some);
    }
    // Jobs Windows can do directly (a folder, the Windows version, a sum in Calculator, "open Notepad
    // and type ..."): done here, with no AI and no clicking through windows.
    if let Some(r) = crate::direct::run(&text) {
        set_route("direct", 0);
        crate::metrics::write("fast", serde_json::json!({ "route": "direct", "said": text.chars().take(120).collect::<String>(), "ok": r.is_ok() }));
        let msg = match &r { Ok(m) | Err(m) => m.clone() };
        shared.talk_push(format!("Tandem: {msg}"));
        return r.map(Some);
    }
    let said_short: String = text.chars().take(120).collect();
    // A plan drafted while you were still talking (draft.rs) is used when it was for these exact
    // words; otherwise the screen is read and the plan asked for now.
    let t_plan = std::time::Instant::now();
    let (plan, screen_ms, drafted) = match crate::draft::take(&text, Duration::from_secs(8)) {
        Some(Ok(p)) => (p, 0, true),
        _ => {
            let t_screen = std::time::Instant::now();
            let req = plan_request(shared, &text, previous);
            let screen_ms = crate::metrics::ms(t_screen);
            (brain::plan(&shared.cfg, &req)?, screen_ms, false)
        }
    };
    {
        let ask_ms = crate::metrics::ms(t_plan);
        set_route(if drafted { "ai_drafted" } else { "ai" }, ask_ms);
        crate::metrics::write(
            "plan",
            serde_json::json!({
                "said": said_short, "screen_ms": screen_ms, "ask_ms": ask_ms, "model_ms": plan.model_ms, "drafted": drafted,
                "from_speech_end_ms": crate::draft::since_speech_end(),
                "net_ms": plan.model_ms.map(|m| ask_ms.saturating_sub(m)),
                "agents": plan.agents.len(), "open": plan.open.is_some(),
            }),
        );
    }
    if shared.cancelled(run_id) {
        return Ok(None);
    }
    if !plan.say.is_empty() {
        shared.talk_push(format!("Tandem: {}", plan.say));
        // Agents are about to start: say what is happening. (A reply with no agents is spoken once,
        // when the job finishes.) Never talk while the microphone is open, or it would hear itself.
        if !plan.agents.is_empty() && !listening(shared) {
            crate::speak::say(&shared.cfg, &plan.say);
        }
    }
    let mut opened = false;
    if let Some(target) = plan
        .open
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        agents::open(target)?;
        opened = true;
    }
    if plan.agents.is_empty() {
        return Ok(Some(if !plan.say.is_empty() {
            plan.say
        } else if opened {
            "Opened.".into()
        } else {
            "Done.".into()
        }));
    }
    let n = plan.agents.len().min(ui::COLORS.len());
    if listening(shared) {
        ui::say(app, "agents", &plan.say);
    } else {
        ui::pill(app, "agents", plan.say.clone(), n);
    }
    // Every job gets its own id, so "good", Esc and corrections can be tied to its runs.
    let job_uid = crate::state::new_uid();
    shared.job_started(&job_uid);
    AGENT_RUNS.fetch_add(1, Ordering::SeqCst);
    let research = plan.agents.iter().any(|a| a.goal.trim_start().to_uppercase().starts_with("RESEARCH:"));
    crate::replay::arm(&text, if research { 0 } else { plan.agents.len() });
    let (ok, total, notes) = agents::run(app, shared, run_id, &job_uid, plan.agents);
    if ok == total && !shared.cancelled(run_id) {
        crate::replay::commit();
    } else {
        crate::replay::disarm();
    }
    if shared.cancelled(run_id) {
        return Ok(None);
    }
    shared.job_finished(&job_uid);
    // Report what actually happened, in the agents' own words, never a blanket "Done".
    let msg = if !notes.is_empty() {
        notes.join(" ")
    } else if ok == total {
        if total == 1 { "Done.".to_string() } else { format!("All {total} agents finished.") }
    } else {
        format!("{ok} of {total} agents finished.")
    };
    if ok < total {
        return Err(msg);
    }
    // Every agent finished: unless "you failed..." comes within 2 minutes, it counts as a success,
    // just as if the person had said "good".
    auto_success(shared, &job_uid);
    shared.talk_push(format!("Tandem: {msg}"));
    Ok(Some(msg))
}

/// How long a finished job waits for a correction before it counts as having worked.
const AUTO_OK_AFTER: Duration = Duration::from_secs(2 * 60);

/// Marks a finished job as worked once 2 minutes pass with no "good" and no correction. A correction
/// that comes later still saves and turns the job's runs to failed on the server.
fn auto_success(shared: &Arc<Shared>, job_uid: &str) {
    shared.await_ok(job_uid);
    let shared = Arc::clone(shared);
    let job_uid = job_uid.to_string();
    std::thread::spawn(move || {
        std::thread::sleep(AUTO_OK_AFTER);
        if !shared.take_auto_ok(&job_uid) {
            return;
        }
        brain::log(&shared.cfg, "feedback", serde_json::json!({ "job_uid": job_uid, "auto": true }), 15);
        crate::live::note("no correction within 2 minutes after the job finished, so it was saved as a success");
    });
}

/// Esc, the Stop button: every agent quits at its next step.
pub fn stop_all(app: &AppHandle, shared: &Shared) {
    // The jobs that were running are saved as failed (each agent saves its own run with the step it
    // was on), and the next sentence, if it explains what went wrong, is attached to the newest.
    shared.jobs_stopped();
    shared.run.fetch_add(1, Ordering::SeqCst);
    shared.answer(false);
    shared.busy.store(false, Ordering::SeqCst);
    shared.jobs.store(0, Ordering::SeqCst);
    ui::clear_agents(app);
    ui::pill(app, "idle", "", 0);
}

/// The words with punctuation taken off, lower case.
fn words_of(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'').to_string())
        .filter(|w| !w.is_empty())
        .collect()
}

/// "good", "good job", "good, thanks": the job that just finished worked. Only this raises
/// confidence in what was learned. "Good morning" is a greeting, not a rating.
fn is_good(text: &str) -> bool {
    let w = words_of(text);
    !w.is_empty()
        && w.len() <= 5
        && w[0] == "good"
        && !w.get(1).map_or(false, |x| matches!(x.as_str(), "morning" | "afternoon" | "evening" | "night" | "bye" | "day"))
}

/// "you failed at this step", "that was wrong": the person says the last job went wrong.
fn is_correction(text: &str) -> bool {
    let t = words_of(text).join(" ");
    [
        "you failed", "that failed", "it failed", "you got it wrong", "that was wrong", "that's wrong",
        "wrong step", "you did it wrong", "that's not right", "that is not right", "that didn't work",
        "it didn't work", "you messed up",
    ]
    .iter()
    .any(|p| t.starts_with(p) || t.contains(&format!(" {p}")))
}

/// After an Esc: does the next sentence sound like an explanation or a fix, rather than a new request?
fn sounds_like_fix(text: &str) -> bool {
    let t = format!(" {} ", words_of(text).join(" "));
    [
        " should ", " should've ", " shouldn't ", " next time ", " instead ", " you need to ", " you have to ",
        " you were supposed ", " it's in ", " it is in ", " it's under ", " it is under ", " because ",
        " wrong ", " didn't ", " don't ", " not that ", " the wrong ", " you missed ", " you forgot ",
    ]
    .iter()
    .any(|p| t.contains(p))
}

/// Feedback on the last job. Returns the short reply, or None when the words are a new request.
fn feedback(shared: &Shared, text: &str) -> Option<String> {
    let Some(last) = shared.last_job() else {
        // No job in this app session (the app was restarted, or the job was a while ago): a
        // correction is still saved, and the server attaches it to the most recent run it has.
        return orphan_correction(shared, text);
    };
    let age = last.ended.elapsed();
    if !last.stopped && age <= Duration::from_secs(5 * 60) && is_good(text) {
        shared.stop_awaiting_ok(&last.job_uid);
        // Already saved as a success when 2 minutes passed with no correction: not counted twice.
        if !shared.was_auto_ok(&last.job_uid) {
            brain::log(&shared.cfg, "feedback", serde_json::json!({ "job_uid": last.job_uid }), 15);
        }
        shared.forget_last_job();
        return Some("Noted, glad it worked.".into());
    }
    if age <= Duration::from_secs(30 * 60) && is_correction(text) {
        shared.stop_awaiting_ok(&last.job_uid);
        brain::log(
            &shared.cfg,
            "correction",
            serde_json::json!({ "job_uid": last.job_uid, "text": text, "attach": last.awaiting_reason }),
            30,
        );
        shared.forget_last_job();
        return Some("Got it. I'll remember that for next time.".into());
    }
    if age > Duration::from_secs(30 * 60) {
        return orphan_correction(shared, text);
    }
    if last.awaiting_reason {
        // Only the very next sentence after an Esc can be its reason.
        shared.reason_heard();
        if age <= Duration::from_secs(10 * 60) && sounds_like_fix(text) {
            brain::log(
                &shared.cfg,
                "correction",
                serde_json::json!({ "job_uid": last.job_uid, "text": text, "attach": true }),
                30,
            );
            return Some("Thanks, I'll remember that.".into());
        }
    }
    None
}

/// A correction with no recent job to go with it: saved with no job id, and the server links it
/// to the newest run it has stored (or to none).
fn orphan_correction(shared: &Shared, text: &str) -> Option<String> {
    if !is_correction(text) {
        return None;
    }
    brain::log(
        &shared.cfg,
        "correction",
        serde_json::json!({ "job_uid": serde_json::Value::Null, "text": text, "attach": false }),
        30,
    );
    Some("Got it. I'll remember that for next time.".into())
}
