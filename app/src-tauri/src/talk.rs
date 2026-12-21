//! Live two-way voice (Hover's live voice, added back on request): you talk with Tandem like with a
//! person, it answers out loud, you can cut in while it talks, and when you ask for something on the
//! PC it does it (the same jobs as always, with the same approval cards for risky steps).
//!
//! The service is chosen on the Tandem server (Vercel: LIVE_VOICE_PROVIDER, LIVE_VOICE_MODEL,
//! LIVE_VOICE_KEY or GOOGLE_API_KEY, LIVE_VOICE_NAME). The server hands this app a one-use pass and the
//! session's setup; the key never comes to this PC. Today the app speaks Google's Gemini Live protocol.
//!
//! Turned on with the voice choice "Live conversation" on the Connections page, or by saying "let's
//! talk". While it runs, the usual always-on listening steps aside (the microphone goes to the
//! conversation). It ends when you say goodbye, after 5 quiet minutes, or when you pick another voice
//! choice, and the usual listening comes back.
//!
//! Without headphones the speaker can be heard by the microphone: while Tandem talks, only clearly
//! louder speech (you cutting in) is passed on.
use crate::state::Shared;
use base64::Engine;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::AppHandle;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

static ACTIVE: AtomicBool = AtomicBool::new(false);
static GEN: AtomicU64 = AtomicU64::new(0);
const OUT_RATE: u32 = 24_000;
const QUIET_END: Duration = Duration::from_secs(300);

/// A live conversation is running (always-on listening and spoken replies step aside).
pub fn active() -> bool {
    ACTIVE.load(Ordering::SeqCst)
}

/// "let's talk", "start a conversation": starts live voice.
pub fn is_start_command(text: &str) -> bool {
    let n: String = text.to_lowercase().chars().filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '\'').collect();
    let n = n.trim();
    let n = n.strip_prefix("remy ").or_else(|| n.strip_prefix("tandem ")).unwrap_or(n).trim();
    matches!(
        n,
        "let's talk" | "lets talk" | "let us talk" | "start a conversation" | "start conversation" | "talk to me" | "live mode"
            | "start live mode" | "start live voice" | "let's have a conversation" | "lets have a conversation" | "conversation mode"
    )
}

/// Starts a live conversation (does nothing if one is running).
pub fn start(app: AppHandle, shared: Arc<Shared>) {
    if ACTIVE.swap(true, Ordering::SeqCst) {
        return;
    }
    let gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    crate::speak::stop();
    std::thread::spawn(move || {
        let why = run(&app, &shared, gen);
        let current = GEN.load(Ordering::SeqCst) == gen;
        ACTIVE.store(false, Ordering::SeqCst);
        if current {
            // Ended by itself (goodbye, quiet, or a problem): back to the usual listening.
            crate::hover::set_voice(&app, &shared, "tandem");
            crate::ui::pill(&app, "done", why, 0);
        }
        crate::live::note("live voice: ended");
    });
}

/// Ends the conversation (the usual listening comes back).
pub fn stop() {
    GEN.fetch_add(1, Ordering::SeqCst);
}

fn alive(gen: u64) -> bool {
    GEN.load(Ordering::SeqCst) == gen
}

/// The speaker: a queue of 24 kHz samples, played as they come; flushed when you cut in.
struct Player {
    queue: Arc<Mutex<VecDeque<f32>>>,
    /// Loudness of what is playing (f32 bits), for telling you apart from the speaker's echo.
    level: Arc<AtomicU32>,
    stop: mpsc::Sender<()>,
}

