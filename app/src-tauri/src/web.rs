// Plain web requests need no agent. "Search YouTube for how to lose a guy" or "open github.com" is
// just an address, so it is built right here and opened in the default browser: no AI call, no
// screen reading, nothing to click. It runs the moment the sentence is complete.
//
// Only a short list of well-known sites and clear sentence shapes are handled. Anything else
// (a question, a vaguer request, a site not on the list) goes to the planner as before.

pub struct Hit {
    pub url: String,
    /// What to show in the pill: "YouTube for lofi beats", "github.com".
    pub label: String,
}

struct Site {
    names: &'static [&'static str],
    pretty: &'static str,
    home: &'static str,
    /// `{q}` is replaced by the encoded search words. Empty: this site has no search here.
    search: &'static str,
}

const SITES: &[Site] = &[
    Site { names: &["youtube", "you tube"], pretty: "YouTube", home: "https://www.youtube.com", search: "https://www.youtube.com/results?search_query={q}" },
    Site { names: &["google"], pretty: "Google", home: "https://www.google.com", search: "https://www.google.com/search?q={q}" },
    Site { names: &["google maps", "maps"], pretty: "Google Maps", home: "https://www.google.com/maps", search: "https://www.google.com/maps/search/{q}" },
    Site { names: &["bing"], pretty: "Bing", home: "https://www.bing.com", search: "https://www.bing.com/search?q={q}" },
    Site { names: &["duckduckgo", "duck duck go"], pretty: "DuckDuckGo", home: "https://duckduckgo.com", search: "https://duckduckgo.com/?q={q}" },
    Site { names: &["amazon"], pretty: "Amazon", home: "https://www.amazon.com", search: "https://www.amazon.com/s?k={q}" },
    Site { names: &["ebay"], pretty: "eBay", home: "https://www.ebay.com", search: "https://www.ebay.com/sch/i.html?_nkw={q}" },
    Site { names: &["wikipedia", "wiki"], pretty: "Wikipedia", home: "https://en.wikipedia.org", search: "https://en.wikipedia.org/w/index.php?search={q}" },
    Site { names: &["github"], pretty: "GitHub", home: "https://github.com", search: "https://github.com/search?q={q}" },
    Site { names: &["stack overflow", "stackoverflow"], pretty: "Stack Overflow", home: "https://stackoverflow.com", search: "https://stackoverflow.com/search?q={q}" },
    Site { names: &["reddit"], pretty: "Reddit", home: "https://www.reddit.com", search: "https://www.reddit.com/search/?q={q}" },
    Site { names: &["twitter"], pretty: "X", home: "https://x.com", search: "https://x.com/search?q={q}" },
    Site { names: &["spotify"], pretty: "Spotify", home: "https://open.spotify.com", search: "https://open.spotify.com/search/{q}" },
    Site { names: &["imdb"], pretty: "IMDb", home: "https://www.imdb.com", search: "https://www.imdb.com/find/?q={q}" },
    Site { names: &["tiktok"], pretty: "TikTok", home: "https://www.tiktok.com", search: "https://www.tiktok.com/search?q={q}" },
    Site { names: &["linkedin"], pretty: "LinkedIn", home: "https://www.linkedin.com", search: "https://www.linkedin.com/search/results/all/?keywords={q}" },
    Site { names: &["facebook"], pretty: "Facebook", home: "https://www.facebook.com", search: "https://www.facebook.com/search/top?q={q}" },
    Site { names: &["instagram"], pretty: "Instagram", home: "https://www.instagram.com", search: "" },
    Site { names: &["gmail"], pretty: "Gmail", home: "https://mail.google.com", search: "https://mail.google.com/mail/u/0/#search/{q}" },
    Site { names: &["google drive", "drive"], pretty: "Google Drive", home: "https://drive.google.com", search: "" },
    Site { names: &["netflix"], pretty: "Netflix", home: "https://www.netflix.com", search: "https://www.netflix.com/search?q={q}" },
    Site { names: &["chatgpt"], pretty: "ChatGPT", home: "https://chatgpt.com", search: "" },
    Site { names: &["claude"], pretty: "Claude", home: "https://claude.ai", search: "" },
];

