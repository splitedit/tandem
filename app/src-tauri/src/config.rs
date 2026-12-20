// Where the app finds its server. The AI keys live on the server, never in the app.
// %APPDATA%\Tandem\config.json: {"api_base": "https://your-app.vercel.app", "api_key": "..."}
// TANDEM_API and TANDEM_KEY override the file (handy while developing).
// The server address has a built-in default. The server key does not: it must come from
// config.json or TANDEM_KEY, so no key ships inside the installer. Without one, every server call
// fails with a message that says where to put it.
use serde::Deserialize;

const DEFAULT_API: &str = "https://tandem-one-gamma.vercel.app";

#[derive(Clone, Debug, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub api_base: String,
    #[serde(default)]
    pub api_key: String,
    /// Set "mouse_off": true in config.json to stop agents using the real mouse. The mouse is on by
    /// default, since many apps (browsers, Paint, video editors) can't be driven any other way.
    /// (The old "allow_mouse" setting is ignored on purpose: an early README example set it to
    /// false, which silently stopped every click, drag and scroll.)
    #[serde(default)]
    pub mouse_off: bool,
    /// Worked out from `mouse_off` when the file is read; the rest of the app asks this.
    #[serde(skip_deserializing, default = "yes")]
    pub allow_mouse: bool,
    /// TEST MODE (off by default): no step limit and no loop stopping, so an agent keeps going until
    /// it finishes, fails, or you press Esc. Set "unlimited": true in config.json to turn it on.
    #[serde(default)]
    pub unlimited: bool,
    /// Always listening: the microphone is on from the start and Tandem acts on speech that starts
    /// with the wake word. Only speech is streamed to the speech service, never silence or noise.
    /// Set "always_listen": false to use only the Windows key.
    #[serde(default = "yes")]
    pub always_listen: bool,
    /// Phase 5: the first time an agent works in an app, read its menus and shortcuts (never
    /// choosing anything) and keep them for later jobs. Set "learn_apps": false to turn it off.
    #[serde(default = "yes")]
    pub learn_apps: bool,
    /// A soft click when a spoken command is understood. "click_sound": false turns it off.
    #[serde(default = "yes")]
    pub click_sound: bool,
    /// The word that starts a request when always listening ("Remy, open Notepad"). An empty
    /// "wake_word" acts on all speech near the PC, which is not recommended.
    #[serde(default = "wake")]
    pub wake_word: String,
    /// Seconds after a request in which you can go on without the wake word.
    #[serde(default = "follow_up")]
    pub follow_up_secs: u64,
    /// false (the default): a sentence that is clearly a request ("open Chrome", "search jollof
    /// rice") is acted on without the wake word. true: only speech that starts with the wake word.
    #[serde(default)]
    pub wake_word_required: bool,
    /// Seconds after the wake word in which every sentence counts as a request (each request
    /// starts the count again). "Remy, sleep" ends it.
    #[serde(default = "awake")]
    pub awake_secs: u64,
    /// "flux": true makes always listening use Deepgram Flux, which ends a turn the moment you
    /// finish speaking. Off by default: in testing it misheard more than Nova-3 ("jollof rice" as
    /// "jolla forest"). If Flux can't be reached, Nova-3 is used by itself.
    #[serde(default)]
    pub flux: bool,
    /// How easily always listening hears you: 1 is normal, 2 hears quieter speech (and more
    /// background), 0.5 needs a louder voice.
    #[serde(default = "one")]
    pub mic_sensitivity: f32,
    /// After the live words, each request is heard once more by Whisper on the server, which gets
    /// names and unusual words ("Remy", "jollof rice") right more often. Needs GROQ_API_KEY on the
    /// server; without it the live words are used. "whisper": false turns it off.
    #[serde(default = "yes")]
    pub whisper: bool,
    /// Read Tandem's answers aloud. Set "speak": false in config.json to turn it off.
    #[serde(default = "yes")]
    pub speak: bool,
    /// A random id for this install, kept in %APPDATA%\Tandem\install_id. Sent with what Tandem saves,
    /// so memory can later be told apart per install. It names no person.
    #[serde(skip_deserializing)]
    pub install_id: String,
    /// Sites agents may use in Chrome, like ["youtube.com", "wikipedia.org"]. Empty: any site.
    #[serde(default)]
    pub allowed_sites: Vec<String>,
    /// Extra button words that always need your OK first (Buy, Pay, Send, Delete and the like
    /// always do).
    #[serde(default)]
    pub confirm_words: Vec<String>,
    /// Record a video of each Chrome job in %APPDATA%\Tandem\recordings. Set false to stop.
    #[serde(default = "yes")]
    pub record_browser: bool,
    /// Use Tandem's own debugging Chrome (started with remote debugging, profile folder in
    /// "chrome_debug_dir") for everything in Chrome. It's much faster than screenshots. Set
    /// "chrome_debug": false to use your normal Chrome instead.
    #[serde(default = "yes")]
    pub chrome_debug: bool,
    /// The debugging Chrome's profile folder (a copy of your Chrome profiles keeps your sign-ins).
    #[serde(default = "debug_dir")]
    pub chrome_debug_dir: String,
    /// The debugging Chrome's port.
    #[serde(default = "debug_port")]
    pub chrome_debug_port: u16,
    /// Telegram bot token from @BotFather. Empty = Telegram off.
    #[serde(default)]
    pub telegram_token: String,
    /// Your own Telegram chat id; only this chat can give jobs.
    #[serde(default)]
    pub telegram_chat: i64,
}

