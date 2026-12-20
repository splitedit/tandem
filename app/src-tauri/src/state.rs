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

/// A short random id: time plus a counter, mixed. Used for jobs, agent runs and the install.
pub fn new_uid() -> String {
    use std::hash::{Hash, Hasher};
    static N: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    now.hash(&mut h);
    std::process::id().hash(&mut h);
    N.fetch_add(1, Ordering::SeqCst).hash(&mut h);
    format!("{:x}-{:08x}", (now / 1_000_000) as u64, h.finish() as u32)
}

/// The job that finished most recently, so "good", "you failed at this step..." and an explanation after
/// Esc are linked to the right run.
#[derive(Clone, Debug)]
pub struct LastJob {
    pub job_uid: String,
    pub ended: std::time::Instant,
    /// Stopped with Esc.
    pub stopped: bool,
    /// Stopped with no reason given yet: the next sentence that sounds like a fix is attached to it.
    pub awaiting_reason: bool,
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
    /// Jobs whose agents are running now (their ids).
    running: Mutex<Vec<String>>,
    last_job: Mutex<Option<LastJob>>,
    /// Finished jobs waiting out the 2 minutes after which no correction means it worked.
    awaiting_ok: Mutex<Vec<String>>,
    /// Jobs already marked as worked that way, so a late "good" doesn't count them twice.
    auto_ok: Mutex<Vec<String>>,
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
            running: Mutex::new(Vec::new()),
            last_job: Mutex::new(None),
            awaiting_ok: Mutex::new(Vec::new()),
            auto_ok: Mutex::new(Vec::new()),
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

    /// Forgets the conversation so far, so the next request starts fresh (used between benchmark jobs).
    pub fn talk_clear(&self) {
        if let Ok(mut t) = self.talk.lock() {
            t.clear();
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

    /// A job's agents have started.
    pub fn job_started(&self, job_uid: &str) {
        if let Ok(mut r) = self.running.lock() {
            r.push(job_uid.to_string());
        }
    }

    /// A job's agents have all finished (not stopped).
    pub fn job_finished(&self, job_uid: &str) {
        if let Ok(mut r) = self.running.lock() {
            r.retain(|j| j != job_uid);
        }
        if let Ok(mut l) = self.last_job.lock() {
            *l = Some(LastJob {
                job_uid: job_uid.to_string(),
                ended: std::time::Instant::now(),
                stopped: false,
                awaiting_reason: false,
            });
        }
    }

    /// Esc: every running job counts as failed, and the newest waits for a reason.
    pub fn jobs_stopped(&self) {
        let newest = self.running.lock().ok().and_then(|mut r| {
            let last = r.last().cloned();
            r.clear();
            last
        });
        if let (Some(job_uid), Ok(mut l)) = (newest, self.last_job.lock()) {
            *l = Some(LastJob {
                job_uid,
                ended: std::time::Instant::now(),
                stopped: true,
                awaiting_reason: true,
            });
        }
    }

    pub fn last_job(&self) -> Option<LastJob> {
        self.last_job.lock().ok().and_then(|l| l.clone())
    }

    /// Something was said after the last job, so it is no longer waiting for a reason.
    pub fn reason_heard(&self) {
        if let Ok(mut l) = self.last_job.lock() {
            if let Some(j) = l.as_mut() {
                j.awaiting_reason = false;
            }
        }
    }

    /// Feedback was recorded for the last job; later sentences don't apply to it again.
    pub fn forget_last_job(&self) {
        if let Ok(mut l) = self.last_job.lock() {
            *l = None;
        }
    }

    /// A job ended done: start waiting for a correction.
    pub fn await_ok(&self, job_uid: &str) {
        if let Ok(mut a) = self.awaiting_ok.lock() {
            a.push(job_uid.to_string());
        }
    }

    /// "good" or a correction came in: the job no longer waits. True when it was waiting.
    pub fn stop_awaiting_ok(&self, job_uid: &str) -> bool {
        self.awaiting_ok.lock().map_or(false, |mut a| {
            let n = a.len();
            a.retain(|j| j != job_uid);
            a.len() != n
        })
    }

    /// The 2 minutes are up with no correction: true when it should now count as worked.
    pub fn take_auto_ok(&self, job_uid: &str) -> bool {
        if !self.stop_awaiting_ok(job_uid) {
            return false;
        }
        if let Ok(mut d) = self.auto_ok.lock() {
            d.push(job_uid.to_string());
            let n = d.len();
            if n > 20 {
                d.drain(..n - 20);
            }
        }
        true
    }

    /// Already marked as worked after 2 minutes with no correction.
    pub fn was_auto_ok(&self, job_uid: &str) -> bool {
        self.auto_ok.lock().map_or(false, |d| d.iter().any(|j| j == job_uid))
    }

    pub fn answer(&self, yes: bool) {
        if let Ok(mut slot) = self.ask.lock() {
            if let Some(tx) = slot.take() {
                let _ = tx.send(yes);
            }
        }
    }
}
