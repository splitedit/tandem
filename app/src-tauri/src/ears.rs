//! Always-on listening. From the moment Tandem starts, the microphone stays on and a small
//! voice detector runs on this PC. It learns how loud the room is when nobody talks (fans, traffic,
//! the TV in the next room) and only counts sound clearly above that, lasting long enough to be
//! speech. Only then is the audio streamed to the speech service, from half a second before the
//! speech started until a moment after it stops. Silence and noise are never sent, which keeps
//! the speech bill down. The stream itself stays open between requests (a small "KeepAlive" every
//! few seconds), so nothing waits for a new connection when you start talking.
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
/// Until when (ms clock) Tandem keeps listening without the wake word because a job just finished.
static AWAKE_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static AWAKE_SECS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(120);

/// A job just finished: whatever you say next for a while counts as a request, no wake word needed.
pub fn keep_awake() {
    let until = crate::metrics::now_ms() + AWAKE_SECS.load(Ordering::SeqCst) * 1000;
    AWAKE_MS.fetch_max(until, Ordering::SeqCst);
}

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
/// A stretch of sound the speech service finds no word in for this long is noise: it ends there.
const NO_WORDS_GIVE_UP: Duration = Duration::from_millis(2500);
/// The open stream gets a KeepAlive this often while nobody talks (the service closes a stream
/// that has been silent for 10 s).
const KEEP_ALIVE: Duration = Duration::from_secs(4);
/// At most 30 s of a request's audio is kept for Whisper's final listen (16 kHz, 16-bit).
const MAX_AUDIO: usize = 30 * 32_000;

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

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
        ui::pill(app, "done", format!("Listening. Just say what you need, or start with \"{}\".", wake_name()), 0);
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

/// Two-word mishearings of the wake word that count only at the very start of what you said,
/// before a request ("let me open Chrome" for "Remy, open Chrome").
fn lead_sounds(wake: &str) -> &'static [&'static str] {
    match wake {
        "remy" => &["let me", "let's me", "lemme"],
        _ => &[],
    }
}

/// Words that may come before the wake word without making it talk to someone else.
fn is_lead_filler(w: &str) -> bool {
    matches!(w, "hey" | "hi" | "ok" | "okay" | "yo" | "so" | "and" | "now" | "oh" | "yes" | "yeah" | "um" | "uh")
}

/// The wake word near the start ("Remy, ...", "hey Remy ...", "Yes. It's you, Remy. Search ..."):
/// returns what comes after it. It is looked for in the first six words. At the very start the
/// exact word always counts; later on, or when it was only heard approximately ("Remi", "let me"),
/// it counts only when a request follows it ("... Remy, open Notepad"), so ordinary talk ("I told
/// Remy to wait") is ignored.
fn after_wake(text: &str, wake: &str) -> Option<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut lead = true;
    for i in 0..words.len().min(6) {
        let b = norm(words[i]);
        let rest1 = &words[i + 1..];
        let exact = b == wake || b == format!("{wake}'s") || b == format!("{wake}s");
        if exact && (lead || starts_command(rest1)) {
            return Some(rest1.join(" "));
        }
        let near1 = wake.chars().count() >= 4 && distance(&b, wake) <= 1;
        let sounds1 = sounds_like(wake).contains(&b.as_str());
        if (near1 || sounds1) && starts_command(rest1) {
            return Some(rest1.join(" "));
        }
        if let Some(n) = words.get(i + 1) {
            let two = format!("{b} {}", norm(n));
            let rest2 = &words[i + 2..];
            let heard2 = sounds_like(wake).contains(&two.as_str()) || (lead && lead_sounds(wake).contains(&two.as_str()));
            if heard2 && starts_command(rest2) {
                return Some(rest2.join(" "));
            }
        }
        if !is_lead_filler(&b) {
            lead = false;
        }
    }
    None
}

/// Verbs a request to Tandem starts with when it is said with no wake word ("open Chrome",
/// "search jollof rice"). Questions and ordinary talk don't start this way.
const ACT_VERBS: &[&str] = &[
    "open", "launch", "start", "close", "quit", "exit", "search", "google", "type", "dictate", "play", "pause",
    "mute", "unmute", "skip", "scroll", "click", "minimize", "minimise", "maximize", "maximise", "zoom", "undo",
    "redo", "copy", "paste", "refresh", "reload", "screenshot", "save", "go", "switch", "create", "make", "write",
    "send", "find", "show", "set", "turn", "take", "download", "upload", "rename", "delete", "move", "translate",
    "summarize", "summarise", "draft", "reply", "look", "bring", "run", "stop", "email", "record", "export",
    "cut", "split", "render", "ripple", "select", "add", "remove", "lock", "press", "clear", "erase",
];

/// More request verbs that count only after the wake word, in the awake window or just after a
/// request ("press enter", "pick the sixth one"). Said cold, they are too common in ordinary talk.
const AWAKE_VERBS: &[&str] = &[
    "hit", "pick", "choose", "tap", "enter", "submit", "check", "uncheck", "highlight", "fill", "accept",
    "use", "change", "next", "back", "skip", "read", "tell", "explain", "put", "give", "get", "list", "remind",
    "call", "message", "text", "book", "sign", "log", "upload", "empty", "delete", "rename", "replace",
];

/// A sentence shaped like a request with no wake word: (verb, the words after it). It must start
/// with a request verb (after "please", "can you" and the like), be at most 25 words, and not be a
/// plain question ("Did you close it?").
fn command_shape(text: &str) -> Option<(String, String)> {
    shape(text, false)
}

/// Like `command_shape`; with `awake` set, the wider verb list counts and "go" may go anywhere
/// ("go up to the YouTube tab").
fn shape(text: &str, awake: bool) -> Option<(String, String)> {
    shape_at(text, awake).map(|(_, v, rest)| (v, rest))
}

/// The request verb's word position, the verb and the words after it.
fn shape_at(text: &str, awake: bool) -> Option<(usize, String, String)> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() || words.len() > 25 {
        return None;
    }
    let mut i = 0;
    let mut polite = false;
    while i < words.len() {
        let w = norm(words[i]);
        let two = words.get(i + 1).map(|n| format!("{w} {}", norm(n))).unwrap_or_default();
        if matches!(two.as_str(), "can you" | "could you" | "would you" | "will you") {
            polite = true;
            i += 2;
            continue;
        }
        if matches!(
            w.as_str(),
            "please" | "now" | "okay" | "ok" | "so" | "and" | "then" | "also" | "just" | "hey" | "um" | "uh" | "no"
                | "yes" | "yeah" | "alright" | "right" | "first" | "oh"
        ) {
            i += 1;
            continue;
        }
        break;
    }
    if !polite && text.trim_end().ends_with('?') {
        return None;
    }
    let v = norm(words.get(i)?);
    if !ACT_VERBS.contains(&v.as_str()) && !(awake && AWAKE_VERBS.contains(&v.as_str())) {
        return None;
    }
    // Said cold, "go" only as "go to ..." or "go back".
    let rest = words[i + 1..].join(" ");
    if v == "go" && !awake && !(norm(&rest).starts_with("to ") || norm(&rest).starts_with("back")) {
        return None;
    }
    Some((i, v, rest))
}

