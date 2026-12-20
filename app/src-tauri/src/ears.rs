//! Always-on listening. From the moment Tandem starts, the microphone stays on and a small
//! voice detector runs on this PC. It learns how loud the room is when nobody talks (fans, traffic,
//! the TV in the next room) and only counts sound clearly above that, lasting long enough to be
//! speech. Only then is the audio streamed to the speech service, from half a second before the
//! speech started until a moment after it stops. Silence and noise are never sent, which keeps
//! the speech bill down.
//!
//! What was said only counts as a request when it starts with the wake word ("Tandem, open
//! Notepad"), or comes within a few seconds of the last request. Everything else (other people,
//! a call, the TV) is ignored. Ums and stumbles are taken out first (cleanup.rs).
//!
//! Pause it from the tray, or by saying "Tandem, stop listening". Holding the Windows key works as
//! before, and while it is held this listener steps aside.
use crate::state::Shared;
use crate::{apps, brain, flow, live, ui, voice};
use std::collections::VecDeque;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::AppHandle;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

static PAUSED: AtomicBool = AtomicBool::new(false);
/// Flux could not be reached or refused this account: Nova-3 from here on.
static FLUX_BAD: AtomicBool = AtomicBool::new(false);
/// Deepgram Flux: speech recognition that ends a turn when you have finished speaking, and says a
/// moment earlier that you probably have (EagerEndOfTurn), so the plan can be drafted.
const FLUX_URL: &str = "wss://api.deepgram.com/v2/listen?model=flux-general-en&encoding=linear16&sample_rate=16000&eager_eot_threshold=0.6&eot_threshold=0.75";
static RUNNING: AtomicBool = AtomicBool::new(false);

/// 20 ms of 16 kHz audio.
const FRAME: usize = 320;
/// Half a second of 16-bit audio kept from before the speech started, so the first word is whole.
const PRE_ROLL_BYTES: usize = 16_000;
/// Speech in 7 of the last 15 frames (140 of 300 ms) starts a segment.
const START_FRAMES: usize = 7;
const WINDOW_FRAMES: usize = 15;
/// 0.9 s of quiet ends it.
const END_QUIET_FRAMES: usize = 45;
const MAX_SEGMENT: Duration = Duration::from_secs(45);
/// A transcript the service itself is unsure of is noise, not a request.
const MIN_CONFIDENCE: f64 = 0.35;

/// The wake word as said ("Remy"), for messages.
static WAKE: Mutex<String> = Mutex::new(String::new());

fn wake_name() -> String {
    WAKE.lock().ok().map(|w| w.clone()).filter(|w| !w.is_empty()).unwrap_or_else(|| "Remy".into())
}

pub fn paused() -> bool {
    PAUSED.load(Ordering::SeqCst)
}

pub fn set_paused(app: &AppHandle, p: bool) {
    PAUSED.store(p, Ordering::SeqCst);
    live::note(if p { "always listening: paused" } else { "always listening: on" });
    if p {
        ui::pill(app, "done", "Listening paused. Turn it back on from the tray, or hold the Windows key and say \"start listening\".", 0);
    } else {
        ui::pill(app, "done", format!("Listening. Start with \"{}\".", wake_name()), 0);
    }
}

/// "start listening" said or typed while paused (through the Windows key or the type box).
pub fn resume_command(app: &AppHandle, text: &str) -> Option<String> {
    let n = norm(text);
    let lead = format!("{} ", wake_name().to_lowercase());
    let n = n.strip_prefix(lead.as_str()).or_else(|| n.strip_prefix("tandem ")).unwrap_or(&n);
    if matches!(n, "start listening" | "resume listening" | "listen again" | "wake up" | "turn listening on") {
        set_paused(app, false);
        return Some(format!("Listening again. Start with \"{}\".", wake_name()));
    }
    None
}


