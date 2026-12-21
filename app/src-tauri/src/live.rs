// Live listening: your voice streams to the speech service while you hold the key, and every
// command is acted on the moment it is complete, while you keep talking.
//
// "Open Notepad and type hello": Notepad opens as soon as "open Notepad and" has been heard,
// before you have finished the sentence. "Type hello" is handed over the moment it is final.
// Commands from one sentence run in the order you said them, so the second one can use what the
// first one opened.
use crate::state::Shared;
use crate::{apps, brain, flow, ui, voice};
use std::net::TcpStream;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use tauri::AppHandle;
use tungstenite::client::IntoClientRequest;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

/// Writes one line to %APPDATA%\Tandem\tandem.log so a failed live stream can be explained.
pub fn note(msg: &str) {
    // No server address, key, or service or model name goes into the log file.
    let msg = &crate::server::scrub(msg);
    eprintln!("Tandem: {msg}");
    use std::io::Write;
    let Some(dir) = std::env::var_os("APPDATA").map(|d| std::path::PathBuf::from(d).join("Tandem")) else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("tandem.log")) {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "[{secs}] {msg}");
    }
}

/// The listening session that is streaming live right now (0 = none).
static LIVE: AtomicU64 = AtomicU64::new(0);

/// The newest session whose final words someone has taken charge of.
static CLAIMED: AtomicU64 = AtomicU64::new(0);

/// Whoever claims a listening session first handles what was said in it: the live stream (once it
/// is connected) or the key release (when the stream never got going). Never both.
pub fn claim(session: u64) -> bool {
    CLAIMED.fetch_max(session, Ordering::SeqCst) < session
}

pub(crate) const URL: &str = "wss://api.deepgram.com/v1/listen?model=nova-3&encoding=linear16&sample_rate=16000&channels=1&interim_results=true&endpointing=200&utterance_end_ms=1000&smart_format=true&punctuate=true&vad_events=false";

/// Words that start a new command after "and" / "then".
const VERBS: [&str; 40] = [
    "open", "launch", "start", "run", "close", "type", "write", "search", "find", "look", "google",
    "go", "play", "pause", "click", "scroll", "show", "tell", "send", "make", "create", "download",
    "copy", "paste", "save", "delete", "read", "summarize", "summarise", "turn", "set", "put",
    "add", "move", "switch", "export", "check", "what", "who", "when",
];

/// Tries to stream. Returns false straight away if it can't (no token, no connection), so the
/// caller falls back to sending each phrase when you pause.
pub fn start(app: &AppHandle, shared: &Arc<Shared>, session: u64, tap: voice::LiveTap) -> bool {
    let token = match brain::voice_token(&shared.cfg) {
        Ok(t) => t,
        Err(e) => {
            note(&format!("live voice: no token ({e})"));
            ui::pill(app, "listening", format!("Listening… (live voice off: {e})"), 0);
            return false;
        }
    };
    let ws = match connect(&token) {
        Ok(ws) => ws,
        Err(e) => {
            note(&format!("live voice: could not connect ({e})"));
            ui::pill(app, "listening", format!("Listening… (live voice off: {e})"), 0);
            return false;
        }
    };
    if !claim(session) {
        // You let go before the stream was ready: the recording is sent the usual way.
        return false;
    }
    note("live voice: connected");
    LIVE.store(session, Ordering::SeqCst);
    let (tx, rx) = mpsc::channel::<(u64, String)>();
    {
        // Runs the commands of this session in the order they were said. A command queued before
        // "stop" or "no, don't..." is dropped.
        let app = app.clone();
        let shared = shared.clone();
        std::thread::spawn(move || {
            while let Ok((gen, cmd)) = rx.recv() {
                if gen < crate::fast::cancel_gen() {
                    continue;
                }
                flow::job_text(&app, &shared, cmd);
            }
        });
    }
    let run0 = shared.run_id();
    let app = app.clone();
    let shared = shared.clone();
    std::thread::spawn(move || {
        let mut s = Session {
            app,
            shared,
            session,
            run0,
            pending: String::new(),
            interim: String::new(),
            opened: Vec::new(),
            sent: 0,
            tx,
            heard: 0,
            started: Instant::now(),
            released: None,
        };
        s.pump(ws, tap);
        if LIVE.load(Ordering::SeqCst) == session {
            LIVE.store(0, Ordering::SeqCst);
        }
    });
    true
}