/// The request inside talk around it: "No. No. Go back on YouTube tab." -> "Go back on YouTube tab.",
/// "You can see the sixth option. Click on join glitch." -> "Click on join glitch." It starts at the
/// first sentence shaped like a request, from its verb, and keeps everything after it.
fn request_part(text: &str, awake: bool) -> Option<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut start = 0usize;
    let mut sentences = 0usize;
    while start < words.len() && sentences < 8 {
        let tail = words[start..].join(" ");
        if let Some((at, _, _)) = shape_at(&tail, awake) {
            return Some(words[start + at..].join(" "));
        }
        // On to the next sentence.
        match words[start..].iter().position(|w| w.ends_with(['.', '!', '?', ','])) {
            Some(p) => start += p + 1,
            None => break,
        }
        sentences += 1;
    }
    None
}

/// A short request that is clearly complete ("click Sign in", "Remy, press enter"), so the end of
/// speech can be called sooner. Not when the last word leads on ("click the", "open Chrome and").
fn short_command_done(text: &str) -> bool {
    let t = crate::cleanup::clean(text);
    let n = norm(&t);
    let words: Vec<&str> = n.split_whitespace().collect();
    if words.is_empty() || words.len() > 8 {
        return false;
    }
    let last = *words.last().unwrap_or(&"");
    if matches!(last, "and" | "then" | "the" | "a" | "an" | "on" | "to" | "in" | "of" | "for" | "with" | "click" | "press" | "type" | "search" | "open" | "my" | "this" | "that" | "remy" | "tandem") {
        return false;
    }
    let body = after_wake(&t, &norm(&wake_name())).unwrap_or(t.clone());
    shape(&body, true).is_some_and(|(v, rest)| !matches!(v.as_str(), "type" | "write" | "dictate" | "search" | "google" | "send" | "email" | "reply") && !rest.trim().is_empty())
        || is_small_talk(&body)
}

/// "Remy, sleep", "that's all": the awake window ends.
fn is_sleep(cmd: &str) -> bool {
    matches!(
        norm(cmd).as_str(),
        "sleep" | "go to sleep" | "that's all" | "thats all" | "that's it" | "thats it" | "nothing else" | "you can sleep" | "rest"
    )
}

/// Whisper's known inventions on short or quiet audio: never taken as your words.
const WHISPER_INVENTIONS: &[&str] = &[
    "thank you", "thank you so much", "thanks for watching", "thank you for watching", "thanks for watching and see you next time",
    "please subscribe", "subscribe", "like and subscribe", "bye", "bye bye", "you", "peace", "the end", "thank you very much",
];

/// True when Whisper's words are one of its known inventions, or end with one that the live
/// words don't have ("Thank you for watching!").
fn is_invention(whisper: &str, live: &str) -> bool {
    let w = norm(whisper);
    let l = norm(live);
    WHISPER_INVENTIONS.iter().any(|x| w == *x || (w.ends_with(x) && x.split(' ').count() > 1 && !l.contains(x)))
}

/// Where the words of a search or of typing start in `text` (after "search for ", "type "...),
/// as a byte position, with the verb found. Only for plain (ASCII-case) text.
fn payload_at(text: &str) -> Option<(usize, &'static str)> {
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        return None;
    }
    let mut best: Option<(usize, &'static str)> = None;
    for verb in ["search for ", "search ", "google ", "look up ", "type ", "dictate ", "write "] {
        let mut from = 0;
        while let Some(i) = lower[from..].find(verb) {
            let at = from + i;
            let starts_word = at == 0 || !lower.as_bytes()[at - 1].is_ascii_alphanumeric();
            if starts_word {
                if best.map_or(true, |(b, _)| at < b) {
                    best = Some((at, verb));
                }
                break;
            }
            from = at + verb.len();
        }
    }
    best.map(|(at, verb)| (at + verb.len(), verb))
}

/// The live words with only their search or typed words taken from Whisper, which hears names
/// and food ("jollof rice") better. None: keep the live words as they are.
fn merge_whisper(live: &str, whisper: &str) -> Option<String> {
    if is_invention(whisper, live) {
        return None;
    }
    let (l_at, l_verb) = payload_at(live)?;
    let (w_at, w_verb) = payload_at(whisper)?;
    if l_verb.trim() != w_verb.trim() && !(l_verb.starts_with("search") && w_verb.starts_with("search")) {
        return None;
    }
    let tail = whisper[w_at..].trim();
    if tail.is_empty() || is_invention(tail, &live[l_at..]) {
        return None;
    }
    // Whisper's tail can't be much longer than what was said live.
    let (lt, wt) = (live[l_at..].split_whitespace().count(), tail.split_whitespace().count());
    if wt > lt * 2 + 3 {
        return None;
    }
    Some(format!("{}{}", &live[..l_at], tail))
}

/// Small talk: not a request even in the awake window ("thank you", "can you hear me").
fn is_small_talk(cmd: &str) -> bool {
    let n = norm(cmd);
    matches!(
        n.as_str(),
        "thank you" | "thanks" | "thank you so much" | "thanks a lot" | "oh" | "ok" | "okay" | "peace" | "cool" | "nice"
            | "great" | "alright" | "all right" | "yes" | "yeah" | "yep" | "no" | "hmm" | "wow" | "bye" | "good"
            | "hello" | "hi" | "hey" | "so" | "like" | "right" | "sure" | "fine" | "good job" | "well done"
    ) || n.starts_with("can you hear me")
        || n.starts_with("did you hear")
        || n.starts_with("you hear me")
        || n.starts_with("can you hear")
        || n.starts_with("do you hear")
        || n == "hello can you hear me"
        || n == "are you awake"
        || n.starts_with("are you there")
        || n.starts_with("are you listening")
        || n.starts_with("do you hear me")
}

