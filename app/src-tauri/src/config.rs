// Where the app finds its server. The AI keys live on the server, never in the app.
// %APPDATA%\Tandem\config.json: {"api_base": "https://your-app.vercel.app", "api_key": "..."}
// TANDEM_API and TANDEM_KEY override the file (handy while developing).
// If there is no file, the built-in defaults below are used, so a fresh install just works.
// PRIVATE TEST BUILD ONLY: the default key is readable by anyone who has the installer.
// Replace it with per-user sign-in before any public release.
use serde::Deserialize;

const DEFAULT_API: &str = "https://tandem-one-gamma.vercel.app";
const DEFAULT_KEY: &str = "tandem-5DUw3p7Tjs23UdiuHP2f8ecHrY2Ykg5gIr-_AwCEDf8";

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
    /// TEST MODE (on for now): no step limit and no loop stopping, so an agent keeps going until it
    /// finishes, fails, or you press Esc. Set "unlimited": false in config.json for normal limits.
    #[serde(default = "yes")]
    pub unlimited: bool,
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

impl Default for Config {
    fn default() -> Self {
        Self {
            api_base: String::new(),
            api_key: String::new(),
            mouse_off: false,
            allow_mouse: true,
            unlimited: true,
            speak: true,
            install_id: String::new(),
            allowed_sites: Vec::new(),
            confirm_words: Vec::new(),
            record_browser: true,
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
    if cfg.api_key.trim().is_empty() {
        cfg.api_key = DEFAULT_KEY.to_string();
    }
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
