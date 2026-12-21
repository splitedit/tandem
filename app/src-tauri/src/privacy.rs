//! Incognito shield (from Hover): Tandem doesn't read or photograph private browser windows
//! (Chrome Incognito, Edge InPrivate, Firefox private browsing, Tor) or password managers.
//! Password managers are always skipped; private browser windows are skipped while the shield is on
//! (Connections > Desktop access in the console; on by default).

use std::sync::atomic::{AtomicIsize, Ordering};

/// The last window whose toolbar showed it is private (found while reading its controls).
static PRIVATE_HWND: AtomicIsize = AtomicIsize::new(0);

const BROWSER_PRIVATE: [&str; 6] = ["private browsing", "inprivate", "incognito", "private window", "private session", "tor browser"];
const VAULT: [&str; 9] = ["1password", "bitwarden", "keychain", "keepass", "private vault", "vault backup", "authenticator", "credential manager", "lastpass"];

pub fn shield_on() -> bool {
    crate::hover::incognito_shield()
}

/// A password manager, or (shield on) a private browser window, judged by its title.
pub fn private_title(title: &str) -> bool {
    let t = title.to_lowercase();
    VAULT.iter().any(|w| t.contains(w)) || (shield_on() && BROWSER_PRIVATE.iter().any(|w| t.contains(w)))
}

/// A browser button that only private windows have ("Incognito", "InPrivate", "You've gone incognito").
pub fn private_label(title: &str, role: &str, name: &str) -> bool {
    if !shield_on() || !browser_title(title) {
        return false;
    }
    let role = role.to_lowercase();
    if !(role.contains("button") || role.contains("menu") || role.contains("toolbar")) {
        return false;
    }
    let n = name.trim().to_lowercase();
    matches!(n.as_str(), "incognito" | "inprivate" | "private" | "private browsing" | "private window" | "leave incognito" | "close incognito" | "you've gone incognito" | "tor")
        || BROWSER_PRIVATE.iter().any(|w| n.contains(w))
}

/// Browser windows only: an app's own "Private" button must not hide that app.
fn browser_title(title: &str) -> bool {
    let t = title.to_lowercase();
    ["google chrome", "microsoft edge", "microsoft\u{200b} edge", "mozilla firefox", "brave", "opera", "vivaldi", "chromium"].iter().any(|b| t.contains(b))
}

pub fn mark_private(hwnd: isize) {
    PRIVATE_HWND.store(hwnd, Ordering::SeqCst);
}

/// Is this window private (by its title, or because its toolbar showed it)?
pub fn private_window(hwnd: isize) -> bool {
    if hwnd != 0 && shield_on() && PRIVATE_HWND.load(Ordering::SeqCst) == hwnd {
        return true;
    }
    crate::input::info(hwnd).map(|w| private_title(&w.title)).unwrap_or(false)
}

pub const SKIPPED: &str = "This is a private window or a password manager, so Tandem doesn't read it or take pictures of it. To allow private browser windows, turn off Incognito shield in Tandem's Connections.";