static NO_KEYTERMS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static NO_DIARIZE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `base` with keyterms added: words the speech service should listen out for (the wake word, the
/// names of installed apps), so "CapCut" is not heard as "cap cut" or "Tandem" as "tandem bike".
pub(crate) fn with_keyterms(base: &str, extra: &[String]) -> String {
    let mut url = base.to_string();
    // Your own words first (n8n, names you taught it), so they are never the ones cut off.
    let mut terms: Vec<String> = crate::vocab::keyterms(40);
    for t in extra.iter().cloned().chain(crate::apps::keyterms(40)) {
        if !terms.iter().any(|x| x.eq_ignore_ascii_case(&t)) {
            terms.push(t);
        }
    }
    for t in terms.iter().take(80) {
        let enc: String = t
            .bytes()
            .map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect();
        if !enc.is_empty() {
            url.push_str("&keyterm=");
            url.push_str(&enc);
        }
    }
    url
}

/// Connects with keyterms, and without them if the speech service refuses them (once refused,
/// they are not sent again).
pub(crate) fn connect_best(base: &str, extra: &[String], token: &str) -> Result<WebSocket<MaybeTlsStream<TcpStream>>, String> {
    // Speaker separation: each word says which voice said it, so other people talking nearby can be
    // told apart from you. Left off for good if the speech service refuses it.
    if !NO_DIARIZE.load(Ordering::SeqCst) && !base.contains("/v2/") {
        let with = format!("{base}&diarize=true");
        let url = if NO_KEYTERMS.load(Ordering::SeqCst) { with.clone() } else { with_keyterms(&with, extra) };
        match connect_to(&url, token) {
            Ok(ws) => return Ok(ws),
            Err(e) if e.contains("400") || e.contains("414") => {
                note("the speech service did not take speaker separation (diarize), going on without it");
                NO_DIARIZE.store(true, Ordering::SeqCst);
            }
            Err(e) => return Err(e),
        }
    }
    if !NO_KEYTERMS.load(Ordering::SeqCst) {
        match connect_to(&with_keyterms(base, extra), token) {
            Ok(ws) => return Ok(ws),
            Err(e) if e.contains("400") || e.contains("414") => {
                note("the speech service did not take the app names (keyterm), going on without them");
                NO_KEYTERMS.store(true, Ordering::SeqCst);
            }
            Err(e) => return Err(e),
        }
    }
    connect_to(base, token)
}

fn connect(token: &str) -> Result<WebSocket<MaybeTlsStream<TcpStream>>, String> {
    connect_best(URL, &[], token)
}

/// Opens a live stream to the speech service at `url` (always-on listening adds its own options).
pub(crate) fn connect_to(url: &str, token: &str) -> Result<WebSocket<MaybeTlsStream<TcpStream>>, String> {
    let mut req = url.into_client_request().map_err(|e| e.to_string())?;
    let auth = format!("Bearer {token}")
        .parse()
        .map_err(|_| "bad voice token".to_string())?;
    req.headers_mut().insert("Authorization", auth);
    let (mut ws, _) = tungstenite::connect(req).map_err(|e| e.to_string())?;
    // Short read timeouts let one thread both send audio and read words.
    let t = Some(Duration::from_millis(15));
    match ws.get_mut() {
        MaybeTlsStream::Plain(s) => {
            let _ = s.set_read_timeout(t);
        }
        MaybeTlsStream::NativeTls(s) => {
            let _ = s.get_ref().set_read_timeout(t);
        }
        _ => {}
    }
    Ok(ws)
}

struct Session {
    app: AppHandle,
    shared: Arc<Shared>,
    session: u64,
    /// Stop/Esc changes the run id: everything heard after that is dropped.
    run0: u64,
    /// Final words not yet handed over as a command.
    pending: String,
    /// The words being heard right now (may still change).
    interim: String,
    /// Commands already acted on early ("open notepad"), so the final words don't repeat them.
    opened: Vec<String>,
    /// How many commands were handed over or acted on.
    sent: usize,
    tx: mpsc::Sender<(u64, String)>,
    /// Results received from the service (for the log).
    heard: usize,
    /// When this live session started streaming (for the timing log).
    started: Instant,
    /// When you let go of the key.
    released: Option<Instant>,
}

impl Session {
    fn pump(&mut self, mut ws: WebSocket<MaybeTlsStream<TcpStream>>, tap: voice::LiveTap) {
        let mut closing: Option<Instant> = None;
        loop {
            let released = self.shared.listen.load(Ordering::SeqCst) != self.session;
            let pcm = tap.take_pcm16();
            if !pcm.is_empty() && ws.send(Message::Binary(pcm.into())).is_err() {
                note("live voice: could not send audio");
                break;
            }
            if released && closing.is_none() {
                // Key let go: send the last of the audio, then ask for the final words.
                std::thread::sleep(Duration::from_millis(60));
                let rest = tap.take_pcm16();
                if !rest.is_empty() {
                    let _ = ws.send(Message::Binary(rest.into()));
                }
                let _ = ws.send(Message::Text(r#"{"type":"CloseStream"}"#.into()));
                closing = Some(Instant::now());
                self.released = closing;
            }
            match ws.read() {
                Ok(Message::Text(t)) => self.on_message(t.as_str()),
                Ok(Message::Close(f)) => {
                    note(&format!("live voice: closed by the service {f:?}"));
                    break;
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(e))
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(e) => {
                    note(&format!("live voice: stream error ({e})"));
                    break;
                }
            }
            if closing.is_some_and(|t| t.elapsed() > Duration::from_millis(2500)) {
                break;
            }
            if self.shared.cancelled(self.run0) {
                // Esc: drop everything that was heard.
                self.pending.clear();
                break;
            }
        }
        // Whatever is left when you stop talking is the last command.
        let mut rest = std::mem::take(&mut self.pending);
        if !self.interim.trim().is_empty() {
            rest.push(' ');
            rest.push_str(self.interim.trim());
        }
        for c in split_commands(&rest) {
            self.dispatch(c);
        }
        let _ = ws.close(None);
        note(&format!("live voice: finished, {} results heard, {} commands", self.heard, self.sent));
        if self.sent == 0 {
            flow::settle(&self.app, &self.shared);
        }
    }

    fn on_message(&mut self, raw: &str) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) else {
            return;
        };
        match v.get("type").and_then(|t| t.as_str()) {
            Some("Results") => {
                self.heard += 1;
                if self.heard == 1 {
                    note("live voice: first words arrived");
                    crate::metrics::write(
                        "voice",
                        serde_json::json!({ "event": "first_words", "ms_since_start": crate::metrics::ms(self.started) }),
                    );
                }
            }
            Some("UtteranceEnd") => {
                self.flush_all();
                return;
            }
            _ => return,
        }
        let text = v
            .pointer("/channel/alternatives/0/transcript")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let is_final = v.get("is_final").and_then(|b| b.as_bool()).unwrap_or(false);
        let speech_final = v
            .get("speech_final")
            .and_then(|b| b.as_bool())
            .unwrap_or(false);
        if is_final {
            if !text.is_empty() {
                if !self.pending.is_empty() {
                    self.pending.push(' ');
                }
                self.pending.push_str(&text);
            }
            self.interim.clear();
        } else {
            self.interim = text;
        }

        // Show the words as you say them.
        let heard = format!("{} {}", self.pending, self.interim).trim().to_string();
        if !heard.is_empty() && flow::listening(&self.shared) {
            let tail: String = {
                let c: Vec<char> = heard.chars().collect();
                c[c.len().saturating_sub(70)..].iter().collect()
            };
            ui::pill(&self.app, "listening", format!("“{tail}”"), 0);
        }

        // While you are still talking: keep a plan drafted for the request in progress (draft.rs),
        // so it is ready the moment you stop. Nothing runs from it before the words are final.
        if let Some(last) = split_commands(&heard).last() {
            if open_target(last).is_none() {
                let c = crate::cleanup::clean(last);
                if speech_final {
                    crate::draft::start(&self.shared, &c);
                } else {
                    crate::draft::maybe_start(&self.shared, &c);
                }
            }
        }
        if speech_final {
            crate::draft::mark_speech_end();
        }

        // Open an app the moment its name is complete, even mid-sentence.
        self.open_early(&heard);

        // Hand over every command that is complete: all but the last, or all of them once you pause.
        let cmds = split_commands(&self.pending);
        let ready = if speech_final { cmds.len() } else { cmds.len().saturating_sub(1) };
        if ready > 0 {
            let rest: Vec<String> = cmds[ready..].to_vec();
            for c in cmds.into_iter().take(ready) {
                self.dispatch(c);
            }
            self.pending = rest.join(" and ");
        }
    }

    fn flush_all(&mut self) {
        let cmds = split_commands(&std::mem::take(&mut self.pending));
        for c in cmds {
            self.dispatch(c);
        }
    }

    /// "open notepad" heard and Notepad is an installed app with exactly that name: open it now.
    fn open_early(&mut self, heard: &str) {
        for c in split_commands(heard) {
            let key = norm(&c);
            if self.opened.contains(&key) {
                continue;
            }
            let Some(name) = open_target(&c) else { continue };
            // The words may still be growing ("open note" -> "open notepad"), so only an exact,
            // unambiguous installed app name counts.
            let Some(found) = apps::find_exact(name) else { continue };
            if apps::launch(&found).is_ok() {
                self.timed("open_early", &c);
                self.opened.push(key);
                self.sent += 1;
                self.shared.talk_push(format!("Person: {c}"));
                self.shared.talk_push(format!("Tandem: Opened {}.", found.name));
                ui::say(&self.app, "agents", &format!("Opening {}", found.name));
            }
        }
    }

    fn dispatch(&mut self, cmd: String) {
        let c = crate::cleanup::clean(&cmd);
        let c = c.trim().trim_end_matches(['.', ',', '!', '?']).trim().to_string();
        if c.split_whitespace().count() == 0 || is_filler(&c) {
            return;
        }
        // "stop", "never mind": stop what runs and drop what waits. "No, don't...": drop what waits.
        if crate::fast::is_stop(&c) {
            self.timed("stop", &c);
            crate::fast::cancel_queued();
            if self.shared.busy.load(std::sync::atomic::Ordering::SeqCst) {
                flow::stop_all(&self.app, &self.shared);
            }
            return;
        }
        if crate::fast::is_negation(&c) {
            self.timed("negation", &c);
            crate::fast::cancel_queued();
            ui::say(&self.app, "agents", "Cancelled what was waiting.");
            return;
        }
        let key = norm(&c);
        if let Some(i) = self.opened.iter().position(|k| *k == key) {
            // Already opened while you were talking.
            self.opened.remove(i);
            return;
        }
        self.sent += 1;
        // "Open CapCut" for an installed app needs no planning at all.
        if let Some(found) = open_target(&c).and_then(apps::find) {
            if apps::launch(&found).is_ok() {
                self.timed("open_app", &c);
                self.shared.talk_push(format!("Person: {c}"));
                self.shared.talk_push(format!("Tandem: Opened {}.", found.name));
                ui::say(&self.app, "agents", &format!("Opening {}", found.name));
                return;
            }
        }
        // "Search YouTube for X", "open github.com": opened right here, no AI call at all.
        if let Some(hit) = crate::web::url_for(&c) {
            if crate::web::open_url(&hit.url).is_ok() {
                self.timed("url", &c);
                self.shared.talk_push(format!("Person: {c}"));
                self.shared.talk_push(format!("Tandem: Opened {}.", hit.label));
                ui::say(&self.app, "agents", &format!("Opening {}", hit.label));
                return;
            }
        }
        self.timed("queued_for_planner", &c);
        let _ = self.tx.send((crate::fast::cancel_gen(), c));
    }
}

impl Session {
    /// One line in the timing log for a command handed over: how it was handled and when.
    fn timed(&self, route: &str, cmd: &str) {
        crate::metrics::write(
            "voice",
            serde_json::json!({
                "event": "command", "route": route, "said": cmd.chars().take(120).collect::<String>(),
                "ms_since_start": crate::metrics::ms(self.started),
                "ms_after_release": self.released.map(crate::metrics::ms),
            }),
        );
    }
}

fn norm(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn is_filler(c: &str) -> bool {
    matches!(
        norm(c).as_str(),
        "um" | "uh" | "and" | "then" | "okay" | "ok" | "so" | "yeah" | "hmm" | "and then" | "please"
    )
}

/// "open notepad", "please launch capcut" -> the app name. None for anything else.
pub(crate) fn open_target(cmd: &str) -> Option<&str> {
    let lower = cmd.to_lowercase();
    let mut start = 0usize;
    for lead in ["hey tandem ", "tandem ", "please ", "can you ", "could you ", "now "] {
        if lower[start..].starts_with(lead) {
            start += lead.len();
        }
    }
    for verb in ["open up ", "open ", "launch ", "start "] {
        if lower[start..].starts_with(verb) {
            let name = cmd.get(start + verb.len()..)?.trim();
            let name = name
                .trim_end_matches(['.', ',', '!', '?'])
                .trim_start_matches("the ")
                .trim_start_matches("The ")
                .trim_end_matches(" app")
                .trim();
            let joined = format!(" {} ", name.to_lowercase());
            if name.is_empty()
                || name.split_whitespace().count() > 4
                || joined.contains(" and ")
                || joined.contains(" then ")
            {
                return None;
            }
            return Some(name);
        }
    }
    None
}

/// Splits what was said into separate commands: "open notepad and type hello" -> two.
/// Only splits on "and"/"then" when a command word follows, so "type salt and pepper" stays one.
pub fn split_commands(text: &str) -> Vec<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut out: Vec<String> = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        let wl = norm(w);
        let ends_sentence = w.ends_with('.') || w.ends_with('?') || w.ends_with('!');
        let is_joiner = wl == "and" || wl == "then";
        if is_joiner && !cur.is_empty() {
            // Skip "and then", "then", "and also".
            let mut j = i + 1;
            while j < words.len() && matches!(norm(words[j]).as_str(), "then" | "also" | "and") {
                j += 1;
            }
            let next = words.get(j).map(|n| norm(n)).unwrap_or_default();
            let next_first = next.split_whitespace().next().unwrap_or("").to_string();
            // "open Chrome and search X", "open a new tab and search X" stay one job, so one agent
            // does it in that browser where you can watch, instead of a search opening elsewhere.
            let in_browser = {
                let c = format!(" {} ", norm(&cur.join(" ")));
                [" chrome ", " edge ", " firefox ", " brave ", " browser ", " tab "]
                    .iter()
                    .any(|b| c.contains(b))
            };
            if VERBS.contains(&next_first.as_str()) && !in_browser {
                out.push(cur.join(" "));
                cur.clear();
                i = j;
                continue;
            }
        }
        cur.push(w);
        if ends_sentence {
            out.push(cur.join(" "));
            cur.clear();
        }
        i += 1;
    }
    if !cur.is_empty() {
        out.push(cur.join(" "));
    }
    let pieces: Vec<String> = out
        .into_iter()
        .map(|s| s.trim().trim_end_matches(',').trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    join_leftovers(pieces)
}

/// Words a request or a question can start with (besides the joining verbs above).
const STARTS: &[&str] = &[
    "press", "clear", "erase", "hit", "pick", "choose", "select", "tap", "enter", "submit", "undo", "redo",
    "refresh", "reload", "minimize", "minimise", "maximize", "maximise", "zoom", "stop", "remove", "rename",
    "upload", "reply", "draft", "email", "translate", "explain", "remind", "record", "cut", "split", "render",
    "ripple", "lock", "sign", "log", "fill", "book", "call", "message", "text", "screenshot", "bring", "take",
    "get", "give", "list", "next", "back", "skip", "mute", "unmute", "quit", "exit", "dictate", "highlight",
    "use", "change", "show", "how", "why", "where", "which", "is", "are", "can", "could", "would", "will",
    "please", "do", "does", "did", "should", "what's", "whats", "no", "don't", "dont", "wait", "cancel",
    "never", "scratch", "hey", "tandem", "remy", "now", "okay", "ok", "also", "and", "then", "first",
];

/// A sentence that is not a request of its own ("This is the option.") belongs to the one before
/// it: it is joined on, so it never becomes a job by itself. After a search it is dropped, so the
/// search words stay as they were said.
fn join_leftovers(pieces: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in pieces {
        let first = norm(&p).split_whitespace().next().unwrap_or("").to_string();
        let own = VERBS.contains(&first.as_str()) || STARTS.contains(&first.as_str());
        let typing = out.last().is_some_and(|prev: &String| {
            let pv = norm(prev);
            ["type ", "write ", "dictate "].iter().any(|v| pv.starts_with(v)) && !VERBS.contains(&first.as_str())
        });
        match out.last_mut() {
            Some(prev) if !own || typing => {
                let pv = norm(prev);
                let searchy = ["search", "google", "look up", "find"].iter().any(|v| pv.starts_with(v));
                if !searchy {
                    prev.push(' ');
                    prev.push_str(&p);
                }
            }
            _ => out.push(p),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leftovers_join_the_sentence_before() {
        assert_eq!(split_commands("Search join page. This is the option."), vec!["Search join page."]);
        assert_eq!(split_commands("Type hello. How are you."), vec!["Type hello. How are you."]);
        assert_eq!(split_commands("Type hello there. The rest of it."), vec!["Type hello there. The rest of it."]);
        assert_eq!(split_commands("Open Notepad. Type hi."), vec!["Open Notepad.", "Type hi."]);
    }

    #[test]
    fn splits_on_command_words_only() {
        assert_eq!(
            split_commands("Open Notepad and type hello"),
            vec!["Open Notepad", "type hello"]
        );
        assert_eq!(
            split_commands("type salt and pepper"),
            vec!["type salt and pepper"]
        );
        assert_eq!(
            split_commands("open chrome and then search for cats"),
            vec!["open chrome and then search for cats"]
        );
        assert_eq!(
            split_commands("Open Notepad. Type hello."),
            vec!["Open Notepad.", "Type hello."]
        );
    }

    #[test]
    fn finds_open_targets() {
        assert_eq!(open_target("open Notepad"), Some("Notepad"));
        assert_eq!(open_target("please launch the CapCut app."), Some("CapCut"));
        assert_eq!(open_target("type hello"), None);
        assert_eq!(open_target("open chrome and search cats"), None);
    }
}
