// Who is using Tandem. The public app has no shared key: each person signs in with their own
// account (from the website), and every server call carries that sign-in. The admin app (built
// with the "admin" feature, only published privately) sends the admin key instead.
//
// Signing in: the app makes a long random code, opens the website's sign-up page with it, and
// asks the server every two seconds whether that page has handed over a sign-in (server route
// /api/handoff). The sign-in is kept in Windows Credential Manager (not in Tandem's files) and
// refreshed through Tandem's own server (/api/session), so the app never talks to Supabase.
//
// Usage: while Remy is working, the app reports the time to /api/usage. When the free plan's
// daily time is used up the server answers 402, and the app opens the plans page once a day.
// The admin app uses only part of this file (no sign-in), which is fine.
#![cfg_attr(feature = "admin", allow(dead_code, unused_imports))]

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use reqwest::header::{HeaderMap, HeaderValue};
use serde::Deserialize;

static APP: OnceLock<tauri::AppHandle> = OnceLock::new();

/// Milliseconds since start when Remy last did work (a server call for a job).
static LAST_WORK: AtomicU64 = AtomicU64::new(0);

fn ms() -> u64 {
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Marks that Remy is working right now (called for every job request to the server).
pub fn touch() {
    LAST_WORK.store(ms().max(1), Ordering::SeqCst);
}

fn pill(text: &str) {
    if let Some(app) = APP.get() {
        crate::ui::pill(app, "error", text.to_string(), 0);
    }
    crate::live::note(text);
}

fn open_in_browser(url: &str) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer.exe").arg(url).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = url;
    }
}

#[cfg(feature = "admin")]
mod mode {
    use super::*;

    pub fn headers() -> HeaderMap {
        let mut h = HeaderMap::new();
        if let Ok(v) = HeaderValue::from_str(&crate::server::key()) {
            h.insert("x-tandem-key", v);
        }
        h
    }
    pub fn signed_in() -> bool {
        true
    }
    pub fn start() {}
    pub fn signed_out() {}
    pub fn limit_reached() {}
}

#[cfg(not(feature = "admin"))]
mod mode {
    use super::*;

    /// Where the sign-in is kept in Windows Credential Manager. Deliberately not "Tandem:...",
    /// which is the prefix of the secrets agents may type.
    const VAULT_NAME: &str = "TandemApp/session";

    struct Session {
        access: String,
        refresh: String,
        until: Instant,
    }

    static SESSION: Mutex<Option<Session>> = Mutex::new(None);
    static SIGNING_IN: AtomicBool = AtomicBool::new(false);
    static PAYWALL_DAY: AtomicU64 = AtomicU64::new(0);

    #[derive(Deserialize)]
    struct Fresh {
        #[serde(default)]
        access_token: String,
        #[serde(default)]
        refresh_token: String,
        #[serde(default)]
        expires_in: u64,
    }

    fn client() -> Option<reqwest::blocking::Client> {
        reqwest::blocking::Client::builder().timeout(Duration::from_secs(15)).build().ok()
    }

    /// Swaps a refresh token for a new session through Tandem's server, and keeps it.
    fn refresh_with(refresh: &str) -> Result<(), String> {
        let c = client().ok_or("no network client")?;
        let r = c
            .post(format!("{}/api/session", crate::server::base()))
            .json(&serde_json::json!({ "refresh_token": refresh }))
            .send()
            .map_err(|e| e.to_string())?;
        if r.status().as_u16() == 401 {
            return Err("expired".into());
        }
        if !r.status().is_success() {
            return Err(format!("server said {}", r.status()));
        }
        let f: Fresh = r.json().map_err(|e| e.to_string())?;
        if f.access_token.is_empty() || f.refresh_token.is_empty() {
            return Err("no session".into());
        }
        crate::vault::save(VAULT_NAME, &f.refresh_token);
        *SESSION.lock().unwrap_or_else(|e| e.into_inner()) = Some(Session {
            access: f.access_token,
            refresh: f.refresh_token,
            until: Instant::now() + Duration::from_secs(f.expires_in.clamp(60, 24 * 3600)),
        });
        Ok(())
    }

    /// The current access token, refreshed first when it is about to run out.
    fn access() -> Option<String> {
        let (tok, refresh, stale) = {
            let g = SESSION.lock().unwrap_or_else(|e| e.into_inner());
            let s = g.as_ref()?;
            (s.access.clone(), s.refresh.clone(), s.until.saturating_duration_since(Instant::now()) < Duration::from_secs(90))
        };
        if !stale {
            return Some(tok);
        }
        match refresh_with(&refresh) {
            Ok(()) => SESSION.lock().ok()?.as_ref().map(|s| s.access.clone()),
            Err(e) if e == "expired" => {
                signed_out();
                None
            }
            Err(_) => Some(tok),
        }
    }

    pub fn headers() -> HeaderMap {
        let mut h = HeaderMap::new();
        if let Some(t) = access() {
            if let Ok(v) = HeaderValue::from_str(&format!("Bearer {t}")) {
                h.insert(reqwest::header::AUTHORIZATION, v);
            }
        }
        h
    }