/// "stop listening" said or typed through the Windows key or the type box.
pub fn pause_command(app: &AppHandle, text: &str) -> bool {
    let n = norm(text);
    let lead = format!("{} ", wake_name().to_lowercase());
    let n = n.strip_prefix(lead.as_str()).or_else(|| n.strip_prefix("tandem ")).unwrap_or(&n);
    if matches!(n, "stop listening" | "pause listening" | "stop listening to me" | "turn listening off") {
        set_paused(app, true);
        return true;
    }
    false
}

fn is_pause(cmd: &str) -> bool {
    matches!(
        norm(cmd).as_str(),
        "stop listening" | "pause listening" | "go to sleep" | "sleep" | "mute" | "mute yourself" | "stop listening to me"
            | "turn listening off"
    )
}

fn norm(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '\'' { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// What speech recognition often writes when you say "Tandem" quickly or quietly.
const TANDEM_SOUNDS: &[&str] = &[
    "tell them", "turn them", "tan them", "ten them", "tend them", "then them", "tam them", "tan dem", "tandum",
    "tanden", "tandom", "tandam", "tandems", "tamden", "tandon", "tandy", "random", "trying to", "tandum's",
];

/// What speech recognition often writes when you say "Remy".
const REMY_SOUNDS: &[&str] = &["remi", "rémi", "rémy", "ramy", "remmy", "rammy", "remy's", "romy", "rimi", "reamy", "raimi", "rimmy", "remie", "remey", "rammi", "re me"];

/// The known mishearings for a wake word, when there is a list for it.
fn sounds_like(wake: &str) -> &'static [&'static str] {
    match wake {
        "tandem" => TANDEM_SOUNDS,
        "remy" => REMY_SOUNDS,
        _ => &[],
    }
}

/// Words a request to Tandem usually starts with. A wake word that was only heard approximately
/// counts only when one of these follows it, so ordinary talk ("tell them I'm coming") is ignored.
const COMMAND_START: &[&str] = &[
    "open", "close", "quit", "exit", "type", "dictate", "search", "google", "go", "play", "pause", "stop", "start",
    "make", "write", "find", "show", "click", "scroll", "press", "minimize", "minimise", "maximize", "maximise",
    "switch", "run", "create", "take", "read", "save", "new", "add", "cut", "export", "undo", "redo", "copy",
    "paste", "select", "mute", "unmute", "what", "what's", "whats", "how", "who", "when", "where", "which", "why",
    "can", "could", "would", "will", "please", "look", "check", "send", "reply", "draft", "put", "move", "launch",
    "bring", "zoom", "help", "tell", "set", "change", "turn", "delete", "remove", "rename", "download", "upload",
    "skip", "next", "previous", "back", "refresh", "reload", "translate", "summarize", "summarise", "explain",
    "remind", "remember", "forget", "list", "is", "are", "do", "does", "give", "get", "lock", "sign", "log",
    "fill", "book", "call", "message", "email", "text", "record", "screenshot", "ripple", "split", "render",
];

fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + usize::from(ca != cb));
        }
        prev = cur;
    }
    prev[b.len()]
}

fn starts_command(rest: &[&str]) -> bool {
    rest.first().is_some_and(|w| COMMAND_START.contains(&norm(w).as_str()))
}

/// The wake word at the start ("Tandem, ...", "hey Tandem ..."): returns what comes after it.
/// The exact word always counts. A near miss ("tell them", "tandum") counts only when a request
/// follows it ("tell them open Notepad"), because speech recognition often mishears "Tandem".
fn after_wake(text: &str, wake: &str) -> Option<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut i = 0;
    while i < words.len().min(4) {
        let b = norm(words[i]);
        if b == wake || b == format!("{wake}'s") || b == format!("{wake}s") {
            return Some(words[i + 1..].join(" "));
        }
        // A near miss: one word close to the wake word, or a known mishearing of "tandem".
        let two = words.get(i + 1).map(|n| format!("{b} {}", norm(n)));
        let near1 = wake.chars().count() >= 4 && distance(&b, wake) <= 1;
        let sounds2 = two.as_deref().is_some_and(|t| sounds_like(wake).contains(&t));
        let sounds1 = sounds_like(wake).contains(&b.as_str());
        if near1 || sounds1 {
            if starts_command(&words[i + 1..]) {
                return Some(words[i + 1..].join(" "));
            }
        }
        if sounds2 && starts_command(&words[i + 2..]) {
            return Some(words[i + 2..].join(" "));
        }
        if !matches!(b.as_str(), "hey" | "hi" | "ok" | "okay" | "yo" | "so" | "and" | "now" | "oh") {
            return None;
        }
        i += 1;
    }
    None
}