fn yes() -> bool {
    true
}

fn debug_dir() -> String {
    "C:\\ChromeDebug".into()
}

fn debug_port() -> u16 {
    9222
}

fn one() -> f32 {
    1.0
}

fn wake() -> String {
    "remy".into()
}

fn awake() -> u64 {
    120
}

fn follow_up() -> u64 {
    10
}

impl Default for Config {
    fn default() -> Self {
        Self {
            api_base: String::new(),
            api_key: String::new(),
            mouse_off: false,
            allow_mouse: true,
            unlimited: false,
            always_listen: true,
            learn_apps: true,
            click_sound: true,
            wake_word: wake(),
            follow_up_secs: follow_up(),
            wake_word_required: false,
            awake_secs: awake(),
            flux: false,
            mic_sensitivity: 1.0,
            whisper: true,
            speak: true,
            install_id: String::new(),
            allowed_sites: Vec::new(),
            confirm_words: Vec::new(),
            record_browser: true,
            chrome_debug: true,
            chrome_debug_dir: debug_dir(),
            chrome_debug_port: debug_port(),
            telegram_token: String::new(),
            telegram_chat: 0,
        }
    }
}

pub fn path() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|d| {
        std::path::PathBuf::from(d)
            .join("Tandem")
            .join("config.json")
    })
}

pub fn load() -> Config {
    let mut cfg = path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<Config>(&s).ok())
        .unwrap_or_default();
    if let Ok(v) = std::env::var("TANDEM_API") {
        cfg.api_base = v;
    }
    if let Ok(v) = std::env::var("TANDEM_KEY") {
        cfg.api_key = v;
    }
    if cfg.api_base.trim().is_empty() {
        cfg.api_base = DEFAULT_API.to_string();
    }
    cfg.api_key = cfg.api_key.trim().to_string();
    cfg.api_base = cfg.api_base.trim_end_matches('/').to_string();
    cfg.allow_mouse = !cfg.mouse_off;
    cfg.install_id = install_id();
    cfg
}

/// Reads this install's id, or makes and saves one the first time.
fn install_id() -> String {
    let file = path().map(|p| p.with_file_name("install_id"));
    if let Some(f) = &file {
        if let Ok(s) = std::fs::read_to_string(f) {
            let s = s.trim().to_string();
            if s.len() >= 8 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                return s;
            }
        }
    }
    let id = crate::state::new_uid();
    if let Some(f) = &file {
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(f, &id);
    }
    id
}