    pub fn signed_in() -> bool {
        SESSION.lock().map(|g| g.is_some()).unwrap_or(false)
    }

    fn device_code() -> String {
        use std::hash::{BuildHasher, Hasher};
        let seed = std::collections::hash_map::RandomState::new();
        let mut out = String::new();
        let abc = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
        let mut n = 0u64;
        while out.len() < 48 {
            let mut h = seed.build_hasher();
            h.write_u64(n);
            h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
            for b in h.finish().to_le_bytes() {
                if out.len() < 48 {
                    out.push(abc[(b as usize) % abc.len()] as char);
                }
            }
            n += 1;
        }
        out
    }

    /// Opens the website to sign in, and waits (up to 10 minutes) for the page to hand it over.
    fn begin_sign_in() {
        if SIGNING_IN.swap(true, Ordering::SeqCst) {
            return;
        }
        std::thread::spawn(|| {
            let device = device_code();
            pill("Sign in to start: your browser is opening Tandem's sign-in page.");
            open_in_browser(&format!("{}/signup?device={device}", crate::server::base()));
            let started = Instant::now();
            let mut done = false;
            while started.elapsed() < Duration::from_secs(600) {
                std::thread::sleep(Duration::from_secs(2));
                let Some(c) = client() else { continue };
                let Ok(r) = c
                    .post(format!("{}/api/handoff", crate::server::base()))
                    .json(&serde_json::json!({ "device": device, "redeem": true }))
                    .send()
                else {
                    continue;
                };
                let Ok(v) = r.json::<serde_json::Value>() else { continue };
                if let Some(t) = v.get("refresh_token").and_then(|t| t.as_str()) {
                    done = refresh_with(t).is_ok();
                    break;
                }
            }
            SIGNING_IN.store(false, Ordering::SeqCst);
            if done {
                if let Some(app) = APP.get() {
                    crate::ui::pill(app, "done", "You're signed in. Say \"Remy\" and what you want done.".to_string(), 0);
                }
            } else {
                pill("Sign-in didn't finish. Say \"Remy\" or open Tandem from the tray to try again.");
            }
        });
    }

    pub fn start() {
        match crate::vault::read_named(VAULT_NAME) {
            Some(refresh) => {
                std::thread::spawn(move || match refresh_with(&refresh) {
                    Ok(()) => {}
                    Err(e) if e == "expired" => signed_out(),
                    Err(_) => {
                        // Offline for now: keep the saved sign-in and try again on the next call.
                        *SESSION.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some(Session { access: String::new(), refresh, until: Instant::now() });
                    }
                });
            }
            None => begin_sign_in(),
        }
    }

    /// The server said this sign-in is no good any more: forget it and sign in again.
    pub fn signed_out() {
        *SESSION.lock().unwrap_or_else(|e| e.into_inner()) = None;
        crate::vault::forget(VAULT_NAME);
        begin_sign_in();
    }

    /// The free plan's time for today is used up: say so, and show the plans once a day.
    pub fn limit_reached() {
        let day = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() / 86_400).unwrap_or(0);
        pill("You've used today's free time with Remy. Upgrade to keep going, or come back tomorrow.");
        if PAYWALL_DAY.swap(day, Ordering::SeqCst) != day {
            open_in_browser(&format!("{}/plans?reason=limit", crate::server::base()));
        }
    }
}

pub use mode::{headers, limit_reached, signed_in, signed_out};

/// Starts sign-in (public app) and the usage reports. Call once at start.
pub fn start(app: tauri::AppHandle) {
    let _ = APP.set(app);
    mode::start();
    #[cfg(not(feature = "admin"))]
    std::thread::spawn(|| {
        // Every 30 s: if Remy worked during that time, report 30 s of use.
        let mut last_tick = ms();
        loop {
            std::thread::sleep(Duration::from_secs(30));
            let now = ms();
            let worked = LAST_WORK.load(Ordering::SeqCst);
            if worked > last_tick.saturating_sub(5_000) && signed_in() {
                let secs = ((now - last_tick) / 1000).min(60);
                if let Ok(c) = reqwest::blocking::Client::builder().timeout(Duration::from_secs(10)).build() {
                    if let Ok(r) = c
                        .post(format!("{}/api/usage", crate::server::base()))
                        .headers(headers())
                        .json(&serde_json::json!({ "seconds": secs }))
                        .send()
                    {
                        if let Ok(v) = r.json::<serde_json::Value>() {
                            let used = v.get("used").and_then(|x| x.as_u64()).unwrap_or(0);
                            let limit = v.get("limit").and_then(|x| x.as_u64()).unwrap_or(0);
                            if limit > 0 && used >= limit {
                                limit_reached();
                            }
                        }
                    }
                }
            }
            last_tick = now;
        }
    });
}

/// Reacts to the server's answer to a call: a lapsed sign-in or a used-up plan.
pub fn on_status(code: u16, body: &str) {
    match code {
        401 if body.contains("signed_out") => signed_out(),
        402 => limit_reached(),
        _ => {}
    }
}