/// Ignored speech that sounds like a request ("close this pop up"): worth a hint on screen.
fn looks_like_request(text: &str) -> bool {
    text.split_whitespace().take(4).any(|w| {
        let n = norm(w);
        ["open", "close", "type", "search", "play", "pause", "minimize", "maximize", "launch", "click", "scroll"].contains(&n.as_str())
    })
}

/// Makes quiet speech louder before it goes to the speech service, so you never have to shout.
fn amplify(pcm: &mut [u8], gain: f32) {
    if (gain - 1.0).abs() < 0.05 {
        return;
    }
    for c in pcm.chunks_exact_mut(2) {
        let v = f32::from(i16::from_le_bytes([c[0], c[1]])) * gain;
        let s = v.clamp(-32768.0, 32767.0) as i16;
        c.copy_from_slice(&s.to_le_bytes());
    }
}

/// How much to raise this stretch of speech: quiet voices up to 6 times, loud ones left alone.
fn gain_for(speech_rms: f32) -> f32 {
    if speech_rms <= 0.0 {
        return 1.0;
    }
    (0.07 / speech_rms).clamp(1.0, 6.0)
}

/// The local voice detector: a noise floor that follows the room, and speech as clearly louder
/// sound that lasts.
struct Vad {
    floor: f32,
    recent: VecDeque<bool>,
    quiet: usize,
    /// "mic_sensitivity" in config.json: 1 is normal, 2 hears quieter speech, 0.5 needs louder.
    sens: f32,
}

impl Vad {
    fn new(sens: f32) -> Self {
        Self { floor: 0.003, recent: VecDeque::with_capacity(WINDOW_FRAMES + 1), quiet: 0, sens: sens.clamp(0.25, 4.0) }
    }

    /// The level that counts as speech: well above the room's own noise, and never below a
    /// quiet speaking voice (about -48 dB), scaled by the sensitivity setting.
    fn bar(&self) -> f32 {
        (self.floor * 2.5).max(0.004) / self.sens
    }

    fn frame(&mut self, rms: f32) {
        let speech = rms > self.bar();
        if speech {
            self.quiet = 0;
        } else {
            self.quiet += 1;
            self.floor = (self.floor * 0.98 + rms * 0.02).clamp(0.0005, 0.05);
        }
        self.recent.push_back(speech);
        while self.recent.len() > WINDOW_FRAMES {
            self.recent.pop_front();
        }
    }

    fn started(&self) -> bool {
        self.recent.iter().filter(|s| **s).count() >= START_FRAMES
    }

    fn ended(&self) -> bool {
        self.quiet >= END_QUIET_FRAMES
    }

    fn reset(&mut self) {
        self.recent.clear();
        self.quiet = 0;
    }
}

fn frames_rms(pcm: &[u8]) -> Vec<f32> {
    pcm.chunks(FRAME * 2)
        .map(|c| {
            let n = c.len() / 2;
            if n == 0 {
                return 0.0;
            }
            let sum: f32 = c
                .chunks_exact(2)
                .map(|b| {
                    let v = f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0;
                    v * v
                })
                .sum();
            (sum / n as f32).sqrt()
        })
        .collect()
}

/// A short-lived key for the speech service, reused for 40 seconds.
fn token(shared: &Shared) -> Result<String, String> {
    static CACHE: Mutex<Option<(Instant, String)>> = Mutex::new(None);
    if let Ok(c) = CACHE.lock() {
        if let Some((t, k)) = c.as_ref() {
            if t.elapsed() < Duration::from_secs(40) {
                return Ok(k.clone());
            }
        }
    }
    let k = brain::voice_token(&shared.cfg)?;
    if let Ok(mut c) = CACHE.lock() {
        *c = Some((Instant::now(), k.clone()));
    }
    Ok(k)
}