/// "I didn't say write a new one, I said copy the one before": the request after "I said" or
/// "I meant", which replaces the last one.
fn correction(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        return None;
    }
    let mut at: Option<usize> = None;
    for m in ["i said ", "i meant ", "i mean "] {
        if let Some(i) = lower.rfind(m) {
            let starts_word = i == 0 || !lower.as_bytes()[i - 1].is_ascii_alphanumeric();
            if starts_word && at.map_or(true, |a| i + m.len() > a) {
                at = Some(i + m.len());
            }
        }
    }
    let rest = text[at?..].trim().trim_end_matches(['.', '!', '?', ',']).trim();
    command_shape(rest).map(|_| rest.to_string())
}

/// A stretch of speech that stopped mid-sentence ("Remy, open", "I just need to make"): no full
/// stop, question mark or exclamation mark at the end. It waits for what you say next.
fn unfinished(text: &str) -> bool {
    let t = text.trim_end();
    !t.is_empty() && !t.ends_with(['.', '!', '?'])
}

/// "Stop", "cancel", "wait" at the start of what is being said: everything running stops at once.
fn is_interrupt(text: &str, wake: &str) -> bool {
    let n = norm(text);
    let mut words = n.split_whitespace().peekable();
    while let Some(w) = words.peek() {
        if *w == wake || matches!(*w, "no" | "hey" | "okay" | "ok") {
            words.next();
        } else {
            break;
        }
    }
    matches!(words.next(), Some("stop" | "cancel" | "wait" | "abort" | "halt"))
}

/// A question that is likely for Tandem ("what's the weather in Lagos") rather than a few words
/// to someone else ("who is Charles?"): at least four words.
fn real_question(cmd: &str) -> bool {
    let n = norm(cmd);
    let first = n.split_whitespace().next().unwrap_or("");
    let asks = cmd.trim_end().ends_with('?')
        || matches!(first, "what" | "what's" | "whats" | "how" | "who" | "when" | "where" | "why" | "which" | "is" | "are" | "can" | "could" | "does" | "do" | "did" | "should" | "would" | "will");
    asks && n.split_whitespace().count() >= 4
}

/// After this much quiet, a sentence that stopped mid-way is acted on as it is.
const TURN_GAP: Duration = Duration::from_millis(1000);
/// Whisper is asked only about clips at least this long (1.5 s), and only when the live words
/// were less sure than WHISPER_BELOW.
const MIN_WHISPER_AUDIO: usize = 48_000;
const WHISPER_BELOW: f64 = 0.85;
/// The longest Whisper's second listen may hold up a request before the live words are used.
const WHISPER_WAIT: Duration = Duration::from_millis(450);

/// A request said with no wake word is acted on only when the speech service was this sure of it.
const SURE_CONFIDENCE: f64 = 0.6;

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

/// How much to raise this stretch of speech: quiet voices up to 3 times, loud ones left alone.
/// Only speech clearly above the room's own noise (`floor`) is raised, so noise is never turned up.
fn gain_for(speech_rms: f32, floor: f32) -> f32 {
    if speech_rms <= 0.0 || speech_rms < floor * 4.0 {
        return 1.0;
    }
    (0.07 / speech_rms).clamp(1.0, 3.0)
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

    /// A short, complete command ("click Sign in", "press enter") ends after 0.36 s of quiet
    /// instead of 0.9 s.
    fn ended_short(&self) -> bool {
        self.quiet >= 18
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

/// Reads what the service sent while nobody was talking (and answers its pings). False: the
/// stream is closed.
fn drain(ws: &mut Ws) -> bool {
    for _ in 0..50 {
        match ws.read() {
            Ok(Message::Close(_)) => return false,
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
            {
                return true
            }
            Err(_) => return false,
        }
    }
    true
}

/// 16 kHz mono 16-bit audio as a WAV file.
fn wav16(pcm: &[u8]) -> Vec<u8> {
    let len = pcm.len() as u32;
    let mut w = Vec::with_capacity(44 + pcm.len());
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + len).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&16_000u32.to_le_bytes());
    w.extend_from_slice(&32_000u32.to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&len.to_le_bytes());
    w.extend_from_slice(pcm);
    w
}

