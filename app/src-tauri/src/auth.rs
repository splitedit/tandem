// Who is using Tandem. The public app has no shared key: each person signs in with their own
// account (from the website), and every server call carries that sign-in. The admin app (built
// with the "admin" feature, only published privately) sends the admin key instead.
//
// Signing in happens on the app's own setup screen: an email code (server route /api/otp), or
// Google, which opens the website's sign-up page with a long random code; the app then asks the
// server every two seconds whether that page has handed over a sign-in (server route /api/handoff). The sign-in is kept in Windows Credential Manager (not in Tandem's files) and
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

/// Marks that Remy is working right now. Usage now counts only jobs and talking back (see start).
#[allow(dead_code)]
pub fn touch() {
    LAST_WORK.store(ms().max(1), Ordering::SeqCst);
}

fn pill(text: &str) {
    if let Some(app) = APP.get() {
        crate::ui::pill(app, "error", text.to_string(), 0);
    }
    crate::live::note(text);
}

/// Opens a web page in the default browser. Through Windows' "open" (ShellExecute), not explorer.exe:
/// explorer.exe opened the Documents folder instead when the address had more than one "&" part.
fn open_in_browser(url: &str) {
    #[cfg(windows)]
    {
        if crate::shell::open(url, "").is_err() {
            let _ = std::process::Command::new("rundll32.exe").args(["url.dll,FileProtocolHandler", url]).spawn();
        }
    }
    #[cfg(not(windows))]
    {
        let _ = crate::shell::open(url, "");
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
    pub fn account() -> serde_json::Value {
        serde_json::json!({ "signed_in": true, "admin": true, "plan": "admin" })
    }
    pub fn sign_in_web(_google: bool) {}
    pub fn email_send(_email: &str) -> Result<(), String> {
        Err("Not in the admin app.".into())
    }
    pub fn email_verify(_email: &str, _code: &str) -> Result<(), String> {
        Err("Not in the admin app.".into())
    }
    pub fn sign_out() {}
    pub fn need_sign_in() {}
    pub fn link_opened(_url: &str) {}
    pub fn note_usage(_used: u64, _limit: u64) {}
    pub fn setup_done() -> bool {
        true
    }
    pub fn setup_known() -> Option<bool> {
        Some(true)
    }
    pub fn save_setup_done() {}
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
        #[serde(default)]
        email: String,
        #[serde(default)]
        name: String,
        #[serde(default)]
        plan: String,
        #[serde(default)]
        used: u64,
        #[serde(default)]
        limit: u64,
        #[serde(default)]
        setup_done: bool,
    }

    /// Who is signed in, for the app's screens: email, first name, plan and today's use.
    static ACCOUNT: Mutex<Option<serde_json::Value>> = Mutex::new(None);

    fn client() -> Option<reqwest::blocking::Client> {
        reqwest::blocking::Client::builder().timeout(Duration::from_secs(15)).build().ok()
    }

    /// Swaps a refresh token for a new session through Tandem's server, and keeps it.
    fn refresh_with(refresh: &str) -> Result<(), String> {
        refresh_marking(refresh, false)
    }

    /// Refreshes the sign-in; with `mark`, also records on the account that setup is finished.
    /// One refresh at a time. Each refresh token works once: the server swaps it for a new one, and a
    /// used one sent again later makes the accounts service end the whole sign-in. So refreshes wait
    /// their turn, and a token another refresh already swapped is replaced by the current one.
    static REFRESHING: Mutex<()> = Mutex::new(());
    static RETIRED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    fn refresh_marking(given: &str, mark: bool) -> Result<(), String> {
        let _turn = REFRESHING.lock().unwrap_or_else(|e| e.into_inner());
        let mut refresh = given.to_string();
        let retired = RETIRED.lock().map(|r| r.iter().any(|t| t == given)).unwrap_or(false);
        if retired {
            let cur = SESSION.lock().ok().and_then(|g| g.as_ref().map(|s| (s.refresh.clone(), !s.access.is_empty() && s.until > Instant::now() + Duration::from_secs(90))));
            match cur {
                // Already refreshed by someone else and still good: nothing to do.
                Some((_, true)) if !mark => return Ok(()),
                Some((t, _)) => refresh = t,
                None => return Err("expired".into()),
            }
        }
        let refresh = refresh.as_str();
        let c = client().ok_or("no network client")?;
        let body = if mark {
            serde_json::json!({ "refresh_token": refresh, "setup_done": true })
        } else {
            serde_json::json!({ "refresh_token": refresh })
        };
        let r = c
            .post(format!("{}/api/session", crate::server::base()))
            .json(&body)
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
        if let Ok(mut r) = RETIRED.lock() {
            r.push(refresh.to_string());
            let n = r.len();
            if n > 50 {
                r.drain(..n - 50);
            }
        }
        crate::vault::save(VAULT_NAME, &f.refresh_token);
        let was = SESSION.lock().map(|g| g.as_ref().map(|s| !s.access.is_empty()).unwrap_or(false)).unwrap_or(false);
        *ACCOUNT.lock().unwrap_or_else(|e| e.into_inner()) = Some(serde_json::json!({
            "email": f.email, "name": f.name, "plan": if f.plan.is_empty() { "mortal".to_string() } else { f.plan.clone() },
            "used": f.used, "limit": f.limit, "setup_done": f.setup_done || mark,
        }));
        let newly_done = f.setup_done && !crate::hover::setup_done_here();
        *SESSION.lock().unwrap_or_else(|e| e.into_inner()) = Some(Session {
            access: f.access_token,
            refresh: f.refresh_token,
            until: Instant::now() + Duration::from_secs(f.expires_in.clamp(60, 24 * 3600)),
        });
        if !was || newly_done {
            changed();
        }
        Ok(())
    }

    /// Setup is finished on this account (saved in Tandem's accounts, so it follows the person).
    pub fn setup_done() -> bool {
        ACCOUNT.lock().ok().and_then(|a| a.as_ref().and_then(|v| v["setup_done"].as_bool())).unwrap_or(false)
    }

    /// What the account says about setup, once the account has been read (None before that).
    pub fn setup_known() -> Option<bool> {
        ACCOUNT.lock().ok().and_then(|a| a.as_ref().and_then(|v| v["setup_done"].as_bool()))
    }

    /// Records on the account that setup is finished (in the background).
    pub fn save_setup_done() {
        if let Some(v) = ACCOUNT.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            v["setup_done"] = serde_json::json!(true);
        }
        std::thread::spawn(|| {
            for _ in 0..3 {
                let refresh = SESSION.lock().ok().and_then(|g| g.as_ref().map(|s| s.refresh.clone())).unwrap_or_default();
                if refresh.is_empty() || refresh_marking(&refresh, true).is_ok() {
                    return;
                }
                std::thread::sleep(Duration::from_secs(5));
            }
        });
    }

    fn changed() {
        if let Some(app) = APP.get() {
            crate::hover::account_changed(app);
        }
    }

    /// What the app's screens show about the account.
    pub fn account() -> serde_json::Value {
        let mut v = ACCOUNT.lock().ok().and_then(|a| a.clone()).unwrap_or_else(|| serde_json::json!({}));
        v["signed_in"] = serde_json::json!(signed_in());
        v["signing_in"] = serde_json::json!(SIGNING_IN.load(Ordering::SeqCst));
        v
    }

    /// The server's latest count of today's use.
    pub fn note_usage(used: u64, limit: u64) {
        if let Ok(mut a) = ACCOUNT.lock() {
            if let Some(v) = a.as_mut() {
                v["used"] = serde_json::json!(used);
                v["limit"] = serde_json::json!(limit);
            }
        }
        changed();
    }

    /// Sends a 6-digit sign-in code to this email (route /api/otp).
    pub fn email_send(email: &str) -> Result<(), String> {
        let c = client().ok_or("No network")?;
        let r = c
            .post(format!("{}/api/otp", crate::server::base()))
            .json(&serde_json::json!({ "email": email.trim() }))
            .send()
            .map_err(|_| "Can't reach Tandem. Check your internet connection.".to_string())?;
        let ok = r.status().is_success();
        let v: serde_json::Value = r.json().unwrap_or_default();
        if ok {
            Ok(())
        } else {
            Err(v["error"].as_str().unwrap_or("Couldn't send the code. Try again.").to_string())
        }
    }

    /// Checks the emailed code and signs in with it.
    pub fn email_verify(email: &str, code: &str) -> Result<(), String> {
        let c = client().ok_or("No network")?;
        let r = c
            .post(format!("{}/api/otp", crate::server::base()))
            .json(&serde_json::json!({ "email": email.trim(), "code": code.trim() }))
            .send()
            .map_err(|_| "Can't reach Tandem. Check your internet connection.".to_string())?;
        let ok = r.status().is_success();
        let v: serde_json::Value = r.json().unwrap_or_default();
        if !ok {
            return Err(v["error"].as_str().unwrap_or("That code didn't work.").to_string());
        }
        let t = v["refresh_token"].as_str().ok_or("That code didn't work. Send a new code.")?;
        refresh_with(t).map_err(|_| "Signed in, but Tandem couldn't start your session. Try again.".to_string())
    }

    /// Signs out on this PC: forgets the saved sign-in.
    pub fn sign_out() {
        *SESSION.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *ACCOUNT.lock().unwrap_or_else(|e| e.into_inner()) = None;
        crate::vault::forget(VAULT_NAME);
        changed();
    }

    /// A job was asked for while signed out: show the sign-in screen (at most every 20 s).
    pub fn need_sign_in() {
        static LAST: AtomicU64 = AtomicU64::new(0);
        let now = ms();
        let last = LAST.load(Ordering::SeqCst);
        if last != 0 && now.saturating_sub(last) < 20_000 {
            return;
        }
        LAST.store(now.max(1), Ordering::SeqCst);
        if let Some(app) = APP.get() {
            crate::hover::show_setup(app);
        }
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

    static DEVICE: Mutex<Option<String>> = Mutex::new(None);

    /// The sign-up page sent the browser to tandem://signed-in?device=... (the "Open Tandem?"
    /// prompt): collect that sign-in now instead of waiting for the next check.
    pub fn link_opened(url: &str) {
        let device = url
            .split(['?', '&'])
            .find_map(|p| p.strip_prefix("device="))
            .map(|d| d.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect::<String>())
            .filter(|d| d.len() >= 32 && d.len() <= 128);
        let Some(device) = device else { return };
        if signed_in() {
            return;
        }
        std::thread::spawn(move || {
            for _ in 0..6 {
                let Some(c) = client() else { return };
                if let Ok(r) = c
                    .post(format!("{}/api/handoff", crate::server::base()))
                    .json(&serde_json::json!({ "device": device, "redeem": true }))
                    .send()
                {
                    if let Ok(v) = r.json::<serde_json::Value>() {
                        if let Some(t) = v.get("refresh_token").and_then(|t| t.as_str()) {
                            let _ = refresh_with(t);
                            SIGNING_IN.store(false, Ordering::SeqCst);
                            changed();
                            return;
                        }
                    }
                }
                if signed_in() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(1500));
            }
        });
    }

    fn page(device: &str, google: bool) -> String {
        format!("{}/signup?device={device}{}", crate::server::base(), if google { "&go=google" } else { "" })
    }

    /// Google sign-in: opens the website's sign-up page (straight into Google), and waits up to
    /// 10 minutes for the page to hand the sign-in over.
    pub fn sign_in_web(google: bool) {
        if SIGNING_IN.swap(true, Ordering::SeqCst) {
            // Already waiting: open the page again (the person may have closed it).
            if let Some(d) = DEVICE.lock().ok().and_then(|d| d.clone()) {
                open_in_browser(&page(&d, google));
            }
            return;
        }
        let device = device_code();
        if let Ok(mut d) = DEVICE.lock() {
            *d = Some(device.clone());
        }
        open_in_browser(&page(&device, google));
        changed();
        std::thread::spawn(move || {
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(600) && SIGNING_IN.load(Ordering::SeqCst) {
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
                    let _ = refresh_with(t);
                    break;
                }
            }
            SIGNING_IN.store(false, Ordering::SeqCst);
            if let Ok(mut d) = DEVICE.lock() {
                *d = None;
            }
            changed();
        });
    }

    pub fn start() {
        match crate::vault::read_named(VAULT_NAME) {
            Some(refresh) => {
                // Counts as signed in straight away (the screens don't flash the sign-in step); the
                // session is fetched now, and a lapsed one sends you back to sign in.
                *SESSION.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(Session { access: String::new(), refresh: refresh.clone(), until: Instant::now() });
                changed();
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
            // Not signed in yet: Tandem's window opens on the setup screens, where signing in is first.
            None => {
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_millis(1200));
                    if let Some(app) = APP.get() {
                        crate::hover::show_setup(app);
                    }
                });
            }
        }
    }

    /// The server said this sign-in is no good any more: forget it and sign in again.
    pub fn signed_out() {
        *SESSION.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *ACCOUNT.lock().unwrap_or_else(|e| e.into_inner()) = None;
        crate::vault::forget(VAULT_NAME);
        changed();
        need_sign_in();
    }

    /// The free plan's time for today is used up: say so, and show the plans once a day.
    pub fn limit_reached() {
        let day = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() / 86_400).unwrap_or(0);
        pill("You've used today's free Remy. Upgrade to keep going, or come back tomorrow.");
        if PAYWALL_DAY.swap(day, Ordering::SeqCst) != day {
            open_in_browser(&format!("{}/plans?reason=limit", crate::server::base()));
        }
    }
}

pub use mode::{account, email_send, email_verify, headers, limit_reached, link_opened, need_sign_in, note_usage, sign_in_web, save_setup_done, setup_known, sign_out, signed_in, signed_out};

/// Starts sign-in (public app) and the usage reports. Call once at start.
pub fn start(app: tauri::AppHandle) {
    let _ = APP.set(app);
    mode::start();
    #[cfg(not(feature = "admin"))]
    std::thread::spawn(|| {
        // Only time Remy is working counts: doing a job, or talking back. Listening for "Remy",
        // sitting idle and the setup screens never count. Checked every second, reported every 30 s.
        let mut counted = 0u64;
        let mut ticks = 0u32;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            if crate::hover::working() || crate::speak::busy() {
                counted += 1;
            }
            ticks += 1;
            if ticks < 30 {
                continue;
            }
            ticks = 0;
            if counted == 0 || !signed_in() {
                counted = 0;
                continue;
            }
            let secs = counted.min(60);
            counted = 0;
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
                        note_usage(used, limit);
                        if limit > 0 && used >= limit {
                            limit_reached();
                        }
                    }
                }
            }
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