impl Player {
    fn start() -> Result<Player, String> {
        let queue: Arc<Mutex<VecDeque<f32>>> = Arc::new(Mutex::new(VecDeque::new()));
        let level = Arc::new(AtomicU32::new(0));
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let (q, lv) = (queue.clone(), level.clone());
        std::thread::spawn(move || {
            let made = (|| -> Result<cpal::Stream, String> {
                let device = cpal::default_host().default_output_device().ok_or("no speaker found")?;
                let supported = device.default_output_config().map_err(|e| e.to_string())?;
                let channels = usize::from(supported.channels().max(1));
                let ratio = f64::from(OUT_RATE) / f64::from(supported.sample_rate().0.max(1));
                let format = supported.sample_format();
                let config: cpal::StreamConfig = supported.into();
                let (mut pos, mut cur, mut nxt, mut acc, mut n) = (0f64, 0f32, 0f32, 0f32, 0u32);
                let mut next = move || -> f32 {
                    while pos >= 1.0 {
                        cur = nxt;
                        nxt = match q.try_lock() {
                            Ok(mut g) => g.pop_front().unwrap_or(0.0),
                            Err(_) => cur,
                        };
                        pos -= 1.0;
                    }
                    let s = cur + (nxt - cur) * pos as f32;
                    pos += ratio;
                    acc += s.abs();
                    n += 1;
                    if n >= 480 {
                        lv.store((acc / n as f32).to_bits(), Ordering::SeqCst);
                        acc = 0.0;
                        n = 0;
                    }
                    s
                };
                let err = |e| eprintln!("Tandem live voice speaker: {e}");
                let stream = match format {
                    cpal::SampleFormat::F32 => device.build_output_stream(
                        &config,
                        move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                            for frame in data.chunks_mut(channels) {
                                let s = next();
                                for o in frame {
                                    *o = s;
                                }
                            }
                        },
                        err,
                        None,
                    ),
                    cpal::SampleFormat::I16 => device.build_output_stream(
                        &config,
                        move |data: &mut [i16], _: &cpal::OutputCallbackInfo| {
                            for frame in data.chunks_mut(channels) {
                                let s = (next().clamp(-1.0, 1.0) * 32767.0) as i16;
                                for o in frame {
                                    *o = s;
                                }
                            }
                        },
                        err,
                        None,
                    ),
                    other => return Err(format!("speaker format {other:?} isn't supported")),
                }
                .map_err(|e| e.to_string())?;
                stream.play().map_err(|e| e.to_string())?;
                Ok(stream)
            })();
            match made {
                Ok(stream) => {
                    let _ = ready_tx.send(Ok(()));
                    let _ = stop_rx.recv();
                    drop(stream);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            }
        });
        match ready_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(())) => Ok(Player { queue, level, stop: stop_tx }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("the speaker did not start".into()),
        }
    }

    fn push(&self, pcm: &[u8]) {
        if let Ok(mut q) = self.queue.lock() {
            q.extend(pcm.chunks_exact(2).map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0));
        }
    }

    fn flush(&self) {
        if let Ok(mut q) = self.queue.lock() {
            q.clear();
        }
    }

    fn playing(&self) -> bool {
        self.queue.lock().map(|q| !q.is_empty()).unwrap_or(false) || self.level() > 0.002
    }

    fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::SeqCst))
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.stop.send(());
    }
}

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