/// A stream to the speech service: Flux when it is on and reachable (true), else Nova-3 (false).
fn connect(shared: &Shared) -> Result<(WebSocket<MaybeTlsStream<TcpStream>>, bool), String> {
    let tok = token(shared)?;
    if shared.cfg.flux && !FLUX_BAD.load(Ordering::SeqCst) {
        match live::connect_best(FLUX_URL, &extra_terms(shared), &tok) {
            Ok(ws) => return Ok((ws, true)),
            Err(e) => {
                live::note(&format!("always listening: Flux not available ({}), using Nova-3", e.chars().take(120).collect::<String>()));
                FLUX_BAD.store(true, Ordering::SeqCst);
            }
        }
    }
    Ok((live::connect_best(live::URL, &extra_terms(shared), &tok)?, false))
}

/// The wake word, so it is heard right (the installed apps' names are added by connect_best).
fn extra_terms(shared: &Shared) -> Vec<String> {
    let wake: String = shared.cfg.wake_word.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if wake.is_empty() { Vec::new() } else { vec![capital(&wake)] }
}

pub fn start(app: AppHandle, shared: Arc<Shared>) {
    if !shared.cfg.always_listen {
        live::note("always listening is off (\"always_listen\": false in config.json)");
        return;
    }
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Ok(mut w) = WAKE.lock() {
        *w = capital(shared.cfg.wake_word.trim());
    }
    // Requests run one after another, like the commands of one spoken sentence.
    let (tx, rx) = mpsc::channel::<(u64, String)>();
    {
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
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(2));
        let wake = shared.cfg.wake_word.trim().to_string();
        if !wake.is_empty() {
            ui::pill(&app, "done", format!("Listening. Start with \"{}\".", capital(&wake)), 0);
        }
        let mut ears = Ears { app, shared, tx, last_request: None, early_sent: 0, early_opened: Vec::new() };
        loop {
            if paused() {
                std::thread::sleep(Duration::from_millis(400));
                continue;
            }
            match voice::Recorder::start(|_| {}) {
                Ok(rec) => {
                    live::note("always listening: microphone on");
                    ears.listen(&rec);
                    let _ = rec.stop();
                }
                Err(e) => {
                    live::note(&format!("always listening: no microphone ({e}), trying again in 10 s"));
                    std::thread::sleep(Duration::from_secs(10));
                }
            }
        }
    });
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

struct Ears {
    app: AppHandle,
    shared: Arc<Shared>,
    tx: mpsc::Sender<(u64, String)>,
    last_request: Option<Instant>,
    /// Requests of the sentence being spoken that were already acted on (counted from the start).
    early_sent: usize,
    /// Apps opened while you were still saying the sentence ("open Chrome and ...").
    early_opened: Vec<String>,
}

impl Ears {
    /// Times to stay out of the way: the Windows key is held, or Tandem itself is talking.
    fn hold_off(&self) -> bool {
        flow::listening(&self.shared) || crate::speak::busy()
    }

