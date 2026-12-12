// Where the app finds its server. The AI keys live on the server, never in the app.
// %APPDATA%\Tandem\config.json: {"api_base": "https://your-app.vercel.app", "api_key": "..."}
// TANDEM_API and TANDEM_KEY override the file (handy while developing).
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize, Default)]
pub struct Config {
    #[serde(default)]
    pub api_base: String,
    #[serde(default)]
    pub api_key: String,
    /// Allow agents to fall back to real mouse clicks when an app offers no accessible control.
    #[serde(default)]
    pub allow_mouse: bool,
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
    cfg.api_base = cfg.api_base.trim_end_matches('/').to_string();
    cfg
}