/// Endings that make a bare domain look like a web address (and not a file name like notes.txt).
const TLDS: &[&str] = &[
    "com", "org", "net", "io", "co", "app", "dev", "ai", "gov", "edu", "info", "me", "tv", "ng", "uk", "us",
    "xyz", "site", "online", "shop", "store", "tech", "africa", "cloud", "ly", "gg", "to", "fm", "so", "sh",
];

fn site_by_name(name: &str) -> Option<&'static Site> {
    let n = name
        .trim()
        .trim_start_matches("the ")
        .trim_end_matches(" website")
        .trim_end_matches(" site")
        .trim_end_matches(" app")
        .trim_end_matches(" dot com")
        .trim();
    SITES.iter().find(|s| s.names.contains(&n))
}

fn encode(q: &str) -> String {
    let mut out = String::new();
    for b in q.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// "github.com", "www.example.org/page": a real-looking web address, else None.
fn domain(token: &str) -> Option<String> {
    let t = token.trim().trim_start_matches("https://").trim_start_matches("http://");
    if t.is_empty() || t.contains(' ') || !t.contains('.') {
        return None;
    }
    let host = t.split('/').next()?;
    let tld = host.rsplit('.').next()?;
    if !TLDS.contains(&tld) {
        return None;
    }
    if host.split('.').any(|l| l.is_empty() || !l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')) {
        return None;
    }
    let ok_rest = t[host.len()..]
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "-._~/?=&%#".contains(c));
    if !ok_rest {
        return None;
    }
    Some(format!("https://{t}"))
}

fn clean(cmd: &str) -> String {
    let mut s = cmd
        .to_lowercase()
        .trim()
        .trim_end_matches(['.', ',', '!', '?'])
        .trim()
        .to_string();
    loop {
        let before = s.clone();
        for lead in ["hey tandem ", "tandem ", "okay ", "ok ", "please ", "can you ", "could you ", "now ", "just "] {
            if let Some(rest) = s.strip_prefix(lead) {
                s = rest.trim_start().to_string();
            }
        }
        if s == before {
            break;
        }
    }
    s
}

fn search_hit(site: &Site, q: &str) -> Option<Hit> {
    let q = q
        .trim()
        .trim_start_matches("for ")
        .trim_start_matches("up ")
        .trim();
    if q.is_empty() || q.chars().count() > 140 || site.search.is_empty() {
        return None;
    }
    Some(Hit {
        url: site.search.replace("{q}", &encode(q)),
        label: format!("{} for {}", site.pretty, q),
    })
}

/// "open a new tab and search X": the browser's default window already opens links in a new tab,
/// so the whole sentence is just a web search.
fn strip_new_tab(s: &str) -> Option<String> {
    if !s.contains("new tab") {
        return None;
    }
    let mut t = s.to_string();
    for p in [
        "open a new tab and ", "open a new tab then ", "open a new tab to ", "open new tab and ", "open a new tab, ",
        "open up a new tab and ", "open a new tab ", "open new tab ", "new tab and ", "new tab, ",
    ] {
        if let Some(rest) = t.strip_prefix(p) {
            t = rest.trim_start().to_string();
            break;
        }
    }
    for p in [" in a new tab", " in new tab", " in another tab", " in a new window"] {
        if let Some(rest) = t.strip_suffix(p) {
            t = rest.trim_end().to_string();
        }
    }
    (!t.contains("new tab")).then_some(t)
}

/// "open chrome and search X", "search X in chrome": the default browser is where a search opens
/// anyway, so the browser words are dropped and the rest is handled as a plain search.
fn strip_browser(s: &str) -> Option<String> {
    let mut t = s.to_string();
    let mut changed = false;
    for p in [
        "open google chrome and ", "open chrome and ", "open the browser and ", "open my browser and ",
        "open a browser and ", "launch chrome and ", "launch google chrome and ", "open google chrome then ",
        "open chrome then ", "open chrome to ", "open chrome and then ", "in chrome, ", "on chrome, ",
    ] {
        if let Some(rest) = t.strip_prefix(p) {
            t = rest.trim_start().to_string();
            changed = true;
            break;
        }
    }
    for p in [" in google chrome", " on google chrome", " in chrome", " on chrome", " in the browser", " on the browser", " in my browser"] {
        if let Some(rest) = t.strip_suffix(p) {
            t = rest.trim_end().to_string();
            changed = true;
            break;
        }
    }
    changed.then_some(t)
}