fn connect(url: &str) -> Result<Ws, String> {
    let (mut ws, _) = tungstenite::connect(url).map_err(|e| {
        // Never write the pass (in the address) into the log.
        let e = e.to_string();
        e.split("access_token").next().unwrap_or("").chars().take(160).collect::<String>()
    })?;
    let t = Some(Duration::from_millis(10));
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

fn send(ws: &mut Ws, v: &Value) -> bool {
    ws.send(Message::Text(v.to_string().into())).is_ok()
}

enum Read {
    Msg(Value),
    Nothing,
    Closed,
}

fn read(ws: &mut Ws) -> Read {
    match ws.read() {
        Ok(Message::Text(t)) => serde_json::from_str(t.as_str()).map(Read::Msg).unwrap_or(Read::Nothing),
        Ok(Message::Binary(b)) => serde_json::from_slice(&b).map(Read::Msg).unwrap_or(Read::Nothing),
        Ok(Message::Close(_)) => Read::Closed,
        Ok(_) => Read::Nothing,
        Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Read::Nothing,
        Err(_) => Read::Closed,
    }
}

fn rms(pcm: &[u8]) -> f32 {
    let n = pcm.len() / 2;
    if n == 0 {
        return 0.0;
    }
    let sum: f64 = pcm.chunks_exact(2).map(|b| {
        let s = f64::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0;
        s * s
    }).sum();
    (sum / n as f64).sqrt() as f32
}

const STOP_WORDS: &[&str] = &["stop", "cancel", "wait", "hold on"];

/// One conversation, reconnecting when the service asks (sessions last minutes). Returns what to tell
/// you when it ends.
fn run(app: &AppHandle, shared: &Arc<Shared>, gen: u64) -> String {
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut handle: Option<String> = None;
    let mut last_heard = Instant::now();
    let mut reconnects = 0u32;
    let mut first = true;
    let rec = match crate::voice::Recorder::start(|_| {}) {
        Ok(r) => r,
        Err(e) => return format!("Live conversation couldn't use the microphone: {e}."),
    };
    let tap = rec.live_tap();
    let player = match Player::start() {
        Ok(p) => p,
        Err(e) => {
            let _ = rec.stop();
            return format!("Live conversation couldn't use the speaker: {e}.");
        }
    };
    // Jobs started by the conversation report back here: (call id, name, answer).
    let (done_tx, done_rx) = mpsc::channel::<(String, String, String)>();
    let mut job: Option<String> = None;
    let mut ending: Option<Instant> = None;
    let why = 'sessions: loop {
        if !alive(gen) {
            break "Live conversation ended.".to_string();
        }
        let s = match crate::brain::live_voice(&shared.cfg) {
            Ok(s) => s,
            Err(e) => break format!("Live conversation isn't available: {e}."),
        };
        if s["provider"].as_str() != Some("gemini") {
            break "This Tandem app only knows Gemini Live for now: set LIVE_VOICE_PROVIDER to gemini on Vercel.".to_string();
        }
        let url = s["url"].as_str().unwrap_or("").to_string();
        let mut setup = s["setup"].clone();
        if let Some(h) = &handle {
            setup["sessionResumption"] = json!({ "handle": h });
        }
        let mut ws = match connect(&url) {
            Ok(ws) => ws,
            Err(e) => break format!("Live conversation couldn't connect ({e})."),
        };
        if !send(&mut ws, &json!({ "setup": setup })) {
            break "Live conversation couldn't start.".to_string();
        }
        // Waits for the service to say it is ready.
        let t0 = Instant::now();
        let ready = loop {
            match read(&mut ws) {
                Read::Msg(v) if v.get("setupComplete").is_some() => break true,
                Read::Msg(_) | Read::Nothing => {}
                Read::Closed => break false,
            }
            if t0.elapsed() > Duration::from_secs(10) {
                break false;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        if !ready {
            break "The live voice service didn't accept the session (check LIVE_VOICE_MODEL on Vercel).".to_string();
        }
        crate::live::note(&format!("live voice: connected ({})", s["model"].as_str().unwrap_or("")));
        if first {
            first = false;
            crate::ui::pill(app, "done", "Live conversation on. Talk to me; say goodbye to end it.", 0);
        }
        rec.discard();
        let _ = tap.take_pcm16();
        let (mut said, mut answered) = (String::new(), String::new());
        let mut floor = 0.01f32;
        let reconnect = loop {
            if !alive(gen) {
                let _ = ws.close(None);
                break 'sessions "Live conversation ended.".to_string();
            }
            // Your voice, every 20 ms or so. While Tandem talks, only clearly louder sound passes.
            rec.discard();
            let mut pcm = tap.take_pcm16();
            if !pcm.is_empty() {
                let r = rms(&pcm);
                if player.playing() {
                    let bar = (player.level() * 1.6).max(floor * 4.0).max(0.03);
                    if r < bar {
                        pcm.iter_mut().for_each(|b| *b = 0);
                    }
                } else if r < floor * 1.5 {
                    floor = floor * 0.98 + r * 0.02;
                }
                let msg = json!({ "realtimeInput": { "audio": { "data": b64.encode(&pcm), "mimeType": "audio/pcm;rate=16000" } } });
                if !send(&mut ws, &msg) {
                    break true;
                }
            }
            // Jobs that finished.
            while let Ok((id, name, answer)) = done_rx.try_recv() {
                job = None;
                last_heard = Instant::now();
                let msg = json!({ "toolResponse": { "functionResponses": [{ "id": id, "name": name, "response": { "result": answer } }] } });
                send(&mut ws, &msg);
            }
            // What the service sent.
            let mut closed = false;
            for _ in 0..40 {
                let v = match read(&mut ws) {
                    Read::Msg(v) => v,
                    Read::Nothing => break,
                    Read::Closed => {
                        closed = true;
                        break;
                    }
                };
                if let Some(h) = v["sessionResumptionUpdate"]["newHandle"].as_str() {
                    if v["sessionResumptionUpdate"]["resumable"].as_bool() != Some(false) {
                        handle = Some(h.to_string());
                    }
                }
                if v.get("goAway").is_some() {
                    closed = true;
                }
                let sc = &v["serverContent"];
                if sc.is_object() {
                    if sc["interrupted"].as_bool() == Some(true) {
                        player.flush();
                    }
                    if let Some(parts) = sc["modelTurn"]["parts"].as_array() {
                        for p in parts {
                            if let Some(d) = p["inlineData"]["data"].as_str() {
                                if let Ok(bytes) = b64.decode(d) {
                                    player.push(&bytes);
                                }
                            }
                        }
                    }
                    if let Some(t) = sc["inputTranscription"]["text"].as_str() {
                        said.push_str(t);
                        last_heard = Instant::now();
                        let low = t.to_lowercase();
                        if job.is_some() && STOP_WORDS.iter().any(|w| low.contains(w)) {
                            crate::flow::stop_all(app, shared);
                        }
                    }
                    if let Some(t) = sc["outputTranscription"]["text"].as_str() {
                        answered.push_str(t);
                    }
                    if sc["turnComplete"].as_bool() == Some(true) {
                        let you = said.trim().to_string();
                        let me = answered.trim().to_string();
                        if !you.is_empty() {
                            shared.talk_push(format!("You: {you}"));
                            crate::live::note(&format!("live voice heard: {}", you.chars().take(200).collect::<String>()));
                        }
                        if !me.is_empty() {
                            shared.talk_push(format!("Tandem: {me}"));
                            crate::live::note(&format!("live voice said: {}", me.chars().take(200).collect::<String>()));
                        }
                        said.clear();
                        answered.clear();
                    }
                }
                if let Some(calls) = v["toolCall"]["functionCalls"].as_array() {
                    for c in calls {
                        let id = c["id"].as_str().unwrap_or("").to_string();
                        let name = c["name"].as_str().unwrap_or("").to_string();
                        let answer = |ws: &mut Ws, text: &str| {
                            send(ws, &json!({ "toolResponse": { "functionResponses": [{ "id": id, "name": name, "response": { "result": text } }] } }));
                        };
                        match name.as_str() {
                            "do_on_desktop" => {
                                let request: String = c["args"]["request"].as_str().unwrap_or("").trim().chars().take(500).collect();
                                if request.is_empty() {
                                    answer(&mut ws, "No request was given.");
                                } else if job.is_some() {
                                    answer(&mut ws, "Tandem is still doing the last request. Ask the person to wait or say stop.");
                                } else {
                                    job = Some(id.clone());
                                    crate::live::note(&format!("live voice asks: {request}"));
                                    let (app2, shared2, tx) = (app.clone(), shared.clone(), done_tx.clone());
                                    let (id2, name2) = (id.clone(), name.clone());
                                    std::thread::spawn(move || {
                                        let (state, msg) = crate::flow::job_text_outcome(&app2, &shared2, request);
                                        let _ = tx.send((id2, name2, format!("{state}: {msg}")));
                                    });
                                }
                            }
                            "stop_work" => {
                                crate::flow::stop_all(app, shared);
                                answer(&mut ws, "Stopped.");
                            }
                            "end_conversation" => {
                                answer(&mut ws, "Ending the conversation.");
                                ending = Some(Instant::now());
                            }
                            _ => answer(&mut ws, "That isn't something Tandem can do."),
                        }
                    }
                }
                if let Some(ids) = v["toolCallCancellation"]["ids"].as_array() {
                    if let Some(j) = &job {
                        if ids.iter().any(|i| i.as_str() == Some(j.as_str())) {
                            crate::flow::stop_all(app, shared);
                        }
                    }
                }
            }
            if closed {
                break true;
            }
            if let Some(at) = ending {
                // Lets the goodbye finish playing.
                if (!player.playing() && at.elapsed() > Duration::from_millis(800)) || at.elapsed() > Duration::from_secs(8) {
                    let _ = ws.close(None);
                    break 'sessions "Live conversation ended. I'm listening the usual way again.".to_string();
                }
            }
            if job.is_none() && !player.playing() && last_heard.elapsed() > QUIET_END {
                let _ = ws.close(None);
                break 'sessions "Live conversation ended after 5 quiet minutes. Say \"let's talk\" to start again.".to_string();
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        if reconnect {
            reconnects += 1;
            if reconnects > 20 {
                break "Live conversation ended: the connection kept dropping.".to_string();
            }
            crate::live::note("live voice: reconnecting");
            std::thread::sleep(Duration::from_millis(300));
        }
    };
    drop(player);
    let _ = rec.stop();
    why
}
