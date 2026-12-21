// Where Tandem's server is, with nothing for the person to set up.
//
// The address (and, in the admin app only, the admin key) is baked in when CI builds it (see build.rs). Neither is
// read from or written to config.json, and neither appears as readable text in any file.
// When the website moves to a new domain, the server says so: at start the app asks the server
// it knows for the current address (/api/where) and uses that from then on. The answer is kept,
// scrambled, in %APPDATA%\Tandem\server.bin, so the move still works after the old domain is gone.
// TANDEM_API and TANDEM_KEY in the environment override everything (for development only).
use std::sync::RwLock;
use std::time::Duration;

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/embedded.rs"));
}

static BASE: RwLock<String> = RwLock::new(String::new());
static KEY: RwLock<String> = RwLock::new(String::new());

fn unscramble((data, pad): (&[u8], &[u8])) -> String {
    let bytes: Vec<u8> = data.iter().zip(pad).map(|(b, p)| b ^ p).collect();
    String::from_utf8(bytes).unwrap_or_default()
}

/// Same scrambling for what is kept on disk, with a fixed pad (it only has to not be readable).
fn scramble_file(text: &str) -> Vec<u8> {
    text.bytes().enumerate().map(|(i, b)| b ^ (0x5A ^ (i as u8).wrapping_mul(31))).collect()
}

fn unscramble_file(bytes: &[u8]) -> String {
    String::from_utf8(bytes.iter().enumerate().map(|(i, b)| b ^ (0x5A ^ (i as u8).wrapping_mul(31))).collect()).unwrap_or_default()
}

fn saved_path() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|d| std::path::PathBuf::from(d).join("Tandem").join("server.bin"))
}

/// Accepts only a plain https address with no path: "https://name.example".
fn clean(base: &str) -> Option<String> {
    let b = base.trim().trim_end_matches('/');
    let host = b.strip_prefix("https://")?;
    let ok = !host.is_empty()
        && host.len() <= 253
        && host.contains('.')
        && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    ok.then(|| b.to_string())
}

/// Sets the address and key once at start, before anything talks to the server.
pub fn init() {
    let mut base = unscramble(embedded::BASE);
    if let Some(saved) = saved_path().and_then(|p| std::fs::read(p).ok()).map(|b| unscramble_file(&b)).and_then(|s| clean(&s)) {
        base = saved;
    }
    // Only the admin app has a key; the public app signs in per person (auth.rs).
    let mut key = if cfg!(feature = "admin") { unscramble(embedded::KEY) } else { String::new() };
    if let Ok(v) = std::env::var("TANDEM_API") {
        base = v.trim().trim_end_matches('/').to_string();
    }
    if let Ok(v) = std::env::var("TANDEM_KEY") {
        if cfg!(feature = "admin") {
            key = v.trim().to_string();
        }
    }
    *BASE.write().unwrap_or_else(|e| e.into_inner()) = base;
    *KEY.write().unwrap_or_else(|e| e.into_inner()) = key;
}

pub fn base() -> String {
    BASE.read().map(|b| b.clone()).unwrap_or_default()
}

pub fn key() -> String {
    KEY.read().map(|k| k.clone()).unwrap_or_default()
}

/// True when this copy of the app knows where its server is (and, for the admin app, has its key).
pub fn ready() -> bool {
    !base().is_empty() && (!cfg!(feature = "admin") || !key().is_empty())
}

