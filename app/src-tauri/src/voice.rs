// Records the microphone while you hold the Windows key, then hands back a 16 kHz mono WAV.
// The audio stream lives on its own thread (it can't move between threads); stop() ends it.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

pub const RATE: u32 = 16_000;
/// Longest single request we keep (about two minutes).
const MAX_SECONDS: usize = 120;

pub struct Recorder {
    stop: mpsc::Sender<()>,
    done: mpsc::Receiver<Result<Vec<u8>, String>>,
    buf: Arc<Mutex<Vec<f32>>>,
    rate: Arc<AtomicU32>,
    live: Arc<Mutex<Vec<f32>>>,
}

/// A second copy of the microphone audio for live speech recognition, drained as it arrives.
/// It keeps working after the recorder stops, so the last words are never lost.
#[derive(Clone)]
pub struct LiveTap {
    buf: Arc<Mutex<Vec<f32>>>,
    rate: Arc<AtomicU32>,
}

impl LiveTap {
    /// Everything heard since the last call, as 16 kHz mono 16-bit little-endian PCM.
    pub fn take_pcm16(&self) -> Vec<u8> {
        let samples = match self.buf.lock() {
            Ok(mut b) => std::mem::take(&mut *b),
            Err(_) => return Vec::new(),
        };
        if samples.is_empty() {
            return Vec::new();
        }
        let out = resample(&samples, self.rate.load(Ordering::SeqCst), RATE);
        let mut bytes = Vec::with_capacity(out.len() * 2);
        for s in out {
            let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        bytes
    }
}

impl Recorder {
    /// `on_level` gets the loudness (0..1) about 20 times a second, for the pill's bars.
    pub fn start(on_level: impl Fn(f32) + Send + Sync + 'static) -> Result<Self, String> {
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (done_tx, done_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let buf: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::new()));
        let rate = Arc::new(AtomicU32::new(RATE));
        let live: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::new()));
        let (tbuf, trate, tlive) = (buf.clone(), rate.clone(), live.clone());
        std::thread::spawn(move || {
            let r = record(stop_rx, ready_tx, on_level, tbuf, trate, tlive);
            let _ = done_tx.send(r);
        });
        match ready_rx.recv_timeout(std::time::Duration::from_secs(3)) {
            Ok(Ok(())) => Ok(Self {
                stop: stop_tx,
                done: done_rx,
                buf,
                rate,
                live,
            }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("the microphone did not start".into()),
        }
    }

    pub fn live_tap(&self) -> LiveTap {
        LiveTap {
            buf: self.live.clone(),
            rate: self.rate.clone(),
        }
    }

    /// Takes everything recorded since the last call as a WAV while the microphone keeps
    /// recording. This is how a phrase is handed over the moment you pause.
    pub fn take_wav(&self) -> Option<Vec<u8>> {
        let samples = {
            let mut b = self.buf.lock().ok()?;
            std::mem::take(&mut *b)
        };
        if samples.is_empty() {
            return None;
        }
        wav(&resample(&samples, self.rate.load(Ordering::SeqCst), RATE)).ok()
    }

    /// Drops what was kept for a WAV. Always-on listening only uses the live copy, so it calls this
    /// to keep memory flat.
    pub fn discard(&self) {
        if let Ok(mut b) = self.buf.lock() {
            b.clear();
        }
    }

    pub fn stop(self) -> Result<Vec<u8>, String> {
        let _ = self.stop.send(());
        self.done
            .recv_timeout(std::time::Duration::from_secs(5))
            .map_err(|_| "the recording did not finish".to_string())?
    }
}

