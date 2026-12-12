// State shared by the hotkey thread, the flow and the agent threads.
use crate::config::Config;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{mpsc, Mutex};

pub struct Shared {
    pub cfg: Config,
    /// Bumped by Stop/Esc; every running job compares its own id against it and quits.
    pub run: AtomicU64,
    /// A job (thinking or agents) is in progress.
    pub busy: AtomicBool,
    /// The window that was in front when you started talking (the pill never takes focus,
    /// but we remember it anyway).
    pub foreground: AtomicIsize,
    pub recorder: Mutex<Option<crate::voice::Recorder>>,
    ask: Mutex<Option<mpsc::Sender<bool>>>,
}

impl Shared {
    pub fn new(cfg: Config) -> Self {
        Self {
            cfg,
            run: AtomicU64::new(0),
            busy: AtomicBool::new(false),
            foreground: AtomicIsize::new(0),
            recorder: Mutex::new(None),
            ask: Mutex::new(None),
        }
    }

    pub fn run_id(&self) -> u64 {
        self.run.load(Ordering::SeqCst)
    }

    pub fn cancelled(&self, id: u64) -> bool {
        self.run.load(Ordering::SeqCst) != id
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