/// Asks the server for its current address and moves to it if it changed. Runs in the background.
pub fn follow_moves() {
    if std::env::var_os("TANDEM_API").is_some() {
        return;
    }
    std::thread::spawn(|| {
        let now = base();
        if now.is_empty() {
            return;
        }
        let Ok(c) = reqwest::blocking::Client::builder().timeout(Duration::from_secs(8)).build() else { return };
        let Ok(r) = c.get(format!("{now}/api/where")).send() else { return };
        // A moved site answers from its new address after a redirect: that address counts too.
        let landed = r.url().clone();
        let Ok(v) = r.json::<serde_json::Value>() else { return };
        let told = v.get("base").and_then(|b| b.as_str()).and_then(clean);
        let from_redirect = clean(&format!("{}://{}", landed.scheme(), landed.host_str().unwrap_or("")));
        let Some(next) = told.or(from_redirect) else { return };
        if next != now {
            *BASE.write().unwrap_or_else(|e| e.into_inner()) = next.clone();
            crate::live::note("The server moved to a new address; Tandem follows it from now on.");
        }
        if let Some(p) = saved_path() {
            let _ = std::fs::create_dir_all(p.parent().unwrap_or(std::path::Path::new(".")));
            let _ = std::fs::write(p, scramble_file(&next));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_https_addresses_are_taken() {
        assert_eq!(clean("https://trytandem.vercel.app/").as_deref(), Some("https://trytandem.vercel.app"));
        assert_eq!(clean("http://trytandem.vercel.app"), None);
        assert_eq!(clean("https://evil.example/path"), None);
        assert_eq!(clean("https://localhost"), None);
        assert_eq!(clean(""), None);
    }

    #[test]
    fn saved_address_round_trips_and_is_not_readable() {
        let s = scramble_file("https://trytandem.vercel.app");
        assert!(!String::from_utf8_lossy(&s).contains("tandem"));
        assert_eq!(unscramble_file(&s), "https://trytandem.vercel.app");
    }
}

/// Names of the services and models behind Tandem. They stay out of everything the app writes to
/// disk (tandem.log, metrics), the same as server addresses and keys.
const DISTINCT: [&str; 18] = [
    "deepseek", "gemini", "groq", "deepgram", "anthropic", "claude", "openai", "chatgpt", "whisper", "tavily", "firecrawl",
    "llama", "qwen", "kimi", "mistral", "vercel", "supabase", "cartesia",
];
/// Short names that are only a model name at the start of a word ("nova-3", "gpt-4o", "o3-mini").
const PREFIX: [&str; 3] = ["nova", "gpt", "sonnet"];

fn is_secretish(word: &str) -> bool {
    word.len() >= 32 && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
}

/// Returns `text` with links, key-like strings and service or model names replaced by neutral words.
pub fn scrub(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for piece in text.split_inclusive(char::is_whitespace) {
        let word = piece.trim_end();
        let gap = &piece[word.len()..];
        let lower = word.to_lowercase();
        let bare: String = lower.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '.').collect();
        let core = bare.trim_matches(|c: char| c == '.' || c == '-');
        let replaced = if lower.contains("://") || lower.starts_with("www.") || core.ends_with(".vercel.app") {
            Some("[link]")
        } else if is_secretish(word.trim_matches(|c: char| !c.is_ascii_alphanumeric())) {
            Some("[hidden]")
        } else if DISTINCT.iter().any(|n| core.contains(n)) || PREFIX.iter().any(|n| core.starts_with(n) && core.len() > n.len()) || core == "gpt" {
            Some("[service]")
        } else {
            None
        };
        match replaced {
            Some(r) => {
                out.push_str(r);
                out.push_str(gap);
            }
            None => out.push_str(piece),
        }
    }
    out
}

#[cfg(test)]
mod scrub_tests {
    use super::scrub;

    #[test]
    fn hides_links_names_and_keys_but_keeps_the_rest() {
        let long = "a".repeat(40);
        let s = scrub(&format!("POST https://trytandem.vercel.app/api/plan failed: DeepSeek said 429 (deepseek-chat), nova-3 dropped, {long}"));
        assert!(!s.to_lowercase().contains("deepseek"));
        assert!(!s.contains("vercel"));
        assert!(!s.contains("nova-3"));
        assert!(!s.contains(&long));
        assert!(s.contains("failed:"));
        assert!(s.contains("429"));
        assert_eq!(scrub("open Notepad and write my innovative novel list"), "open Notepad and write my innovative novel list");
    }
}
