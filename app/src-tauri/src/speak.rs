// Spoken replies. The server turns the text into 24 kHz audio (Deepgram Aura), and this plays it
// on the default speaker. Starting to talk to Tandem, or a newer reply, cuts the old one off.
use crate::config::Config;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Bumped by every new reply and by stop(); a playing reply quits when its number is old.
static GEN: AtomicU64 = AtomicU64::new(0);
const RATE_IN: u32 = 24_000;

pub fn stop() {
    GEN.fetch_add(1, Ordering::SeqCst);
}

/// True while Tandem is talking (and a moment after), so always-on listening doesn't hear Tandem's
/// own voice as a new request.
static SPEAKING: AtomicBool = AtomicBool::new(false);
static SPOKE_AT: AtomicU64 = AtomicU64::new(0);

/// The first sentence of a result, at most about 20 words: said out loud so it doesn't talk over you
/// for long. The whole result stays in the bubble.
pub fn brief(text: &str) -> String {
    let t = text.trim();
    let first = match t.find(['.', '!', '?']) {
        Some(i) if i > 12 => &t[..=i],
        _ => t,
    };
    let words: Vec<&str> = first.split_whitespace().collect();
    if words.len() <= 20 {
        first.to_string()
    } else {
        format!("{}.", words[..20].join(" ").trim_end_matches([',', ';', ':']))
    }
}

/// What Tandem said lately (its words, lower case) and when, so its own voice coming back through
/// the microphone can be told apart from you talking over it.
static SAID: std::sync::Mutex<Vec<(u64, String)>> = std::sync::Mutex::new(Vec::new());

fn words_of(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .map(|w| w.to_string())
        .collect()
}

/// True when `heard` is most likely Tandem's own voice (most of its words are in what Tandem said in
/// the last 15 seconds), not the person talking.
pub fn echo_of(heard: &str) -> bool {
    let h = words_of(heard);
    if h.is_empty() {
        return true;
    }
    let now = crate::metrics::now_ms();
    let said: std::collections::HashSet<String> = SAID
        .lock()
        .map(|v| v.iter().filter(|(t, _)| now.saturating_sub(*t) < 15_000).flat_map(|(_, s)| words_of(s)).collect())
        .unwrap_or_default();
    if said.is_empty() {
        return false;
    }
    let inside = h.iter().filter(|w| said.contains(*w)).count();
    // One or two words: only when every word was Tandem's. Longer: at least 70%.
    if h.len() <= 2 { inside == h.len() } else { inside * 10 >= h.len() * 7 }
}

fn remember_said(text: &str) {
    if let Ok(mut v) = SAID.lock() {
        let now = crate::metrics::now_ms();
        v.retain(|(t, _)| now.saturating_sub(*t) < 30_000);
        v.push((now, text.to_string()));
    }
}

pub fn busy() -> bool {
    SPEAKING.load(Ordering::SeqCst) || crate::metrics::now_ms().saturating_sub(SPOKE_AT.load(Ordering::SeqCst)) < 900
}

/// What is worth saying out loud: no links or markdown, and no more than a few sentences.
fn short(text: &str) -> String {
    let clean: String = text
        .split_whitespace()
        .filter(|w| !w.starts_with("http"))
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !"*#_`[]<>|".contains(*c))
        .collect();
    let clean = clean.trim().to_string();
    let cap = 320;
    if clean.chars().count() <= cap {
        return clean;
    }
    let cut: String = clean.chars().take(cap).collect();
    match cut.rfind(['.', '!', '?']) {
        Some(i) if i > 60 => cut[..=i].to_string(),
        _ => cut,
    }
}

pub fn say(cfg: &Config, text: &str) {
    // In a live conversation, the conversation's own voice answers.
    if !cfg.speak || !crate::hover::talk_back() || crate::talk::active() {
        return;
    }
    let t = short(text);
    if t.is_empty() {
        return;
    }
    remember_said(&t);
    let mine = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let cfg = cfg.clone();
    std::thread::spawn(move || {
        SPEAKING.store(true, Ordering::SeqCst);
        // A short reply said before ("Opening Notepad.") is kept on this PC and plays at once.
        let key = cache_key(&cfg, &t);
        let r = match cache_get(&key) {
            Some(bytes) => play(Feed::whole(&bytes), mine),
            None => match crate::brain::speech_stream(&cfg, &t) {
                // The audio plays while it is still arriving, instead of after all of it has come.
                Ok(resp) => {
                    let feed = Feed::new();
                    let filler = feed.clone();
                    let keep = t.chars().count() <= CACHE_MAX_CHARS;
                    let reader = std::thread::spawn(move || {
                        let all = filler.fill_from(resp, mine);
                        if keep {
                            if let Some(all) = all {
                                cache_put(&key, &all);
                            }
                        }
                    });
                    let r = play(feed, mine);
                    let _ = reader.join();
                    r
                }
                Err(e) => Err(format!("speech not available: {e}")),
            },
        };
        SPEAKING.store(false, Ordering::SeqCst);
        SPOKE_AT.store(crate::metrics::now_ms(), Ordering::SeqCst);
        if let Err(e) = r {
            crate::live::note(&format!("speaking failed: {e}"));
        }
    });
}

/// Replies up to this long are kept on disk to be played again with no wait.
const CACHE_MAX_CHARS: usize = 80;
const CACHE_MAX_FILES: usize = 400;

fn cache_dir() -> Option<std::path::PathBuf> {
    Some(std::path::PathBuf::from(std::env::var("APPDATA").ok()?).join("Tandem").join("voice"))
}

