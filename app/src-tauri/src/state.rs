// State shared by the hotkey thread, the flow and the agent threads.
use crate::config::Config;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Mutex};

/// Loudness (0..1) above which we call it speech.
const SPEECH_LEVEL: f32 = 0.10;

/// Watches the microphone level to know when you have said something and then paused.
pub struct Vad {
    start: std::time::Instant,
    last_voice: AtomicU64,
    spoke: AtomicBool,
}

impl Vad {
    pub fn new() -> Self {
        Self {
            start: std::time::Instant::now(),
            last_voice: AtomicU64::new(0),
            spoke: AtomicBool::new(false),
        }
    }

    fn now(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    pub fn reset(&self) {
        self.spoke.store(false, Ordering::SeqCst);
        self.last_voice.store(self.now(), Ordering::SeqCst);
    }

    pub fn feed(&self, level: f32) {
        if level > SPEECH_LEVEL {
            self.last_voice.store(self.now(), Ordering::SeqCst);
            self.spoke.store(true, Ordering::SeqCst);
        }
    }

    /// Speech happened and it has been quiet for at least `ms`.
    pub fn paused(&self, ms: u64) -> bool {
        self.spoke.load(Ordering::SeqCst)
            && self.now().saturating_sub(self.last_voice.load(Ordering::SeqCst)) >= ms
    }

    pub fn spoke(&self) -> bool {
        self.spoke.load(Ordering::SeqCst)
    }

    pub fn clear_spoke(&self) {
        self.spoke.store(false, Ordering::SeqCst);
    }
}

pub struct Shared {
    pub cfg: Config,
    /// Bumped by Stop/Esc; every running job compares its own id against it and quits.
    pub run: AtomicU64,
    /// At least one job (thinking or agents) is in progress.
    pub busy: AtomicBool,
    /// How many jobs are in progress. You can ask for more while earlier ones run.
    pub jobs: AtomicUsize,
    /// Bumped every time listening starts or ends, so the pause watcher knows when to quit.
    pub listen: AtomicU64,
    /// Gives every agent, across all jobs, its own number (and so its own cursor colour).
    pub next_agent: AtomicUsize,
    pub vad: Vad,
    /// The window that was in front when you started talking (the pill never takes focus,
    /// but we remember it anyway).
    pub foreground: AtomicIsize,
    pub recorder: Mutex<Option<crate::voice::Recorder>>,
    /// The last few things said by you and by Tandem, so "do that again" makes sense.
    talk: Mutex<Vec<String>>,
    ask: Mutex<Option<mpsc::Sender<bool>>>,
}

impl Shared {
    pub fn new(cfg: Config) -> Self {
        Self {
            cfg,
            run: AtomicU64::new(0),
            busy: AtomicBool::new(false),
            jobs: AtomicUsize::new(0),
            listen: AtomicU64::new(0),
            next_agent: AtomicUsize::new(0),
            vad: Vad::new(),
            foreground: AtomicIsize::new(0),
            recorder: Mutex::new(None),
            talk: Mutex::new(Vec::new()),
            ask: Mutex::new(None),
        }
    }

    pub fn run_id(&self) -> u64 {
        self.run.load(Ordering::SeqCst)
    }

    pub fn cancelled(&self, id: u64) -> bool {
        self.run.load(Ordering::SeqCst) != id
    }

    pub fn talk_push(&self, line: String) {
        if let Ok(mut t) = self.talk.lock() {
            t.push(line);
            let n = t.len();
            if n > 10 {
                t.drain(..n - 10);
            }
        }
    }

    pub fn talk_snapshot(&self) -> Vec<String> {
        self.talk.lock().map(|t| t.clone()).unwrap_or_default()
    }

    /// Waits for the person to press Yes or No in the pill (or Stop). None = no answer.
    pub fn wait_answer(&self, id: u64, timeout: std::time::Duration) -> Option<bool> {
        let (tx, rx) = mpsc::channel();
        if let Ok(mut slot) = self.ask.lock() {
            *slot = Some(tx);
        }
        let started = std::time::Instant::now();
        while started.elapsed() < timeout {
            if self.cancelled(id) {
                return None;
            }
            if let Ok(v) = rx.recv_timeout(std::time::Duration::from_millis(200)) {
                return Some(v);
            }
        }
        None
    }

    pub fn answer(&self, yes: bool) {
        if let Ok(mut slot) = self.ask.lock() {
            if let Some(tx) = slot.take() {
                let _ = tx.send(yes);
            }
        }
    }
}