    /// Listens until paused. Returns so the microphone can be closed.
    fn listen(&mut self, rec: &voice::Recorder) {
        let tap = rec.live_tap();
        let mut vad = Vad::new(self.shared.cfg.mic_sensitivity);
        let mut pre: VecDeque<u8> = VecDeque::with_capacity(PRE_ROLL_BYTES + 4096);
        let mut errors = 0u32;
        loop {
            if paused() {
                return;
            }
            std::thread::sleep(Duration::from_millis(30));
            rec.discard();
            let pcm = tap.take_pcm16();
            if self.hold_off() {
                pre.clear();
                vad.reset();
                continue;
            }
            if pcm.is_empty() {
                continue;
            }
            for r in frames_rms(&pcm) {
                vad.frame(r);
            }
            pre.extend(pcm.iter().copied());
            while pre.len() > PRE_ROLL_BYTES {
                pre.pop_front();
            }
            if !vad.started() {
                continue;
            }
            let head: Vec<u8> = pre.drain(..).collect();
            match self.segment(&tap, &mut vad, head) {
                Ok(text) => {
                    errors = 0;
                    if !text.trim().is_empty() {
                        self.heard(&text);
                    }
                }
                Err(e) => {
                    errors += 1;
                    live::note(&format!("always listening: {e}"));
                    // Offline or no key: wait longer each time instead of trying on every sound.
                    std::thread::sleep(Duration::from_secs(u64::from(errors.min(30))));
                }
            }
            vad.reset();
        }
    }