/// The address for a plain "open a site" or "search a site" request, or None.
pub fn url_for(cmd: &str) -> Option<Hit> {
    let s = clean(cmd);
    if s.is_empty() || s.contains('\n') {
        return None;
    }
    if let Some(rest) = strip_new_tab(&s).or_else(|| strip_browser(&s)) {
        if let Some(h) = url_for(&rest) {
            return Some(h);
        }
        // No site named: a search typed into a new tab goes to Google.
        for verb in ["search for ", "search up ", "search ", "look up ", "lookup ", "find "] {
            if let Some(q) = rest.strip_prefix(verb) {
                return search_hit(site_by_name("google")?, q);
            }
        }
        return None;
    }

    // "open youtube", "go to github.com"
    for verb in ["open up ", "open ", "go to ", "goto ", "visit ", "take me to ", "launch "] {
        if let Some(target) = s.strip_prefix(verb) {
            if let Some(site) = site_by_name(target) {
                return Some(Hit { url: site.home.to_string(), label: site.pretty.to_string() });
            }
            if let Some(url) = domain(target) {
                let label = url.trim_start_matches("https://").to_string();
                return Some(Hit { url, label });
            }
            return None;
        }
    }

    // "google lofi beats"
    if let Some(rest) = s.strip_prefix("google ") {
        if site_by_name(rest).is_none() {
            return search_hit(site_by_name("google")?, rest);
        }
    }

    for verb in ["search for ", "search up ", "search ", "look up ", "lookup ", "find ", "play ", "watch "] {
        let Some(rest) = s.strip_prefix(verb) else { continue };
        let play = verb == "play " || verb == "watch ";

        // "search youtube for how to lose a guy", "search youtube how to lose a guy"
        for site in SITES {
            for name in site.names {
                if let Some(after) = rest.strip_prefix(name) {
                    if let Some(q) = after.strip_prefix(" for ").or_else(|| after.strip_prefix(' ')) {
                        if !q.trim().is_empty() {
                            return search_hit(site, q);
                        }
                    }
                }
            }
        }

        // "search for how to lose a guy on youtube"
        for sep in [" on ", " in ", " at ", " using ", " from ", " with "] {
            if let Some(i) = rest.rfind(sep) {
                if let Some(site) = site_by_name(&rest[i + sep.len()..]) {
                    let q = &rest[..i];
                    // Playing something only makes sense on a site that plays it.
                    if play && !matches!(site.pretty, "YouTube" | "Spotify" | "Netflix") {
                        return None;
                    }
                    return search_hit(site, q);
                }
            }
        }

        // "search how to lose a guy in 10 days": a plain search command opens Google in the browser.
        // It is not answered in the chat bubble. (Questions like "when was X released" are different:
        // those have no search word and still get an answer.) Anything about "this", "my" or "here"
        // is about the person's own screen or files, so it is left to the planner.
        let own = [" this ", " my ", " here", " the document", " the page", " the file", " the folder"];
        let padded = format!(" {rest} ");
        if matches!(verb, "search for " | "search up " | "search " | "look up " | "lookup ")
            && !own.iter().any(|w| padded.contains(w))
            && !padded.starts_with(" my ")
            && !padded.starts_with(" this ")
        {
            return search_hit(site_by_name("google")?, rest);
        }
    }
    None
}

/// Opens an http(s) address in the default browser. The address is checked first, and Windows is
/// asked to open exactly that one string (no shell), so nothing can be chained onto it.
#[cfg(windows)]
pub fn open_url(url: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    check_url(url)?;
    std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .creation_flags(0x0800_0000) // no console window
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(not(windows))]
pub fn open_url(url: &str) -> Result<(), String> {
    check_url(url)?;
    Err("Opening web pages is Windows only for now".into())
}

pub fn is_web_address(t: &str) -> bool {
    let t = t.trim();
    t.starts_with("https://") || t.starts_with("http://")
}