fn record(
    stop: mpsc::Receiver<()>,
    ready: mpsc::Sender<Result<(), String>>,
    on_level: impl Fn(f32) + Send + Sync + 'static,
    buf: Arc<Mutex<Vec<f32>>>,
    rate: Arc<AtomicU32>,
    live: Arc<Mutex<Vec<f32>>>,
) -> Result<Vec<u8>, String> {
    let fail = |ready: &mpsc::Sender<Result<(), String>>, e: String| {
        let _ = ready.send(Err(e.clone()));
        e
    };
    let host = cpal::default_host();
    let device = match chosen(&host) {
        Some(d) => d,
        None => host.default_input_device().ok_or_else(|| fail(&ready, "no microphone found".into()))?,
    };
    let supported = device
        .default_input_config()
        .map_err(|e| fail(&ready, e.to_string()))?;
    let channels = usize::from(supported.channels().max(1));
    let in_rate = supported.sample_rate().0.max(1);
    rate.store(in_rate, Ordering::SeqCst);
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();

    let level = Arc::new(Mutex::new((0usize, 0f32)));
    let cap = in_rate as usize * MAX_SECONDS;
    let on_level = Arc::new(on_level);

    let push = {
        let buf = buf.clone();
        let level = level.clone();
        let on_level = on_level.clone();
        move |frames: &mut dyn Iterator<Item = f32>| {
            let mut mono = Vec::new();
            let mut acc = 0f32;
            let mut n = 0usize;
            let mut sum_sq = 0f32;
            for s in frames {
                acc += s;
                n += 1;
                if n == channels {
                    let v = acc / channels as f32;
                    sum_sq += v * v;
                    mono.push(v);
                    acc = 0.0;
                    n = 0;
                }
            }
            if let Ok(mut b) = buf.lock() {
                if b.len() < cap {
                    b.extend_from_slice(&mono);
                }
            }
            if let Ok(mut l) = live.lock() {
                // Drained every few milliseconds while streaming; capped in case nobody reads it.
                if l.len() < cap {
                    l.extend_from_slice(&mono);
                }
            }
            if let Ok(mut l) = level.lock() {
                l.0 += mono.len();
                l.1 = l.1.max((sum_sq / mono.len().max(1) as f32).sqrt());
                if l.0 >= in_rate as usize / 20 {
                    on_level((l.1 * 6.0).min(1.0));
                    *l = (0, 0.0);
                }
            }
        }
    };

    let err = |e| eprintln!("Tandem microphone: {e}");
    let stream = match format {
        cpal::SampleFormat::F32 => {
            let p = push;
            device.build_input_stream(
                &config,
                move |d: &[f32], _| p(&mut d.iter().copied()),
                err,
                None,
            )
        }
        cpal::SampleFormat::I16 => {
            let p = push;
            device.build_input_stream(
                &config,
                move |d: &[i16], _| p(&mut d.iter().map(|s| f32::from(*s) / 32768.0)),
                err,
                None,
            )
        }
        cpal::SampleFormat::U16 => {
            let p = push;
            device.build_input_stream(
                &config,
                move |d: &[u16], _| p(&mut d.iter().map(|s| (f32::from(*s) - 32768.0) / 32768.0)),
                err,
                None,
            )
        }
        other => {
            return Err(fail(
                &ready,
                format!("unsupported microphone format {other:?}"),
            ))
        }
    }
    .map_err(|e| fail(&ready, e.to_string()))?;
    stream.play().map_err(|e| fail(&ready, e.to_string()))?;
    let _ = ready.send(Ok(()));

    let _ = stop.recv();
    drop(stream);

    let samples = buf.lock().map(|b| b.clone()).unwrap_or_default();
    wav(&resample(&samples, in_rate, RATE))
}

fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let ratio = f64::from(from) / f64::from(to);
    let out_len = (input.len() as f64 / ratio) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let a = pos.floor() as usize;
        let t = (pos - a as f64) as f32;
        let x0 = input.get(a).copied().unwrap_or(0.0);
        let x1 = input.get(a + 1).copied().unwrap_or(x0);
        out.push(x0 + (x1 - x0) * t);
    }
    out
}

fn wav(samples: &[f32]) -> Result<Vec<u8>, String> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut cur = std::io::Cursor::new(Vec::new());
    {
        let mut w = hound::WavWriter::new(&mut cur, spec).map_err(|e| e.to_string())?;
        for s in samples {
            let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
            w.write_sample(v).map_err(|e| e.to_string())?;
        }
        w.finalize().map_err(|e| e.to_string())?;
    }
    Ok(cur.into_inner())
}

/// Roughly how many seconds of speech a WAV holds.
pub fn seconds(wav: &[u8]) -> f32 {
    (wav.len().saturating_sub(44) as f32) / (RATE as f32 * 2.0)
}

/// The microphone picked in setup or Settings ("mic", its name as Windows shows it), when it is
/// still plugged in. Otherwise the Windows default is used.
fn chosen(host: &cpal::Host) -> Option<cpal::Device> {
    let want = crate::hover::pref_str("mic");
    let want = want.trim().to_lowercase();
    if want.is_empty() || want == "default" {
        return None;
    }
    host.input_devices().ok()?.find(|d| {
        d.name().map(|n| {
            let n = n.to_lowercase();
            n == want || n.contains(&want) || want.contains(&n)
        }).unwrap_or(false)
    })
}