    /// Streams one stretch of speech and returns what was said ("" for noise).
    fn segment(&mut self, tap: &voice::LiveTap, vad: &mut Vad, head: Vec<u8>) -> Result<String, String> {
        let started = Instant::now();
        self.early_sent = 0;
        self.early_opened.clear();
        let (mut ws, flux) = connect(&self.shared)?;
        let connect_ms = crate::metrics::ms(started);
        // Quiet speech is raised (up to 6 times) before it is sent, from how loud the start was.
        let bar = vad.bar();
        let loud: Vec<f32> = frames_rms(&head).into_iter().filter(|r| *r > bar).collect();
        let gain = gain_for(if loud.is_empty() { 0.0 } else { loud.iter().sum::<f32>() / loud.len() as f32 });
        let mut head = head;
        amplify(&mut head, gain);
        let _ = ws.send(Message::Binary(head.into()));
        let mut finals: Vec<String> = Vec::new();
        let mut interim = String::new();
        let mut conf: Vec<f64> = Vec::new();
        let mut closing: Option<Instant> = None;
        // Flux said the turn is over: the words are final, no need to wait for silence.
        let mut turn_done = false;
        let mut end_ms: Option<u64> = None;
        loop {
            if closing.is_none() {
                let mut pcm = tap.take_pcm16();
                if !pcm.is_empty() {
                    for r in frames_rms(&pcm) {
                        vad.frame(r);
                    }
                    amplify(&mut pcm, gain);
                    if ws.send(Message::Binary(pcm.into())).is_err() {
                        break;
                    }
                }
                if turn_done {
                    let _ = ws.send(Message::Text(r#"{"type":"CloseStream"}"#.into()));
                    break;
                }
                if vad.ended() || started.elapsed() > MAX_SEGMENT || paused() || self.hold_off() {
                    let _ = ws.send(Message::Text(r#"{"type":"CloseStream"}"#.into()));
                    closing = Some(Instant::now());
                }
            }
            match ws.read() {
                Ok(Message::Text(t)) => {
                    let Ok(v) = serde_json::from_str::<serde_json::Value>(t.as_str()) else { continue };
                    match v.get("type").and_then(|x| x.as_str()) {
                        // Nova-3.
                        Some("Results") => {
                            let alt = v.pointer("/channel/alternatives/0");
                            let text = alt.and_then(|a| a.get("transcript")).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                            let c = alt.and_then(|a| a.get("confidence")).and_then(|x| x.as_f64());
                            if v.get("is_final").and_then(|b| b.as_bool()).unwrap_or(false) {
                                if !text.is_empty() {
                                    finals.push(text);
                                    if let Some(c) = c {
                                        conf.push(c);
                                    }
                                }
                                interim.clear();
                                // Requests already complete in what you said: done now, as you talk.
                                self.act_early(&finals.join(" "), true);
                                // A short pause: draft the plan now, while the silence is confirmed.
                                if v.get("speech_final").and_then(|b| b.as_bool()).unwrap_or(false) {
                                    self.draft(&finals.join(" "), true);
                                } else {
                                    self.draft(&finals.join(" "), false);
                                }
                            } else {
                                interim = text;
                                self.act_early(&format!("{} {}", finals.join(" "), interim), false);
                                // While you are still talking: keep a plan drafted for what you have
                                // said so far, so it is ready the moment you stop.
                                self.draft(&format!("{} {}", finals.join(" "), interim), false);
                            }
                        }
                        // Flux.
                        Some("TurnInfo") => {
                            let tr = v.get("transcript").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                            match v.get("event").and_then(|x| x.as_str()).unwrap_or("") {
                                "EagerEndOfTurn" => self.draft(&tr, true),
                                "TurnResumed" => crate::draft::drop_draft(),
                                "EndOfTurn" => {
                                    if !tr.is_empty() {
                                        let cs: Vec<f64> = v
                                            .get("words")
                                            .and_then(|w| w.as_array())
                                            .map(|ws| ws.iter().filter_map(|w| w.get("confidence").and_then(|c| c.as_f64())).collect())
                                            .unwrap_or_default();
                                        if !cs.is_empty() {
                                            conf.push(cs.iter().sum::<f64>() / cs.len() as f64);
                                        }
                                        finals.push(tr);
                                    }
                                    interim.clear();
                                    turn_done = true;
                                    end_ms = Some(crate::metrics::ms(started));
                                }
                                _ => {
                                    self.act_early(&tr, false);
                                    self.draft(&tr, false);
                                    interim = tr;
                                }
                            }
                        }
                        Some("Error") | Some("FatalError") => {
                            let why = v.get("description").or(v.get("message")).and_then(|x| x.as_str()).unwrap_or("").to_string();
                            live::note(&format!("always listening: the speech service said: {}", why.chars().take(160).collect::<String>()));
                            if flux {
                                FLUX_BAD.store(true, Ordering::SeqCst);
                            }
                            break;
                        }
                        _ => {}
                    }
                }
                Ok(Message::Close(_)) => break,
                Ok(_) => {}
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(_) => break,
            }
            if closing.is_some_and(|t| t.elapsed() > Duration::from_millis(2000)) {
                break;
            }
        }
        let _ = ws.close(None);
        crate::draft::mark_speech_end();
        if !interim.trim().is_empty() {
            finals.push(std::mem::take(&mut interim));
        }
        let text = finals.join(" ");
        let avg = if conf.is_empty() { 1.0 } else { conf.iter().sum::<f64>() / conf.len() as f64 };
        crate::metrics::write(
            "ears",
            serde_json::json!({
                "event": "segment", "model": if flux { "flux" } else { "nova-3" }, "ms": crate::metrics::ms(started),
                "connect_ms": connect_ms, "end_of_turn_ms": end_ms, "gain": gain,
                "words": text.split_whitespace().count(), "confidence": avg,
            }),
        );
        if avg < MIN_CONFIDENCE {
            if !text.trim().is_empty() {
                let short: String = text.chars().take(120).collect();
                live::note(&format!("always listening: dropped, the speech service was unsure ({avg:.2}): {short}"));
            }
            return Ok(String::new());
        }
        Ok(text)
    }

    /// The request in `raw`, if it is one for Tandem (wake word, or a follow-up): what comes
    /// after the wake word, cleaned of ums.
    fn command_of(&self, raw: &str) -> Option<String> {
        let text = crate::cleanup::clean(raw);
        if text.split_whitespace().count() == 0 {
            return None;
        }
        let wake = norm(&self.shared.cfg.wake_word);
        let follow = self
            .last_request
            .is_some_and(|t| t.elapsed() < Duration::from_secs(self.shared.cfg.follow_up_secs));
        let cmd = if wake.is_empty() {
            text
        } else {
            match after_wake(&text, &wake) {
                Some(rest) => rest,
                None if follow => text,
                None => return None,
            }
        };
        let cmd = cmd.trim().trim_matches(|c: char| matches!(c, ',' | '.' | '!' | '?' | ':')).trim().to_string();
        if cmd.is_empty() { None } else { Some(cmd) }
    }

    /// Acts while you are still talking. Each request that is complete in the words already final
    /// ("open Chrome" in "open Chrome and search ...") runs at once when it only opens an app or a
    /// page; anything else (typing, closing, sending) waits for the end of the sentence, and so
    /// does everything after it, so requests keep their order. An app named in the request being
    /// spoken ("open Notepad...") is opened the moment its name is complete.
    fn act_early(&mut self, so_far: &str, stable: bool) {
        let Some(cmd) = self.command_of(so_far) else { return };
        if is_pause(&cmd) || crate::fast::is_stop(&cmd) || crate::fast::is_negation(&cmd) {
            return;
        }
        let cmds = live::split_commands(&cmd);
        if stable {
            while self.early_sent + 1 < cmds.len() {
                let c = cmds[self.early_sent].trim().trim_end_matches(['.', ',', '!', '?']).trim().to_string();
                let safe = live::open_target(&c).is_some() || crate::web::url_for(&c).is_some();
                if !safe {
                    break;
                }
                self.early_sent += 1;
                self.last_request = Some(Instant::now());
                if self.early_opened.contains(&norm(&c)) {
                    continue;
                }
                crate::metrics::write("fast", serde_json::json!({ "route": "early", "from": "ears", "said": c }));
                self.dispatch(c);
            }
        }
        // The request being spoken names an installed app exactly: open it now.
        if let Some(last) = cmds.get(self.early_sent) {
            let last = last.trim().trim_end_matches(['.', ',', '!', '?']).trim().to_string();
            let key = norm(&last);
            if !self.early_opened.contains(&key) {
                if let Some(found) = live::open_target(&last).and_then(apps::find_exact) {
                    if apps::launch(&found).is_ok() {
                        self.last_request = Some(Instant::now());
                        self.early_opened.push(key);
                        self.shared.talk_push(format!("Tandem: Opened {}.", found.name));
                        ui::say(&self.app, "agents", &format!("Opening {}", found.name));
                        crate::metrics::write("fast", serde_json::json!({ "route": "early_open", "from": "ears", "app": found.name }));
                    }
                }
            }
        }
    }

    /// You have probably finished: draft the plan now (draft.rs), for a single request that will
    /// go to the planner. Nothing is done on screen until the words are final.
    fn draft(&self, raw: &str, now: bool) {
        let Some(cmd) = self.command_of(raw) else { return };
        if is_pause(&cmd) || live::split_commands(&cmd).len() != 1 || live::open_target(&cmd).is_some() {
            return;
        }
        let fg = crate::input::foreground();
        if fg != 0 && !crate::input::is_own(fg) {
            self.shared.foreground.store(fg, Ordering::SeqCst);
        }
        if now {
            crate::draft::start(&self.shared, &cmd);
        } else {
            crate::draft::maybe_start(&self.shared, &cmd);
        }
    }

    /// What was heard: a request for Tandem, or talk that isn't for it.
    fn heard(&mut self, raw: &str) {
        let text = crate::cleanup::clean(raw);
        if text.split_whitespace().count() == 0 {
            return;
        }
        let wake = norm(&self.shared.cfg.wake_word);
        let follow = self
            .last_request
            .is_some_and(|t| t.elapsed() < Duration::from_secs(self.shared.cfg.follow_up_secs));
        let (addressed, cmd) = if wake.is_empty() {
            (true, text.clone())
        } else {
            match after_wake(&text, &wake) {
                Some(rest) => (true, rest),
                None => (follow, text.clone()),
            }
        };
        let short: String = text.chars().take(120).collect();
        crate::metrics::write(
            "ears",
            serde_json::json!({ "event": "heard", "for_tandem": addressed, "follow_up": follow && !wake.is_empty(), "said": short }),
        );
        if !addressed {
            let raw_short: String = raw.chars().take(120).collect();
            if raw_short.trim() == short.trim() {
                live::note(&format!("always listening: not for Tandem, ignored: {short}"));
            } else {
                live::note(&format!("always listening: not for Tandem, ignored: {short} (heard as: {raw_short})"));
            }
            // It sounded like a request: say how to make Tandem act on it.
            if looks_like_request(&text) {
                let w = capital(&self.shared.cfg.wake_word);
                ui::pill(&self.app, "done", format!("I heard \"{short}\". Start with \"{w}\" so I know it's for me."), 0);
            }
            return;
        }
        self.last_request = Some(Instant::now());
        // The window you are working in now (the Windows key path records it on key press).
        let fg = crate::input::foreground();
        if fg != 0 && !crate::input::is_own(fg) {
            self.shared.foreground.store(fg, Ordering::SeqCst);
        }
        let cmd = cmd.trim().trim_matches(|c: char| matches!(c, ',' | '.' | '!' | '?' | ':')).trim().to_string();
        if cmd.is_empty() {
            ui::pill(&self.app, "listening", "I'm listening…", 0);
            return;
        }
        if is_pause(&cmd) {
            set_paused(&self.app, true);
            return;
        }
        if crate::fast::is_stop(&cmd) {
            crate::fast::cancel_queued();
            if self.shared.busy.load(Ordering::SeqCst) {
                flow::stop_all(&self.app, &self.shared);
            }
            ui::pill(&self.app, "done", "Stopped.", 0);
            return;
        }
        if crate::fast::is_negation(&cmd) {
            crate::fast::cancel_queued();
            ui::pill(&self.app, "done", "Cancelled what was waiting.", 0);
            return;
        }
        // What was already done while you talked is not done twice.
        let rest: Vec<String> = live::split_commands(&cmd)
            .into_iter()
            .skip(self.early_sent)
            .filter(|c| !self.early_opened.contains(&norm(c.trim().trim_end_matches(['.', ',', '!', '?']))))
            .collect();
        self.early_sent = 0;
        self.early_opened.clear();
        if rest.is_empty() {
            return;
        }
        ui::pill(&self.app, "thinking", format!("“{}”", rest.join(", then ")), 0);
        for c in rest {
            self.dispatch(c);
        }
    }

    fn dispatch(&mut self, cmd: String) {
        let c = cmd.trim().trim_end_matches(['.', ',', '!', '?']).trim().to_string();
        if c.split_whitespace().count() == 0 || live::is_filler(&c) {
            return;
        }
        // An installed app or a website: opened right here, no AI.
        if let Some(found) = live::open_target(&c).and_then(apps::find) {
            if apps::launch(&found).is_ok() {
                self.shared.talk_push(format!("Person: {c}"));
                self.shared.talk_push(format!("Tandem: Opened {}.", found.name));
                ui::say(&self.app, "agents", &format!("Opening {}", found.name));
                crate::metrics::write("fast", serde_json::json!({ "route": "open_app", "from": "ears", "said": c }));
                return;
            }
        }
        if let Some(hit) = crate::web::url_for(&c) {
            if crate::web::open_url(&hit.url).is_ok() {
                self.shared.talk_push(format!("Person: {c}"));
                self.shared.talk_push(format!("Tandem: Opened {}.", hit.label));
                ui::say(&self.app, "agents", &format!("Opening {}", hit.label));
                crate::metrics::write("fast", serde_json::json!({ "route": "url", "from": "ears", "said": c }));
                return;
            }
        }
        let _ = self.tx.send((crate::fast::cancel_gen(), c));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_word_at_the_start_only() {
        assert_eq!(after_wake("Tandem, open Notepad", "tandem").as_deref(), Some("open Notepad"));
        assert_eq!(after_wake("hey Tandem open Notepad", "tandem").as_deref(), Some("open Notepad"));
        assert_eq!(after_wake("I told Tandem to wait", "tandem"), None);
        assert_eq!(after_wake("open Notepad", "tandem"), None);
    }

    #[test]
    fn noise_floor_ignores_steady_hum() {
        let mut v = Vad::new(1.0);
        for _ in 0..200 {
            v.frame(0.006);
        }
        assert!(!v.started());
        for _ in 0..12 {
            v.frame(0.2);
        }
        assert!(v.started());
    }
}