fn check_url(url: &str) -> Result<(), String> {
    let ok = is_web_address(url)
        && url.len() < 2000
        && url
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._~:/?#[]@!$&'()*+,;=%".contains(c));
    if ok {
        Ok(())
    } else {
        Err(format!("won't open \"{url}\""))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Option<String> {
        url_for(s).map(|h| h.url)
    }

    #[test]
    fn searches_on_sites() {
        assert_eq!(
            u("Search for how to lose a guy on YouTube").as_deref(),
            Some("https://www.youtube.com/results?search_query=how%20to%20lose%20a%20guy")
        );
        assert_eq!(
            u("search youtube for lofi beats").as_deref(),
            Some("https://www.youtube.com/results?search_query=lofi%20beats")
        );
        assert_eq!(u("google best laptops 2026").as_deref(), Some("https://www.google.com/search?q=best%20laptops%202026"));
        assert_eq!(u("please look up rust lifetimes on stack overflow").as_deref(), Some("https://stackoverflow.com/search?q=rust%20lifetimes"));
        assert_eq!(u("play afrobeats on youtube").as_deref(), Some("https://www.youtube.com/results?search_query=afrobeats"));
        assert_eq!(u("find running shoes on amazon.").as_deref(), Some("https://www.amazon.com/s?k=running%20shoes"));
    }

    #[test]
    fn plain_search_commands_open_google() {
        let g = Some("https://www.google.com/search?q=how%20to%20lose%20a%20guy%20in%2010%20days");
        assert_eq!(u("search how to lose a guy in 10 days").as_deref(), g);
        assert_eq!(u("Search for how to lose a guy in 10 days.").as_deref(), g);
        assert_eq!(u("look up how to lose a guy in 10 days").as_deref(), g);
        assert_eq!(
            u("search for the release date of reagan").as_deref(),
            Some("https://www.google.com/search?q=the%20release%20date%20of%20reagan")
        );
    }

    #[test]
    fn browser_words_are_dropped() {
        let g = Some("https://www.google.com/search?q=how%20to%20lose%20a%20man%20in%2010%20days");
        assert_eq!(u("open chrome and search how to lose a man in 10 days").as_deref(), g);
        assert_eq!(u("Open Google Chrome and search for how to lose a man in 10 days.").as_deref(), g);
        assert_eq!(u("search how to lose a man in 10 days in chrome").as_deref(), g);
        assert_eq!(u("open chrome and search youtube for lofi").as_deref(), Some("https://www.youtube.com/results?search_query=lofi"));
        assert!(u("open chrome").is_none());
    }

    #[test]
    fn new_tab_searches_go_to_google() {
        let g = Some("https://www.google.com/search?q=how%20to%20lose%20a%20guy%20in%2010%20days");
        assert_eq!(u("open a new tab and search how to lose a guy in 10 days").as_deref(), g);
        assert_eq!(u("Open a new tab and search for how to lose a guy in 10 days.").as_deref(), g);
        assert_eq!(u("search how to lose a guy in 10 days in a new tab").as_deref(), g);
        assert_eq!(
            u("open a new tab and search youtube for lofi").as_deref(),
            Some("https://www.youtube.com/results?search_query=lofi")
        );
    }

    #[test]
    fn opens_sites_and_addresses() {
        assert_eq!(u("open youtube").as_deref(), Some("https://www.youtube.com"));
        assert_eq!(u("Go to github.com").as_deref(), Some("https://github.com"));
        assert_eq!(u("open the github website").as_deref(), Some("https://github.com"));
        assert_eq!(u("open example.org/page?x=1").as_deref(), Some("https://example.org/page?x=1"));
    }

    #[test]
    fn leaves_everything_else_alone() {
        assert!(u("open notepad").is_none());
        assert!(u("open notes.txt").is_none());
        assert!(u("when was the reagan movie released").is_none());
        assert!(u("search my files for invoices").is_none());
        assert!(u("search for hello in this document").is_none());
        assert!(u("what is the capital of france").is_none());
        assert!(u("play the next song on my laptop").is_none());
        assert!(u("type hello").is_none());
        assert!(u("open a new tab").is_none());
    }

    #[test]
    fn urls_are_encoded_and_checked() {
        assert_eq!(encode("a&b=c"), "a%26b%3Dc");
        assert!(check_url("https://www.google.com/search?q=a%26b").is_ok());
        assert!(check_url("https://x.com/a b").is_err());
        assert!(check_url("file:///c:/windows").is_err());
        assert!(check_url("https://x.com/\"; calc").is_err());
    }
}
