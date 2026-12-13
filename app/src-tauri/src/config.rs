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
    /// Let agents use the real mouse (click, double click, right click, scroll). On by default,
    /// since many apps (browsers and their extensions, video editors) can't be driven any other way.
    #[serde(default = "yes")]
    pub allow_mouse: bool,
    /// Read Tandem's answers aloud. Set "speak": false in config.json to turn it off.
    #[serde(default = "yes")]
    pub speak: bool,
}

fn yes() -> bool {
    true
}

impl Default for Config {
    fn default() -> Self {
        Self {
            api_base: String::new(),
            api_key: String::new(),
            allow_mouse: true,
            speak: true,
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
    cfg
}
