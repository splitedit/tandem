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
    if !cfg.speak {
        return;
    }
    let t = short(text);
    if t.is_empty() {
        return;
    }
    let mine = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let cfg = cfg.clone();
    std::thread::spawn(move || match crate::brain::speech(&cfg, &t) {
        Ok(bytes) => {
            // Cut off while the audio was coming: nothing to say any more.
            if GEN.load(Ordering::SeqCst) != mine {
                return;
            }
            SPEAKING.store(true, Ordering::SeqCst);
            let r = play(&bytes, mine);
            SPEAKING.store(false, Ordering::SeqCst);
            SPOKE_AT.store(crate::metrics::now_ms(), Ordering::SeqCst);
            if let Err(e) = r {
                crate::live::note(&format!("speaking failed: {e}"));
            }
        }
        Err(e) => crate::live::note(&format!("speech not available: {e}")),
    });
}

fn play(bytes: &[u8], mine: u64) -> Result<(), String> {
    let pcm: Vec<f32> = bytes
        .chunks_exact(2)
        .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0)
        .collect();
    if pcm.is_empty() {
        return Err("no audio came back".into());
    }
    let host = cpal::default_host();
    let device = host.default_output_device().ok_or("no speaker found")?;
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let channels = usize::from(supported.channels().max(1));
    let out_rate = supported.sample_rate().0.max(1);
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();

    // Linear resampling from 24 kHz to whatever the speaker runs at.
    let ratio = f64::from(RATE_IN) / f64::from(out_rate);
    let n_out = (pcm.len() as f64 / ratio) as usize;
    let mut mono = Vec::with_capacity(n_out);
    for i in 0..n_out {
        let p = i as f64 * ratio;
        let a = p as usize;
        let f = (p - a as f64) as f32;
        let s0 = pcm[a.min(pcm.len() - 1)];
        let s1 = pcm.get(a + 1).copied().unwrap_or(s0);
        mono.push(s0 + (s1 - s0) * f);
    }
    let total = mono.len();
    let samples = Arc::new(mono);
    let pos = Arc::new(AtomicUsize::new(0));
    let feed = {
        let samples = samples.clone();
        let pos = pos.clone();
        move || -> f32 {
            if GEN.load(Ordering::SeqCst) != mine {
                return 0.0;
            }
            let i = pos.fetch_add(1, Ordering::SeqCst);
            samples.get(i).copied().unwrap_or(0.0)
        }
    };
    let err = |e| eprintln!("Tandem speaker: {e}");
    let stream = match format {
        cpal::SampleFormat::F32 => device.build_output_stream(
            &config,
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                for frame in data.chunks_mut(channels) {
                    let s = feed();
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
                    let s = (feed().clamp(-1.0, 1.0) * 32767.0) as i16;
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
    while GEN.load(Ordering::SeqCst) == mine && pos.load(Ordering::SeqCst) < total {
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