fn cache_key(cfg: &Config, text: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let _ = cfg;
    "tandem-voice".hash(&mut h);
    // Each of Remy's voices keeps its own saved replies.
    crate::hover::pref_str("remy_voice").hash(&mut h);
    text.trim().to_lowercase().hash(&mut h);
    format!("{:016x}", h.finish())
}

fn cache_get(key: &str) -> Option<Vec<u8>> {
    let b = std::fs::read(cache_dir()?.join(format!("{key}.pcm"))).ok()?;
    (b.len() >= 2).then_some(b)
}

fn cache_put(key: &str, bytes: &[u8]) {
    let Some(d) = cache_dir() else { return };
    let _ = std::fs::create_dir_all(&d);
    if std::fs::read_dir(&d).map(|r| r.count()).unwrap_or(0) >= CACHE_MAX_FILES {
        return;
    }
    let _ = std::fs::write(d.join(format!("{key}.pcm")), bytes);
}

/// The 24 kHz samples to play, growing while they arrive.
#[derive(Clone)]
struct Feed {
    samples: Arc<std::sync::Mutex<Vec<f32>>>,
    done: Arc<AtomicBool>,
}

impl Feed {
    fn new() -> Self {
        Feed { samples: Arc::new(std::sync::Mutex::new(Vec::new())), done: Arc::new(AtomicBool::new(false)) }
    }

    fn whole(bytes: &[u8]) -> Self {
        let f = Feed::new();
        if let Ok(mut v) = f.samples.lock() {
            v.extend(to_f32(bytes));
        }
        f.done.store(true, Ordering::SeqCst);
        f
    }

    /// Reads the audio as it comes. Returns all of it when it arrived whole (to keep), else None.
    fn fill_from(&self, mut r: impl std::io::Read, mine: u64) -> Option<Vec<u8>> {
        let mut all = Vec::new();
        let mut buf = [0u8; 4096];
        let mut odd: Option<u8> = None;
        let mut whole = true;
        loop {
            if GEN.load(Ordering::SeqCst) != mine {
                whole = false;
                break;
            }
            match r.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    all.extend_from_slice(&buf[..n]);
                    let mut chunk: Vec<u8> = Vec::with_capacity(n + 1);
                    if let Some(b) = odd.take() {
                        chunk.push(b);
                    }
                    chunk.extend_from_slice(&buf[..n]);
                    if chunk.len() % 2 == 1 {
                        odd = chunk.pop();
                    }
                    if let Ok(mut v) = self.samples.lock() {
                        v.extend(to_f32(&chunk));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    whole = false;
                    break;
                }
            }
        }
        self.done.store(true, Ordering::SeqCst);
        (whole && all.len() >= 2).then_some(all)
    }
}

fn to_f32(bytes: &[u8]) -> impl Iterator<Item = f32> + '_ {
    bytes.chunks_exact(2).map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0)
}

fn play(feed: Feed, mine: u64) -> Result<(), String> {
    let host = cpal::default_host();
    let device = host.default_output_device().ok_or("no speaker found")?;
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let channels = usize::from(supported.channels().max(1));
    let out_rate = supported.sample_rate().0.max(1);
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();

    // Linear resampling from 24 kHz to whatever the speaker runs at, done as it plays. While the next
    // audio hasn't arrived yet, silence is played and the place is kept.
    let ratio = f64::from(RATE_IN) / f64::from(out_rate);
    let played = Arc::new(AtomicUsize::new(0));
    let next = {
        let samples = feed.samples.clone();
        let done = feed.done.clone();
        let played = played.clone();
        let mut p = 0f64;
        move || -> f32 {
            if GEN.load(Ordering::SeqCst) != mine {
                return 0.0;
            }
            let Ok(v) = samples.try_lock() else { return 0.0 };
            let a = p as usize;
            let finished = done.load(Ordering::SeqCst);
            if a + 1 >= v.len() && !finished {
                return 0.0;
            }
            let Some(&s0) = v.get(a) else {
                played.store(a, Ordering::SeqCst);
                return 0.0;
            };
            let s1 = v.get(a + 1).copied().unwrap_or(s0);
            let f = (p - a as f64) as f32;
            p += ratio;
            played.store(p as usize, Ordering::SeqCst);
            s0 + (s1 - s0) * f
        }
    };
    let err = |e| eprintln!("Tandem speaker: {e}");
    let stream = match format {
        cpal::SampleFormat::F32 => {
            let mut next = next;
            device.build_output_stream(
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
            )
        }
        cpal::SampleFormat::I16 => {
            let mut next = next;
            device.build_output_stream(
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
            )
        }
        other => return Err(format!("speaker format {other:?} isn't supported")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    let started = std::time::Instant::now();
    loop {
        if GEN.load(Ordering::SeqCst) != mine {
            break;
        }
        let len = feed.samples.lock().map(|v| v.len()).unwrap_or(0);
        if feed.done.load(Ordering::SeqCst) && played.load(Ordering::SeqCst) + 1 >= len {
            if len == 0 {
                return Err("no audio came back".into());
            }
            break;
        }
        if started.elapsed() > Duration::from_secs(60) {
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    if GEN.load(Ordering::SeqCst) == mine {
        // Let what is already queued in the speaker finish.
        std::thread::sleep(Duration::from_millis(350));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::short;

    #[test]
    fn trims_links_and_long_text() {
        assert_eq!(short("See **this** at https://x.com now"), "See this at now");
        let long = "Sentence one is here. ".repeat(40);
        let s = short(&long);
        assert!(s.chars().count() <= 320 && s.ends_with('.'));
    }
}
