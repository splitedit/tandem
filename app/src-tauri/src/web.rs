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
        for lead in ["hey tandem ", "tandem ", "hey remy ", "remy ", "okay ", "ok ", "please ", "can you ", "could you ", "now ", "just ", "and ", "so "] {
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

/// Asks for something after the page opens: reading it out, clicking, playing a result.
fn wants_more(s: &str) -> bool {
    let p = format!(" {s} ");
    [
        " tell me", " read out", " read me", " read it", " what it says", " what does it say", " and say ", " and click",
        " click the", " and play the", " play the first", " first video", " first result", " first link", " and open the",
        " and copy", " and write", " and type", " and save", " and download", " and sign", " and log in",
    ]
    .iter()
    .any(|w| p.contains(w))
}

/// A plain search that names no site, browser or tab ("search burna boy", "look up jollof rice"):
/// the words to search for. Used to search on the site you already have open.
pub fn bare_search(cmd: &str) -> Option<String> {
    let s = clean(cmd);
    if s.is_empty() || wants_more(&s) {
        return None;
    }
    let padded = format!(" {s} ");
    for w in [" chrome ", " browser ", " tab ", " tabs ", " edge ", " firefox ", " brave ", " window ", " google ", " my ", " this "] {
        if padded.contains(w) {
            return None;
        }
    }
    for verb in ["search for ", "search up ", "search ", "look up ", "lookup ", "find "] {
        let Some(rest) = s.strip_prefix(verb) else { continue };
        let rest = rest.trim();
        if rest.is_empty() || rest.split_whitespace().count() > 12 {
            return None;
        }
        // "search youtube for X", "search X on amazon": a site is named, so this isn't a bare search.
        let named = SITES.iter().any(|site| {
            site.names.iter().any(|n| rest.starts_with(&format!("{n} ")) || rest == *n || rest.ends_with(&format!(" on {n}")) || rest.ends_with(&format!(" in {n}")))
        });
        if named {
            return None;
        }
        return Some(rest.trim_start_matches("for ").to_string());
    }
    None
}

/// The search page for `q` on the site at `host` ("youtube.com"), or None when Tandem doesn't know
/// that site's search address.
pub fn search_on_host(host: &str, q: &str) -> Option<Hit> {
    let h = host.trim().trim_start_matches("www.").to_lowercase();
    if h.is_empty() {
        return None;
    }
    let site = SITES.iter().find(|s| {
        let home = s.home.split_once("://").map(|x| x.1).unwrap_or(s.home);
        let home_host = home.split('/').next().unwrap_or("").trim_start_matches("www.");
        let home_path = home.split_once('/').map(|x| x.1).unwrap_or("");
        // Google Maps lives under google.com: only by its path, so plain Google search wins.
        home_path.is_empty() && (h == home_host || h.ends_with(&format!(".{home_host}")))
    })?;
    search_hit(site, q)
}

/// "open three tabs: github.com, wikipedia.org and youtube.com", "open github, wikipedia and youtube
/// in new tabs": each site's address, when every one of them is known.
pub fn tab_list(cmd: &str) -> Option<Vec<Hit>> {
    let s = clean(cmd);
    if !(s.starts_with("open") || s.starts_with("launch")) || !(s.contains(" tab") || s.contains("tabs")) || wants_more(&s) {
        return None;
    }
    // The list: after a colon, else after "open ... tabs" / before "in tabs".
    let list = if let Some((_, after)) = s.split_once(':') {
        after.to_string()
    } else {
        let mut t = s.clone();
        for cut in [" in new tabs", " in separate tabs", " in different tabs", " in tabs", " in three tabs", " in two tabs", " in 3 tabs", " in 2 tabs", " in chrome"] {
            t = t.replace(cut, "");
        }
        let t = t.trim_start_matches("open up ").trim_start_matches("open ").trim_start_matches("launch ").to_string();
        let t = ["new tabs ", "tabs ", "three tabs ", "two tabs ", "four tabs ", "3 tabs ", "2 tabs ", "4 tabs "]
            .iter()
            .fold(t, |acc, w| acc.strip_prefix(w).map(|x| x.to_string()).unwrap_or(acc));
        let t = t.trim_start_matches("for ").trim_start_matches("with ").to_string();
        let t = ["chrome and open ", "chrome with ", "chrome, "].iter().fold(t, |acc, w| acc.strip_prefix(w).map(|x| x.to_string()).unwrap_or(acc));
        t
    };
    let list = list.replace(", and ", ",").replace(" and ", ",");
    let items: Vec<&str> = list.split(',').map(|x| x.trim().trim_end_matches('.')).filter(|x| !x.is_empty()).collect();
    if items.len() < 2 || items.len() > 8 {
        return None;
    }
    let mut out = Vec::new();
    for it in items {
        let hit = site_by_name(it)
            .map(|site| Hit { url: site.home.to_string(), label: site.pretty.to_string() })
            .or_else(|| domain(it).map(|url| Hit { label: url.trim_start_matches("https://").to_string(), url }))?;
        out.push(hit);
    }
    Some(out)
}

/// The Google search page for `q`.
pub fn google_hit(q: &str) -> Option<Hit> {
    search_hit(site_by_name("google")?, q)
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

/// The address for a plain "open a site" or "search a site" request, or None.
pub fn url_for(cmd: &str) -> Option<Hit> {
    let s = clean(cmd);
    if s.is_empty() || s.contains('\n') {
        return None;
    }
    // Something to do after the page opens ("and tell me what it says", "and click the first one"):
    // opening the address alone would leave the job half done, so the planner takes it.
    if wants_more(&s) {
        return None;
    }
    // The person named the browser or a tab ("open Chrome and search X", "in a new tab"): they want to
    // watch an agent do it in that browser, so this is left to the planner.
    let padded = format!(" {s} ");
    for w in [" chrome ", " browser ", " tab ", " tabs ", " edge ", " firefox ", " brave ", " window "] {
        if padded.contains(w) {
            return None;
        }
    }

    // "open youtube", "go to github.com"
    for verb in ["open up ", "open ", "go to ", "goto ", "visit ", "take me to ", "launch "] {
        if let Some(target) = s.strip_prefix(verb) {
            // "open wikipedia.org and search for Lagos": that site's own search page, at once.
            for join in [" and search for ", " and search ", " and look up ", " then search for ", " then search "] {
                if let Some((site_part, q)) = target.split_once(join) {
                    let bare = site_part.trim().trim_start_matches("www.");
                    let bare = bare.split('.').next().unwrap_or(bare);
                    if let Some(site) = site_by_name(site_part.trim()).or_else(|| site_by_name(bare)) {
                        if !q.trim().is_empty() {
                            return search_hit(site, q.trim());
                        }
                    }
                }
            }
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

/// Browsers a request can name: what you say, the program Windows knows it by, and its name.
const BROWSERS: &[(&str, &str, &str)] = &[
    ("google chrome", "chrome.exe", "Chrome"),
    ("chrome", "chrome.exe", "Chrome"),
    ("microsoft edge", "msedge.exe", "Edge"),
    ("edge", "msedge.exe", "Edge"),
    ("firefox", "firefox.exe", "Firefox"),
    ("mozilla firefox", "firefox.exe", "Firefox"),
    ("brave", "brave.exe", "Brave"),
];

/// A search page to open in the browser you named.
pub struct BrowserHit {
    /// The browser's program, like "chrome.exe".
    pub exe: &'static str,
    /// The browser's name, like "Chrome".
    pub browser: &'static str,
    pub hit: Hit,
}

/// The browser called `name` ("Chrome", "google chrome", "the Edge browser"): its program and
/// name, or None.
pub fn browser_named(name: &str) -> Option<(&'static str, &'static str)> {
    let n = name.trim().to_lowercase();
    let n = n.trim_start_matches("the ").trim_end_matches(" browser").trim();
    BROWSERS.iter().find(|b| b.0 == n).map(|b| (b.1, b.2))
}

/// `rest` is a plain search ("search jollof rice", "google lofi beats", "search youtube for X"):
/// its page, or None.
fn search_only(rest: &str) -> Option<Hit> {
    let r = rest.trim();
    if !["search ", "google ", "look up ", "lookup ", "find "].iter().any(|v| r.starts_with(v)) {
        return None;
    }
    url_for(r)
}

/// "Open Chrome and search jollof rice", "search jollof rice in Chrome", "in Edge, google lofi
/// beats": the search page, opened straight in that browser. No agent, no screen reading.
pub fn browser_search(cmd: &str) -> Option<BrowserHit> {
    let s = clean(&cmd.replace(',', " "));
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    // "open chrome and search X", "in chrome search X"
    for lead in ["open up ", "open ", "launch ", "start ", "go to ", "in ", "on ", "use ", "using "] {
        let Some(rest) = s.strip_prefix(lead) else { continue };
        for &(name, exe, pretty) in BROWSERS {
            let Some(after) = rest.strip_prefix(name) else { continue };
            if !after.starts_with(' ') {
                continue;
            }
            let mut after = after.trim_start();
            for sep in ["and then ", "and ", "then ", "to "] {
                if let Some(a) = after.strip_prefix(sep) {
                    after = a;
                    break;
                }
            }
            if let Some(hit) = search_only(after) {
                return Some(BrowserHit { exe, browser: pretty, hit });
            }
            // "open Chrome and go to github.com": the site, straight in that browser.
            if let Some(hit) = url_for(after).or_else(|| url_for(&format!("open {after}"))) {
                return Some(BrowserHit { exe, browser: pretty, hit });
            }
        }
    }
    // "search X in chrome"
    for sep in [" in ", " on ", " using ", " with "] {
        if let Some(i) = s.rfind(sep) {
            if let Some((exe, pretty)) = browser_named(&s[i + sep.len()..]) {
                if let Some(hit) = search_only(&s[..i]) {
                    return Some(BrowserHit { exe, browser: pretty, hit });
                }
            }
        }
    }
    None
}

/// Opens an address in the browser `exe` ("chrome.exe"), or in the default browser if that
/// browser isn't on this PC.
#[cfg(windows)]
pub fn open_in(exe: &str, url: &str) -> Result<(), String> {
    check_url(url)?;
    if exe.eq_ignore_ascii_case("chrome.exe") && crate::chrome_debug::on() {
        if crate::chrome_debug::open_url(url).is_ok() {
            return Ok(());
        }
    }
    crate::shell::open(exe, &format!("\"{url}\"")).or_else(|_| open_url(url))
}

/// Opens an address in a named browser (Chrome, Firefox...) on a Mac or Linux, or the default one.
#[cfg(not(windows))]
pub fn open_in(exe: &str, url: &str) -> Result<(), String> {
    check_url(url)?;
    let e = exe.to_lowercase();
    if e.contains("chrome") && crate::chrome_debug::on() && crate::chrome_debug::open_url(url).is_ok() {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        let app = if e.contains("chrome") {
            "Google Chrome"
        } else if e.contains("firefox") {
            "Firefox"
        } else if e.contains("edge") {
            "Microsoft Edge"
        } else if e.contains("brave") {
            "Brave Browser"
        } else if e.contains("safari") {
            "Safari"
        } else {
            ""
        };
        if !app.is_empty() && std::process::Command::new("open").args(["-a", app, url]).status().map(|s| s.success()).unwrap_or(false) {
            return Ok(());
        }
    }
    #[cfg(target_os = "linux")]
    {
        let progs: &[&str] = if e.contains("chrome") {
            &["google-chrome", "google-chrome-stable", "chromium", "chromium-browser"]
        } else if e.contains("firefox") {
            &["firefox"]
        } else if e.contains("edge") {
            &["microsoft-edge"]
        } else if e.contains("brave") {
            &["brave-browser"]
        } else {
            &[]
        };
        for p in progs {
            let started = std::process::Command::new(p)
                .arg(url)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .is_ok();
            if started {
                return Ok(());
            }
        }
    }
    open_url(url)
}

/// Opens an http(s) address in the default browser. The address is checked first, and Windows is
/// asked to open exactly that one string through ShellExecute (no rundll32, which antivirus
/// software flags), so nothing can be chained onto it.
#[cfg(windows)]
pub fn open_url(url: &str) -> Result<(), String> {
    check_url(url)?;
    // With the debugging Chrome on, every web address goes there, not to the default browser.
    if crate::chrome_debug::on() && crate::chrome_debug::open_url(url).is_ok() {
        return Ok(());
    }
    crate::shell::open(url, "")
}

/// Opens an http(s) address in the default browser (`open` on a Mac, xdg-open on Linux), after
/// the same check as on Windows.
#[cfg(not(windows))]
pub fn open_url(url: &str) -> Result<(), String> {
    check_url(url)?;
    if crate::chrome_debug::on() && crate::chrome_debug::open_url(url).is_ok() {
        return Ok(());
    }
    crate::shell::open(url, "")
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
        assert!(u("open chrome and search how to lose a man in 10 days").is_none());
        assert!(u("open a new tab and search how to lose a guy in 10 days").is_none());
        assert!(u("search how to lose a guy in 10 days in chrome").is_none());
    }

    #[test]
    fn searches_in_a_named_browser() {
        let g = "https://www.google.com/search?q=jollof%20rice";
        let b = |s: &str| browser_search(s).map(|h| (h.exe, h.hit.url));
        assert_eq!(b("open Chrome and search jollof rice"), Some(("chrome.exe", g.to_string())));
        assert_eq!(b("Open Chrome, and search for jollof rice."), Some(("chrome.exe", g.to_string())));
        assert_eq!(b("open google chrome then search jollof rice"), Some(("chrome.exe", g.to_string())));
        assert_eq!(b("search jollof rice in chrome"), Some(("chrome.exe", g.to_string())));
        assert_eq!(b("in edge, google jollof rice"), Some(("msedge.exe", g.to_string())));
        assert_eq!(
            b("open chrome and search youtube for lofi beats"),
            Some(("chrome.exe", "https://www.youtube.com/results?search_query=lofi%20beats".to_string()))
        );
        assert!(b("open chrome").is_none());
        assert!(b("open chrome and type hello").is_none());
        assert!(b("open chromebook settings and search wifi").is_none());
        assert!(b("search my files in chrome").is_none());
        assert!(b("search how to lose a guy in 10 days").is_none());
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

#[cfg(test)]
mod here_tests {
    use super::*;

    #[test]
    fn bare_searches() {
        assert_eq!(bare_search("search burna boy").as_deref(), Some("burna boy"));
        assert_eq!(bare_search("Search for Glitch.").as_deref(), Some("glitch"));
        assert!(bare_search("search youtube for burna boy").is_none());
        assert!(bare_search("search burna boy on youtube").is_none());
        assert!(bare_search("open chrome and search x").is_none());
        assert!(bare_search("search my files").is_none());
    }

    #[test]
    fn site_search_by_host() {
        assert_eq!(search_on_host("youtube.com", "burna boy").unwrap().url, "https://www.youtube.com/results?search_query=burna%20boy");
        assert!(search_on_host("en.wikipedia.org", "lagos").unwrap().url.starts_with("https://en.wikipedia.org/w/index.php?search="));
        assert!(search_on_host("example.com", "x").is_none());
    }

    #[test]
    fn tell_me_is_not_just_a_link() {
        assert!(url_for("search Google for the current time in Tokyo and tell me what it says").is_none());
        assert!(url_for("search youtube for lofi beats").is_some());
    }
}

#[cfg(test)]
mod tab_tests {
    use super::*;

    #[test]
    fn tab_lists() {
        let t = tab_list("open Chrome and open three tabs: github.com, wikipedia.org and youtube.com").unwrap();
        assert_eq!(t.len(), 3);
        assert_eq!(t[0].url, "https://github.com");
        let t = tab_list("open github, wikipedia and youtube in new tabs").unwrap();
        assert_eq!(t.len(), 3);
        assert!(tab_list("open a new tab").is_none());
        assert!(tab_list("open youtube").is_none());
    }
}