fn short(s: &str) -> String {
    s.chars().take(120).collect()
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
    let mut v: Vec<String> = if wake.is_empty() { Vec::new() } else { vec![capital(&wake)] };
    // Site names that are often misheard ("you to" for YouTube).
    v.extend(["YouTube", "Google", "WhatsApp", "Gmail"].iter().map(|s| s.to_string()));
    v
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
    AWAKE_SECS.store(shared.cfg.awake_secs.max(10), Ordering::SeqCst);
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
        // No listening (and no microphone) until setup is finished.
        while !crate::hover::ready() {
            std::thread::sleep(Duration::from_secs(1));
        }
        let wake = shared.cfg.wake_word.trim().to_string();
        if !wake.is_empty() {
            ui::pill(&app, "done", format!("Listening. Just say what you need, like \"open Chrome\", or start with \"{}\".", capital(&wake)), 0);
        }
        let mut ears = Ears {
            over_voice: false,
            spoke_end: None,
            app,
            shared,
            tx,
            last_request: None,
            early_sent: 0,
            early_opened: Vec::new(),
            ws: None,
            ws_used: Instant::now(),
            ws_retry: None,
            ws_fails: 0,
            browser: None,
            awake_until: None,
            last_conf: 1.0,
            pending: None,
            interrupted: false,
            last_speaker: None,
            owner: None,
        };
        loop {
            if paused() || crate::talk::active() || !crate::hover::ready() {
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
    /// The speech being heard started while Tandem was talking.
    over_voice: bool,
    /// When the last stretch of speech ended, for the timing log (speech end to action).
    spoke_end: Option<Instant>,
    shared: Arc<Shared>,
    tx: mpsc::Sender<(u64, String)>,
    last_request: Option<Instant>,
    /// Requests of the sentence being spoken that were already acted on (counted from the start).
    early_sent: usize,
    /// Apps opened while you were still saying the sentence ("open Chrome and ...").
    early_opened: Vec<String>,
    /// The stream to the speech service, kept open between requests (Nova-3).
    ws: Option<Ws>,
    /// When something was last sent on it.
    ws_used: Instant,
    /// After a failed connection: when to try again.
    ws_retry: Option<Instant>,
    ws_fails: u32,
    /// A browser just opened by a request ("open Chrome and search ..."): a search that follows
    /// soon after opens in it. Program, name, when.
    browser: Option<(&'static str, &'static str, Instant)>,
    /// After the wake word: until when every sentence counts as a request (reset by each request).
    awake_until: Option<Instant>,
    /// How sure the speech service was of the last stretch of speech (0 to 1).
    last_conf: f64,
    /// A sentence that stopped mid-way, waiting for the rest, and when it ended.
    pending: Option<(String, Instant)>,
    /// "Stop" was already acted on in this stretch of speech.
    interrupted: bool,
    /// Who spoke most of the last stretch of speech (the speech service tells voices apart).
    last_speaker: Option<i64>,
    /// The voice that gives Tandem its requests. Other voices (people nearby, the TV) are ignored
    /// in the stretch after a request. Reset when a new speech stream opens.
    owner: Option<i64>,
}

impl Ears {
    /// Times to stay out of the way: the Windows key is held. While Tandem talks it keeps listening,
    /// but only "stop" or a request that starts with the wake word counts then (see `over_voice`).
    fn hold_off(&self) -> bool {
        flow::listening(&self.shared)
    }

    /// Said while Tandem was talking: only the wake word or "stop" are taken, since the microphone
    /// also hears Tandem's own voice. Whatever is taken cuts Tandem off.
    fn heard_over_voice(&self, text: &str) -> bool {
        let wake = norm(&wake_name());
        if after_wake(text, &wake).is_some() || is_interrupt(text, &wake) {
            return true;
        }
        // You talking over Tandem counts; Tandem's own voice coming back through the microphone
        // (the same words it is saying, or a different voice than yours) doesn't.
        if crate::speak::echo_of(text) {
            return false;
        }
        match (self.owner, self.last_speaker) {
            (Some(o), Some(s)) => o == s,
            _ => text.split_whitespace().count() >= 2,
        }
    }

    /// Whether the stream stays open between requests: Nova-3 does (Flux opens one per request).
    fn keeps_stream(&self) -> bool {
        !(self.shared.cfg.flux && !FLUX_BAD.load(Ordering::SeqCst))
    }

    /// Opens the stream ahead of time, so nothing waits for a connection when you start talking.
    fn ensure_stream(&mut self) {
        if self.ws.is_some() || !self.keeps_stream() || self.ws_retry.is_some_and(|t| Instant::now() < t) {
            return;
        }
        let t = Instant::now();
        let got = token(&self.shared).and_then(|tok| live::connect_best(live::URL, &extra_terms(&self.shared), &tok));
        match got {
            Ok(ws) => {
                crate::metrics::write("ears", serde_json::json!({ "event": "connected", "connect_ms": crate::metrics::ms(t) }));
                self.ws = Some(ws);
                self.ws_used = Instant::now();
                self.ws_retry = None;
                self.ws_fails = 0;
                // Voices are numbered afresh on each stream.
                self.owner = None;
            }
            Err(e) => {
                self.ws_fails += 1;
                live::note(&format!("always listening: could not open the speech stream ({}), trying again soon", short(&e)));
                self.ws_retry = Some(Instant::now() + Duration::from_secs(u64::from(self.ws_fails.min(30))));
            }
        }
    }

    /// Between requests: reads what the service sent, and sends a KeepAlive every few seconds.
    fn tend_stream(&mut self) {
        let Some(ws) = self.ws.as_mut() else { return };
        let mut alive = drain(ws);
        if alive && self.ws_used.elapsed() > KEEP_ALIVE {
            alive = ws.send(Message::Text(r#"{"type":"KeepAlive"}"#.into())).is_ok();
            self.ws_used = Instant::now();
        }
        if !alive {
            if let Some(mut ws) = self.ws.take() {
                let _ = ws.close(None);
            }
            live::note("always listening: the speech stream closed, opening a new one");
        }
    }

    fn close_stream(&mut self) {
        if let Some(mut ws) = self.ws.take() {
            let _ = ws.send(Message::Text(r#"{"type":"CloseStream"}"#.into()));
            let _ = ws.close(None);
        }
    }

    /// Listens until paused. Returns so the microphone can be closed.
    fn listen(&mut self, rec: &voice::Recorder) {
        let tap = rec.live_tap();
        let mut vad = Vad::new(self.shared.cfg.mic_sensitivity);
        let mut pre: VecDeque<u8> = VecDeque::with_capacity(PRE_ROLL_BYTES + 4096);
        let mut errors = 0u32;
        loop {
            if paused() || crate::talk::active() {
                self.close_stream();
                self.pending = None;
                return;
            }
            self.ensure_stream();
            self.tend_stream();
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
                self.flush_turn();
                continue;
            }
            let head: Vec<u8> = pre.drain(..).collect();
            self.over_voice = crate::speak::busy();
            match self.segment(&tap, &mut vad, head) {
                Ok(text) => {
                    errors = 0;
                    self.turn(text);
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

    /// Streams one stretch of speech and returns what was said ("" for noise). The open stream is
    /// used when there is one; at the end it is asked to finish its words ("Finalize") and stays
    /// open for the next request.
    fn segment(&mut self, tap: &voice::LiveTap, vad: &mut Vad, head: Vec<u8>) -> Result<String, String> {
        let started = Instant::now();
        // A new sentence (not the rest of one that stopped mid-way): nothing done early yet.
        if self.pending.is_none() {
            self.early_sent = 0;
            self.early_opened.clear();
        }
        self.interrupted = false;
        let mut open: Option<Ws> = None;
        if let Some(mut ws) = self.ws.take() {
            // Words left over from before are not part of this request.
            if drain(&mut ws) {
                open = Some(ws);
            } else {
                let _ = ws.close(None);
            }
        }
        let reused = open.is_some();
        let (mut ws, flux) = match open {
            Some(ws) => (ws, false),
            None => connect(&self.shared)?,
        };
        let connect_ms = if reused { 0 } else { crate::metrics::ms(started) };
        // Quiet speech is raised (up to 3 times) before it is sent, from how loud the start was.
        let bar = vad.bar();
        let loud: Vec<f32> = frames_rms(&head).into_iter().filter(|r| *r > bar).collect();
        let gain = gain_for(if loud.is_empty() { 0.0 } else { loud.iter().sum::<f32>() / loud.len() as f32 }, vad.floor);
        // The audio as heard (not raised), for Whisper's final listen.
        let mut audio: Vec<u8> = head.clone();
        let mut head = head;
        amplify(&mut head, gain);
        let mut alive = ws.send(Message::Binary(head.into())).is_ok();
        let mut finals: Vec<String> = Vec::new();
        let mut voices: std::collections::HashMap<i64, usize> = std::collections::HashMap::new();
        let mut interim = String::new();
        let mut conf: Vec<f64> = Vec::new();
        let mut closing: Option<Instant> = None;
        let mut heard_any = false;
        let mut noise = false;
        // Flux said the turn is over: the words are final, no need to wait for silence.
        let mut turn_done = false;
        let mut end_ms: Option<u64> = None;
        while alive {
            if closing.is_none() {
                let mut pcm = tap.take_pcm16();
                if !pcm.is_empty() {
                    for r in frames_rms(&pcm) {
                        vad.frame(r);
                    }
                    if audio.len() < MAX_AUDIO {
                        audio.extend_from_slice(&pcm);
                    }
                    amplify(&mut pcm, gain);
                    if ws.send(Message::Binary(pcm.into())).is_err() {
                        alive = false;
                        break;
                    }
                }
                if turn_done {
                    let _ = ws.send(Message::Text(r#"{"type":"CloseStream"}"#.into()));
                    break;
                }
                noise = !heard_any && started.elapsed() > NO_WORDS_GIVE_UP;
                let short_done = vad.ended_short() && {
                    let so_far = format!("{} {}", finals.join(" "), interim);
                    short_command_done(&so_far)
                };
                if noise || short_done || vad.ended() || started.elapsed() > MAX_SEGMENT || paused() || crate::talk::active() || self.hold_off() {
                    let end = if flux { r#"{"type":"CloseStream"}"# } else { r#"{"type":"Finalize"}"# };
                    if ws.send(Message::Text(end.into())).is_err() {
                        alive = false;
                        break;
                    }
                    closing = Some(Instant::now());
                    // Nothing was heard in it: no words to wait for.
                    if noise {
                        break;
                    }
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
                            if !text.is_empty() {
                                heard_any = true;
                                self.check_interrupt(&format!("{} {}", finals.join(" "), text));
                            }
                            if v.get("is_final").and_then(|b| b.as_bool()).unwrap_or(false) {
                                // Who said these words (with speaker separation on).
                                if let Some(ws_) = alt.and_then(|a| a.get("words")).and_then(|w| w.as_array()) {
                                    for w in ws_ {
                                        if let Some(sp) = w.get("speaker").and_then(|x| x.as_i64()) {
                                            *voices.entry(sp).or_default() += 1;
                                        }
                                    }
                                }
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
                                // The last words after "Finalize": the request is complete.
                                if closing.is_some() && v.get("from_finalize").and_then(|b| b.as_bool()).unwrap_or(false) {
                                    break;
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
                            if !tr.is_empty() {
                                heard_any = true;
                                self.check_interrupt(&tr);
                            }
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
                            live::note(&format!("always listening: the speech service said: {}", short(&why)));
                            if flux {
                                FLUX_BAD.store(true, Ordering::SeqCst);
                            }
                            alive = false;
                        }
                        _ => {}
                    }
                }
                Ok(Message::Close(_)) => alive = false,
                Ok(_) => {}
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(_) => alive = false,
            }
            if closing.is_some_and(|t| t.elapsed() > Duration::from_millis(1500)) {
                break;
            }
        }
        // Nova-3's stream stays open for the next request; Flux's closes.
        if alive && !flux {
            self.ws = Some(ws);
            self.ws_used = Instant::now();
        } else {
            let _ = ws.close(None);
        }
        crate::draft::mark_speech_end();
        self.spoke_end = Some(Instant::now());
        if !interim.trim().is_empty() {
            finals.push(std::mem::take(&mut interim));
        }
        let text = finals.join(" ");
        self.last_speaker = voices.iter().max_by_key(|(_, n)| **n).map(|(s, _)| *s);
        let avg = if conf.is_empty() { 1.0 } else { conf.iter().sum::<f64>() / conf.len() as f64 };
        crate::metrics::write(
            "ears",
            serde_json::json!({
                "event": "segment", "model": if flux { "flux" } else { "nova-3" }, "ms": crate::metrics::ms(started),
                "connect_ms": connect_ms, "reused": reused, "end_of_turn_ms": end_ms, "gain": gain, "noise": noise,
                "words": text.split_whitespace().count(), "confidence": avg,
            }),
        );
        self.last_conf = avg;
        if avg < MIN_CONFIDENCE {
            if !text.trim().is_empty() {
                live::note(&format!("always listening: dropped, the speech service was unsure ({avg:.2}): {}", short(&text)));
            }
            return Ok(String::new());
        }
        Ok(self.final_pass(text, &audio, avg))
    }

    /// Hears the words of a search or of typing once more with Whisper on the server, which gets
    /// names and food ("jollof rice") right more often, and puts only those words in. Whisper is
    /// not asked when the live words were sure, the clip is short (it invents "Thank you." on
    /// those), or there is nothing to search or type; its known inventions are never used.
    fn final_pass(&self, live_text: String, audio: &[u8], conf: f64) -> String {
        static OFF_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);
        if !self.shared.cfg.whisper || conf >= WHISPER_BELOW || audio.len() < MIN_WHISPER_AUDIO || payload_at(&live_text).is_none() {
            return live_text;
        }
        if OFF_UNTIL.lock().ok().and_then(|g| *g).is_some_and(|t| Instant::now() < t) {
            return live_text;
        }
        let t = Instant::now();
        let wake = capital(self.shared.cfg.wake_word.trim());
        let mut terms = apps::keyterms(30);
        terms.insert(0, wake);
        let prompt = format!("{}.", terms.join(", "));
        // Whisper never holds the request up for long: when its answer isn't back within WHISPER_WAIT
        // the live words are used (the request goes ahead) and its late answer is dropped.
        let (tx, rx) = std::sync::mpsc::channel();
        let cfg = self.shared.cfg.clone();
        let wav = wav16(audio);
        std::thread::spawn(move || {
            let _ = tx.send(crate::brain::whisper(&cfg, wav, &prompt));
        });
        let got = match rx.recv_timeout(WHISPER_WAIT) {
            Ok(r) => r,
            Err(_) => {
                crate::metrics::write("ears", serde_json::json!({ "event": "whisper", "result": "too_slow", "ms": crate::metrics::ms(t) }));
                return live_text;
            }
        };
        let ms = crate::metrics::ms(t);
        let (result, out) = match got {
            Ok(w) => match merge_whisper(&live_text, &w) {
                Some(m) => {
                    let early = self.early_sent > 0 || !self.early_opened.is_empty();
                    if early && live::split_commands(&m).len() != live::split_commands(&live_text).len() {
                        ("kept_live", live_text.clone())
                    } else {
                        ("used", m)
                    }
                }
                None => {
                    live::note(&format!("always listening: kept the live words, Whisper heard \"{}\"", short(&w)));
                    ("kept_live", live_text.clone())
                }
            },
            Err(e) => {
                // Not set up on the server (no key, or not deployed yet): don't ask for a while.
                let wait = if e.contains("503") || e.contains("404") || e.contains("GROQ") { 600 } else { 120 };
                if let Ok(mut g) = OFF_UNTIL.lock() {
                    *g = Some(Instant::now() + Duration::from_secs(wait));
                }
                live::note(&format!("always listening: Whisper not available ({}), using the live words for {} min", short(&e), wait / 60));
                ("failed", live_text.clone())
            }
        };
        if result == "used" && norm(&out) != norm(&live_text) {
            live::note(&format!("always listening: Whisper corrected the words to \"{}\" (live words: \"{}\")", short(&out), short(&live_text)));
        }
        crate::metrics::write("ears", serde_json::json!({ "event": "whisper", "result": result, "ms": ms }));
        out
    }

    /// "Stop", "cancel", "wait": everything running and waiting stops the moment it is said.
    fn check_interrupt(&mut self, text: &str) {
        if self.interrupted || !is_interrupt(text, &norm(&self.shared.cfg.wake_word)) {
            return;
        }
        self.interrupted = true;
        crate::speak::stop();
        crate::fast::cancel_queued();
        if self.shared.busy.load(Ordering::SeqCst) {
            flow::stop_all(&self.app, &self.shared);
            ui::pill(&self.app, "done", "Stopped.", 0);
        }
        crate::metrics::write("ears", serde_json::json!({ "event": "interrupt" }));
    }

    /// Your newest request wins: whatever was running or waiting from before is stopped first.
    fn newest_wins(&mut self) {
        crate::fast::cancel_queued();
        if self.shared.busy.load(Ordering::SeqCst) {
            flow::stop_all(&self.app, &self.shared);
            crate::metrics::write("ears", serde_json::json!({ "event": "replaced_old_job" }));
        }
    }

    /// One stretch of speech: joined to the one before when that stopped mid-sentence, and acted
    /// on once the sentence is complete, or after a moment of quiet.
    fn turn(&mut self, text: String) {
        if self.over_voice && !text.trim().is_empty() {
            if !self.heard_over_voice(&text) {
                live::note(&format!("always listening: ignored while Tandem was talking: \"{}\"", short(&text)));
                return;
            }
            crate::speak::stop();
        }
        let joined = match self.pending.take() {
            Some(p) if text.trim().is_empty() => {
                self.pending = Some(p);
                return;
            }
            Some((before, _)) => format!("{} {}", before.trim(), text.trim()),
            None => text,
        };
        if joined.trim().is_empty() {
            return;
        }
        // A short, complete command ("click Sign in" with no full stop) is acted on now, not after
        // a second of quiet.
        if unfinished(&joined) && joined.split_whitespace().count() < 40 && !short_command_done(&joined) {
            self.pending = Some((joined, Instant::now()));
            return;
        }
        self.heard(&joined);
    }

    /// A sentence that stopped mid-way and was not continued: acted on as it is.
    fn flush_turn(&mut self) {
        if self.pending.as_ref().is_some_and(|p| p.1.elapsed() >= TURN_GAP) {
            if let Some((t, _)) = self.pending.take() {
                self.heard(&t);
            }
        }
    }

    /// In the two minutes after the wake word, every sentence counts as a request.
    fn awake(&self) -> bool {
        self.awake_until.is_some_and(|t| Instant::now() < t) || crate::metrics::now_ms() < AWAKE_MS.load(Ordering::SeqCst)
    }

    /// A sentence said with no wake word that is clearly a request: it starts like one ("open",
    /// "search", "close", "type"...), and one that opens, closes or goes somewhere names something
    /// real (an installed app, a website, a search, or "this" window or tab).
    fn is_command(&self, text: &str) -> bool {
        let Some((verb, rest)) = command_shape(text) else { return false };
        match verb.as_str() {
            "open" | "launch" | "start" | "close" | "quit" | "exit" | "go" | "switch" => {
                let first = live::split_commands(&format!("{verb} {rest}")).into_iter().next().unwrap_or_default();
                let target = norm(&rest);
                let target = target.trim_start_matches("to ").trim_start_matches("the ");
                let here = ["this", "that", "it", "window", "tab", "popup", "pop up", "back", "app", "program"]
                    .iter()
                    .any(|w| target == *w || target.starts_with(&format!("{w} ")));
                let name = live::open_target(&format!("open {}", first.split_once(' ').map(|x| x.1).unwrap_or("")))
                    .map(|n| n.trim_start_matches("to ").to_string());
                here
                    || name.as_deref().and_then(apps::find_exact).is_some()
                    || crate::web::url_for(&first).is_some()
                    || crate::web::browser_search(text).is_some()
            }
            _ => true,
        }
    }

    /// Who a sentence is for: a request for Tandem (and how it was known), or None for talk that
    /// isn't for it. With the wake word, in the awake window or just after a request, any sentence
    /// counts; otherwise only a clear request the speech service was sure of ("command").
    fn request_in(&self, text: &str, conf: f64) -> Option<(String, &'static str)> {
        let wake = norm(&self.shared.cfg.wake_word);
        if wake.is_empty() {
            return Some((text.to_string(), "always"));
        }
        if let Some(rest) = after_wake(text, &wake) {
            return Some((rest, "wake"));
        }
        if self.awake() {
            return Some((text.to_string(), "awake"));
        }
        if self.last_request.is_some_and(|t| t.elapsed() < Duration::from_secs(self.shared.cfg.follow_up_secs)) {
            return Some((text.to_string(), "follow_up"));
        }
        if !self.shared.cfg.wake_word_required && conf >= SURE_CONFIDENCE {
            if self.is_command(text) {
                return Some((text.to_string(), "command"));
            }
            // "I didn't say write a new one, I said copy the one before."
            if let Some(c) = correction(text).filter(|c| self.is_command(c)) {
                return Some((c, "command"));
            }
        }
        None
    }

    /// The request in `raw`, if it is one for Tandem, cleaned of ums, and how it was known.
    fn command_how(&self, raw: &str) -> Option<(String, &'static str)> {
        let text = crate::cleanup::clean(raw);
        if text.split_whitespace().count() == 0 {
            return None;
        }
        let (cmd, how) = self.request_in(&text, 1.0)?;
        let cmd = cmd.trim().trim_matches(|c: char| matches!(c, ',' | '.' | '!' | '?' | ':')).trim().to_string();
        if cmd.is_empty() { None } else { Some((cmd, how)) }
    }

    fn command_of(&self, raw: &str) -> Option<String> {
        self.command_how(raw).map(|x| x.0)
    }

    /// Acts while you are still talking. Each request that is complete in the words already final
    /// ("open Chrome" in "open Chrome and search ...") runs at once when it only opens an app or a
    /// page; anything else (typing, closing, sending) waits for the end of the sentence, and so
    /// does everything after it, so requests keep their order. An app named in the request being
    /// spoken ("open Notepad...") is opened the moment its name is complete.
    fn act_early(&mut self, so_far: &str, stable: bool) {
        if self.over_voice && !self.heard_over_voice(so_far) {
            return;
        }
        let Some((cmd, how)) = self.command_how(so_far) else { return };
        // Said with no wake word: nothing is done until the sentence is complete and sure. The rest of
        // a sentence that stopped mid-way also waits, so nothing is done twice.
        if how == "command" || self.pending.is_some() {
            return;
        }
        if is_pause(&cmd) || crate::fast::is_stop(&cmd) || crate::fast::is_negation(&cmd) {
            return;
        }
        let cmds = live::split_commands(&cmd);
        if stable {
            while self.early_sent + 1 < cmds.len() {
                let c = cmds[self.early_sent].trim().trim_end_matches(['.', ',', '!', '?']).trim().to_string();
                let safe = live::open_target(&c).is_some() || crate::web::url_for(&c).is_some();
                if !safe {
                    // A click on one control named exactly, nothing risky: done now, before you finish.
                    if crate::quick::act_early(&self.shared, &c) {
                        self.early_sent += 1;
                        self.last_request = Some(Instant::now());
                        continue;
                    }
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
                        ui::tick(&self.app, self.shared.cfg.click_sound);
                        self.note_browser(&found.name);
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
        if self.over_voice && !self.heard_over_voice(raw) {
            return;
        }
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
        let found = self.request_in(&text, self.last_conf);
        let how = found.as_ref().map(|f| f.1).unwrap_or("ignored");
        let short: String = text.chars().take(120).collect();
        crate::metrics::write(
            "ears",
            serde_json::json!({ "event": "heard", "for_tandem": found.is_some(), "how": how, "confidence": self.last_conf, "said": short }),
        );
        let Some((cmd, how)) = found else {
            let raw_short: String = raw.chars().take(120).collect();
            if raw_short.trim() == short.trim() {
                live::note(&format!("always listening: not for Tandem, ignored: {short}"));
            } else {
                live::note(&format!("always listening: not for Tandem, ignored: {short} (heard as: {raw_short})"));
            }
            return;
        };
        // Someone else talking near you (another voice than the one that gives Tandem its requests)
        // is not taken as a request when you didn't say the wake word.
        if matches!(how, "awake" | "follow_up") {
            if let (Some(o), Some(s)) = (self.owner, self.last_speaker) {
                if o != s {
                    live::note(&format!("always listening: another voice, ignored: {short}"));
                    return;
                }
            }
        }
        // The voice that says the wake word, or a clear request, is the one Tandem listens to.
        if how == "wake" || self.owner.is_none() {
            self.owner = self.last_speaker;
        }
        // "I didn't say write a new one, I said copy the one before": the corrected request only.
        let cmd = correction(&cmd).unwrap_or(cmd);
        // "Remember the word n8n", "n8n is spelled n 8 n": new words for the speech service.
        if let Some(reply) = crate::vocab::teach(&cmd) {
            live::note(&format!("always listening: learned a word: {short}"));
            ui::pill(&self.app, "done", reply.clone(), 0);
            crate::speak::say(&self.shared.cfg, &reply);
            self.awake_until = Some(Instant::now() + Duration::from_secs(self.shared.cfg.awake_secs.max(10)));
            return;
        }
        let bare = cmd.trim().trim_matches(|c: char| matches!(c, ',' | '.' | '!' | '?' | ':')).trim().to_string();
        // Small talk ("thank you", "oh", "can you hear me") is never a job, even with the wake word.
        if is_small_talk(&bare) {
            let nb = norm(&bare);
            if nb.contains("hear") || nb.contains("listening") || nb.contains("awake") || nb.contains("there") {
                ui::pill(&self.app, "done", "Yes, I'm listening.", 0);
                crate::speak::say(&self.shared.cfg, "Yes, I'm listening.");
            }
            live::note(&format!("always listening: small talk, nothing to do: {short}"));
            // Talking to Tandem at all keeps it listening.
            self.awake_until = Some(Instant::now() + Duration::from_secs(self.shared.cfg.awake_secs.max(10)));
            return;
        }
        // Talk around a request ("No. No. Go back on YouTube tab.", "It's you. Click on join glitch."):
        // only the request is kept, starting from its verb.
        let awake_like = how != "command";
        let bare = if real_question(&bare) {
            bare
        } else {
            match request_part(&bare, awake_like) {
                Some(p) => {
                    let p = p.trim().trim_matches(|c: char| matches!(c, ',' | '.' | '!' | '?' | ':')).trim().to_string();
                    if norm(&p) != norm(&bare) {
                        live::note(&format!("always listening: kept the request in: {short} -> {p}"));
                    }
                    p
                }
                None => bare,
            }
        };
        // "Cancel this", "stop that": stopped now, whatever else was said.
        if is_interrupt(&bare, &norm(&self.shared.cfg.wake_word)) {
            crate::fast::cancel_queued();
            crate::speak::stop();
            if self.shared.busy.load(Ordering::SeqCst) {
                flow::stop_all(&self.app, &self.shared);
            }
            ui::pill(&self.app, "done", "Stopped.", 0);
            return;
        }
        // In the conversation after a request, what you say to Tandem counts even when it isn't
        // shaped like a command ("you can search glitch here on this tab now", "view the page you
        // are on"): the planner works out what you mean. Only stray fragments ("tab.", "and") are
        // dropped.
        if (how == "awake" || how == "follow_up")
            && shape(&bare, true).is_none()
            && !real_question(&bare)
            && bare.split_whitespace().count() < 3
        {
            live::note(&format!("always listening: not a request, ignored: {short}"));
            return;
        }
        let cmd = bare.clone();
        // Any request keeps Tandem listening to everything for a while (each one resets it), so a
        // conversation never needs the wake word again. Other voices are still told apart.
        self.awake_until = Some(Instant::now() + Duration::from_secs(self.shared.cfg.awake_secs.max(10)));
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
        if how != "command" && is_sleep(&cmd) {
            self.awake_until = None;
            self.last_request = None;
            ui::pill(&self.app, "done", format!("Okay. Say \"{}\" or just tell me what you need.", wake_name()), 0);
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
        // Your newest request wins: what was still running or waiting from before stops now.
        self.newest_wins();
        // "Open Chrome and search X", with nothing done yet: one step, the search page in Chrome.
        if self.early_sent == 0 && self.early_opened.is_empty() && crate::web::browser_search(&cmd).is_some() {
            ui::pill(&self.app, "thinking", crate::fast::describe(&cmd), 0);
            self.dispatch(cmd);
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
        ui::pill(&self.app, "thinking", crate::fast::describe(&rest.join(", then ")), 0);
        for c in rest {
            self.dispatch(c);
        }
    }

    /// Remembers a browser that a request just opened, so a search right after opens in it.
    fn note_browser(&mut self, app_name: &str) {
        if let Some((exe, name)) = crate::web::browser_named(app_name) {
            self.browser = Some((exe, name, Instant::now()));
        }
    }

    fn dispatch(&mut self, cmd: String) {
        let c = cmd.trim().trim_end_matches(['.', ',', '!', '?']).trim().to_string();
        if c.split_whitespace().count() == 0 || live::is_filler(&c) {
            return;
        }
        ui::tick(&self.app, self.shared.cfg.click_sound);
        if let Some(t) = self.spoke_end.take() {
            // The time from the end of speech (words final, Whisper done) to the request being acted on.
            crate::metrics::write("ears", serde_json::json!({ "event": "timeline", "said": c.chars().take(80).collect::<String>(), "speech_end_to_action_ms": crate::metrics::ms(t) }));
        }
        // "Open Chrome and search jollof rice": the search page, straight in that browser.
        if let Some(b) = crate::web::browser_search(&c) {
            if crate::web::open_in(b.exe, &b.hit.url).is_ok() {
                self.shared.talk_push(format!("Person: {c}"));
                self.shared.talk_push(format!("Tandem: Opened {} in {}.", b.hit.label, b.browser));
                ui::say(&self.app, "agents", &format!("Opening {} in {}", b.hit.label, b.browser));
                crate::metrics::write("fast", serde_json::json!({ "route": "browser_search", "from": "ears", "said": c }));
                self.browser = Some((b.exe, b.browser, Instant::now()));
                return;
            }
        }
        // An installed app or a website: opened right here, no AI.
        if let Some(found) = live::open_target(&c).and_then(apps::find) {
            if apps::launch(&found).is_ok() {
                self.note_browser(&found.name);
                self.shared.talk_push(format!("Person: {c}"));
                self.shared.talk_push(format!("Tandem: Opened {}.", found.name));
                ui::say(&self.app, "agents", &format!("Opening {}", found.name));
                crate::metrics::write("fast", serde_json::json!({ "route": "open_app", "from": "ears", "said": c }));
                return;
            }
        }
        if let Some(hit) = crate::web::url_for(&c) {
            // Just after "open Chrome": the page opens in that browser, not the default one.
            let recent = self.browser.filter(|b| b.2.elapsed() < Duration::from_secs(20));
            let opened = match recent {
                Some((exe, _, _)) => crate::web::open_in(exe, &hit.url),
                None => crate::web::open_url(&hit.url),
            };
            if opened.is_ok() {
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
    fn remy_anywhere_in_the_first_words() {
        assert_eq!(after_wake("Yes. It's you, Remy. Search jollof rice.", "remy").as_deref(), Some("Search jollof rice."));
        assert_eq!(after_wake("Okay. Remy, open Chrome", "remy").as_deref(), Some("open Chrome"));
        assert_eq!(after_wake("Let me open Chrome", "remy").as_deref(), Some("open Chrome"));
        assert_eq!(after_wake("Remi open Chrome", "remy").as_deref(), Some("open Chrome"));
        assert_eq!(after_wake("I told Remy to wait", "remy"), None);
        assert_eq!(after_wake("so let me think about it", "remy"), None);
        assert_eq!(after_wake("I said let me open the door", "remy"), None);
        assert_eq!(after_wake("one two three four five six Remy open Chrome", "remy"), None);
    }

    #[test]
    fn requests_without_the_wake_word() {
        let v = |s: &str| command_shape(s).map(|x| x.0);
        assert_eq!(v("Open Chrome and search jollof rice."), Some("open".into()));
        assert_eq!(v("Can you open Notepad?"), Some("open".into()));
        assert_eq!(v("Please close Calculator"), Some("close".into()));
        assert_eq!(v("Okay, search jollof rice"), Some("search".into()));
        assert_eq!(v("Go to youtube.com"), Some("go".into()));
        assert_eq!(v("Did you close it?"), None);
        assert_eq!(v("I think we should open a restaurant"), None);
        assert_eq!(v("What time is it"), None);
        assert_eq!(v("Go home now"), None);
        assert!(is_sleep("that's all"));
        assert_eq!(shape("Press enter", true).map(|x| x.0), Some("press".into()));
        assert_eq!(shape("Clear everything.", true).map(|x| x.0), Some("clear".into()));
        assert_eq!(shape("Then go up to the YouTube tab.", true).map(|x| x.0), Some("go".into()));
        assert_eq!(shape("Go home now", false), None);
        assert_eq!(request_part("No. No. No. No. Go back on YouTube tab.", true).as_deref(), Some("Go back on YouTube tab."));
        assert_eq!(
            request_part("You can see on the on the sixth option, you see join glitch. Click on that.", true).as_deref(),
            Some("Click on that.")
        );
        assert_eq!(request_part("It's you. Click on the Join Glitch option.", true).as_deref(), Some("Click on the Join Glitch option."));
        assert_eq!(request_part("who is Charles?", true), None);
        assert!(is_small_talk("Did you hear me?"));
        assert!(short_command_done("Press enter."));
        assert!(short_command_done("Click on join glitch"));
        assert!(!short_command_done("Click on the"));
        assert!(!short_command_done("Type hello there"));
    }

    #[test]
    fn whisper_only_fixes_search_and_typed_words() {
        assert_eq!(merge_whisper("Remy, search Jullo Fries.", "Remy, search jollof rice."), Some("Remy, search jollof rice.".into()));
        assert_eq!(merge_whisper("who is Charles?", "Peace, Chas."), None);
        assert_eq!(merge_whisper("it should kill everything", "You should view everything"), None);
        assert_eq!(merge_whisper("Remy, type hello there", "Thank you."), None);
        assert!(is_small_talk("Thank you."));
        assert_eq!(
            correction("I didn't say write a new one. I said copy the one that was there before.").as_deref(),
            Some("copy the one that was there before")
        );
        assert!(unfinished("Remy, open"));
        assert!(is_interrupt("Remy, wait", "remy"));
        assert!(!is_interrupt("I can't wait", "remy"));
        assert!(!real_question("who is Charles?"));
        assert!(real_question("what is the weather in Lagos?"));
    }

    #[test]
    fn only_clear_speech_is_raised() {
        assert!((gain_for(0.05, 0.004) - 1.4).abs() < 1e-4);
        assert_eq!(gain_for(0.01, 0.004), 1.0);
        assert_eq!(gain_for(0.02, 0.001), 3.0);
        assert_eq!(wav16(&[0, 0]).len(), 46);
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
