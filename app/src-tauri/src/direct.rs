//! Jobs Windows can do directly, done straight away with no AI and no clicking through windows:
//! making a folder, opening Desktop, Documents or Downloads, reading the Windows version, working out
//! a sum in Calculator (typed in one go, the answer read back from its display and checked), and
//! "open Notepad and type ...". Each one either finishes or returns None, so anything it doesn't
//! fully understand still goes to the planner as before.
use crate::input;
use std::time::{Duration, Instant};

/// A job done here, or None for the planner.
pub fn run(text: &str) -> Option<Result<String, String>> {
    let t = strip_lead(text.trim());
    let n = norm(&t);
    if n.is_empty() {
        return None;
    }
    make_folder(&t, &n)
        .or_else(|| open_folder(&n))
        .or_else(|| windows_version(&n))
        .or_else(|| calculator(&n))
        .or_else(|| notepad_type(&t, &n))
}

/// Lower case, words only (keeps the characters sums and names need).
fn norm(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() || "'.%,+-*/×÷".contains(c) { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches(['.', ','])
        .to_string()
}

/// "please", "can you", "Tandem," and the like at the start.
fn strip_lead(t: &str) -> String {
    let mut s = t.trim().to_string();
    loop {
        let low = s.to_lowercase();
        let mut cut = None;
        for lead in ["please", "can you", "could you", "would you", "hey tandem", "tandem", "remy", "okay", "ok", "now", "just"] {
            if low.starts_with(lead) && low[lead.len()..].starts_with([' ', ',']) {
                cut = Some(lead.len());
                break;
            }
        }
        match cut {
            Some(k) if s.is_char_boundary(k) => s = s[k..].trim_start_matches([',', ' ']).to_string(),
            _ => break,
        }
    }
    s
}

/// Desktop, Documents or Downloads as named in what was said.
fn place_of(word: &str) -> Option<&'static str> {
    match word.trim_end_matches(" folder") {
        "desktop" | "the desktop" | "my desktop" => Some("Desktop"),
        "documents" | "my documents" | "the documents" | "documents folder" => Some("Documents"),
        "downloads" | "my downloads" | "the downloads" => Some("Downloads"),
        _ => None,
    }
}

/// "make a folder called Tandem Bench on my desktop": made on disk at once, and shown.
fn make_folder(t: &str, n: &str) -> Option<Result<String, String>> {
    let (name, place) = folder_target(t, n)?;
    Some(crate::agents::os_job("Tandem", "make_folder", &format!("{place}\\{name}"), "", ""))
}

fn folder_target(t: &str, n: &str) -> Option<(String, &'static str)> {
    let lower = t.to_lowercase();
    if lower.len() != t.len() {
        return None;
    }
    let starts = ["make a new folder", "make a folder", "create a new folder", "create a folder", "make new folder", "new folder"];
    if !starts.iter().any(|s| n.starts_with(s)) {
        return None;
    }
    let at = [" called ", " named ", " name it "].iter().filter_map(|k| lower.find(k).map(|i| i + k.len())).min()?;
    let rest = &t[at..];
    let rest_l = rest.to_lowercase();
    let (name, place) = [" on ", " in ", " inside "]
        .iter()
        .filter_map(|sep| rest_l.rfind(sep).map(|i| (i, sep.len())))
        .filter_map(|(i, k)| place_of(rest_l[i + k..].trim().trim_end_matches(['.', '!'])).map(|p| (rest[..i].to_string(), p)))
        .next()?;
    let name = name.trim().trim_matches(|c: char| c == '"' || c == '\'' || c == '“' || c == '”' || c == '.' || c == ',').trim();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(|c| "\\/:*?\"<>|".contains(c)) {
        return None;
    }
    Some((name.to_string(), place))
}

/// "open File Explorer and go to my Downloads folder", "open my documents": the real folder, shown.
fn open_folder(n: &str) -> Option<Result<String, String>> {
    let mut s = format!(" {n} ");
    for w in [" open ", " show ", " go to ", " take me to ", " file explorer ", " explorer ", " and ", " then ", " me ", " up "] {
        s = s.replace(w, " ");
    }
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if !(n.starts_with("open") || n.starts_with("show") || n.starts_with("go to") || n.starts_with("take me")) {
        return None;
    }
    let place = place_of(&s)?;
    Some(crate::agents::os_job("Tandem", "open", place, "", ""))
}

/// "what's my Windows version", "open Settings and tell me my Windows version": read from the
/// registry in a moment. Settings is opened on its About page too when it was asked for.
fn windows_version(n: &str) -> Option<Result<String, String>> {
    let asks = n.contains("windows version") || n.contains("version of windows") || n.contains("which windows") || n.contains("what windows");
    // About this PC, not "the latest Windows version" in the world.
    let mine = [" my ", " i ", " this pc", " this computer", " this laptop", "settings", " am i", " i'm ", " we "].iter().any(|w| format!(" {n} ").contains(w));
    if !asks || !mine || n.contains("latest") || n.contains("newest") || n.split_whitespace().count() > 14 {
        return None;
    }
    let v = read_version()?;
    if n.contains("settings") {
        let _ = crate::shell::open("ms-settings:about", "");
    }
    Some(Ok(format!("You're on {v}.")))
}

fn read_version() -> Option<String> {
    let mut cmd = std::process::Command::new("reg");
    cmd.args(["query", r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let get = |key: &str| -> Option<String> {
        text.lines().find_map(|l| {
            let mut parts = l.split_whitespace();
            if parts.next()? != key {
                return None;
            }
            let _ty = parts.next()?;
            Some(parts.collect::<Vec<_>>().join(" "))
        })
    };
    let build: u32 = get("CurrentBuild")?.parse().ok()?;
    let mut name = get("ProductName").unwrap_or_else(|| "Windows".into());
    // Windows 11 still calls itself "Windows 10" in this key; the build number tells them apart.
    if build >= 22000 {
        name = name.replace("Windows 10", "Windows 11");
    }
    let ubr = get("UBR").and_then(|h| u32::from_str_radix(h.trim_start_matches("0x"), 16).ok());
    let disp = get("DisplayVersion").map(|d| format!(", version {d}")).unwrap_or_default();
    Some(match ubr {
        Some(u) => format!("{name}{disp} (OS build {build}.{u})"),
        None => format!("{name}{disp} (OS build {build})"),
    })
}

/// The sum in "open Calculator and work out 37 times 49", as keys for Calculator and its value.
pub(crate) fn sum_of(expr: &str) -> Option<(String, f64)> {
    let mut e = format!(" {} ", expr.to_lowercase().replace(['×'], " * ").replace(['÷'], " / "));
    for (a, b) in [
        (" multiplied by ", " * "), (" times ", " * "), (" x ", " * "), (" divided by ", " / "), (" over ", " / "),
        (" plus ", " + "), (" added to ", " + "), (" minus ", " - "), (" take away ", " - "), (" percent of ", " %of "),
        ("% of ", " %of "), (" per cent of ", " %of "),
    ] {
        e = e.replace(a, b);
    }
    for op in ['*', '/', '+'] {
        e = e.replace(op, &format!(" {op} "));
    }
    let e = e.replace("? ", " ").replace('?', "");
    let mut toks: Vec<String> = Vec::new();
    for w in e.split_whitespace() {
        let w = w.trim_end_matches(['.', '?', '!']);
        if w.is_empty() {
            continue;
        }
        let num = w.replace(',', "");
        if num.parse::<f64>().is_ok() && !num.starts_with('+') {
            toks.push(num);
        } else if matches!(w, "*" | "/" | "+" | "-" | "%of") {
            toks.push(w.to_string());
        } else {
            return None;
        }
    }
    // a %of b -> b * a / 100
    if toks.len() == 3 && toks[1] == "%of" {
        let a: f64 = toks[0].parse().ok()?;
        let b: f64 = toks[2].parse().ok()?;
        return Some((format!("{}*{}/100", toks[2], toks[0]), b * a / 100.0));
    }
    if toks.len() < 3 || toks.len() % 2 == 0 || toks.iter().any(|t| t == "%of") {
        return None;
    }
    // Numbers and operators alternate.
    let mut nums: Vec<f64> = Vec::new();
    let mut ops: Vec<char> = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        if i % 2 == 0 {
            nums.push(t.parse().ok()?);
        } else {
            ops.push(t.chars().next()?);
        }
    }
    // Times and divide first, then plus and minus, as Calculator's standard mode does on Enter
    // only after the whole sum is typed (it works left to right, so the keys keep that order).
    let mut n2 = vec![nums[0]];
    let mut o2: Vec<char> = Vec::new();
    for (k, op) in ops.iter().enumerate() {
        let v = nums[k + 1];
        match op {
            '*' => *n2.last_mut()? *= v,
            '/' => {
                if v == 0.0 {
                    return None;
                }
                *n2.last_mut()? /= v
            }
            _ => {
                o2.push(*op);
                n2.push(v);
            }
        }
    }
    let mut val = n2[0];
    for (k, op) in o2.iter().enumerate() {
        if *op == '+' { val += n2[k + 1] } else { val -= n2[k + 1] }
    }
    // Calculator's standard mode works strictly left to right, so a sum that mixes + or - with * or /
    // would come out differently there: left to the planner.
    if !o2.is_empty() && ops.iter().any(|o| *o == '*' || *o == '/') {
        return None;
    }
    Some((toks.join(""), val))
}

/// A number like "1,813" or "360" from Calculator's display.
fn number_in(s: &str) -> Option<f64> {
    let t: String = s.chars().filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
    t.parse().ok()
}

fn close_enough(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6 * a.abs().max(b.abs()).max(1.0)
}

/// Waits for a top-level window whose title passes `ok`, up to `secs`.
fn wait_window(ok: impl Fn(&str) -> bool, secs: u64) -> Option<input::WinInfo> {
    let until = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(w) = input::windows().into_iter().find(|w| ok(&w.title)) {
            return Some(w);
        }
        if Instant::now() > until {
            return None;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// "open Calculator and work out 15 percent of 2400": typed into Calculator in one go, then the
/// answer is read from Calculator's own display and checked against the sum worked out here.
fn calculator(n: &str) -> Option<Result<String, String>> {
    if !n.contains("calculator") {
        return None;
    }
    let mut rest = n.to_string();
    for lead in ["open the calculator and ", "open calculator and ", "use calculator to ", "use the calculator to ", "in calculator ", "on calculator "] {
        if let Some(r) = rest.strip_prefix(lead) {
            rest = r.to_string();
        }
    }
    let rest = rest.replace(" in calculator", "").replace(" on calculator", "").replace(" with calculator", "").replace(" using calculator", "");
    let body = ["work out ", "calculate ", "compute ", "what is ", "what's ", "whats ", "do ", "solve "]
        .iter()
        .find_map(|v| rest.strip_prefix(v))?;
    let (keys, want) = sum_of(body)?;
    let win = match wait_window(|t| t == "Calculator", 0) {
        Some(w) => w,
        None => {
            let app = crate::apps::find("calculator")?;
            if crate::apps::launch(&app).is_err() {
                return None;
            }
            wait_window(|t| t == "Calculator", 8)?
        }
    };
    {
        let _g = input::INPUT_LOCK.lock();
        input::bring_to_front(win.hwnd);
        std::thread::sleep(Duration::from_millis(250));
        if input::foreground() != win.hwnd {
            return None;
        }
        let _ = input::press_keys("esc");
        std::thread::sleep(Duration::from_millis(60));
        input::type_text(&keys);
        std::thread::sleep(Duration::from_millis(80));
        let _ = input::press_keys("enter");
    }
    // Calculator's display is read once it shows the answer (up to 1.5 s): read too soon, it still
    // shows 0 or the last number typed.
    let pretty_want = want;
    let mut shown = None;
    let until = Instant::now() + Duration::from_millis(1500);
    let uia = crate::uia::Uia::new().ok();
    while Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
        let d = uia.as_ref().and_then(|u| u.text_starting(win.hwnd, "Display is"));
        if let Some(d) = d {
            let v = number_in(d.trim_start_matches("Display is"));
            shown = Some(d);
            if v.is_some_and(|v| close_enough(v, pretty_want)) {
                break;
            }
        }
    }
    let pretty = if close_enough(want, want.round()) { format!("{}", want.round() as i64) } else { format!("{want:.6}").trim_end_matches('0').trim_end_matches('.').to_string() };
    Some(match shown {
        Some(d) => {
            let d = d.trim_start_matches("Display is").trim().to_string();
            match number_in(&d) {
                Some(v) if close_enough(v, want) => Ok(format!("Calculator shows {d}.")),
                _ => Err(format!("Calculator shows {d}, but {keys} is {pretty}, so something went wrong in Calculator")),
            }
        }
        None => Ok(format!("Typed {keys} into Calculator. The answer is {pretty}.")),
    })
}

/// "open Notepad and type hello world" (or "today's date"): a clean Notepad tab and the words pasted
/// or typed, then read back to check. Writing that needs the AI ("write a note about ...") is left
/// to the planner.
fn notepad_type(t: &str, n: &str) -> Option<Result<String, String>> {
    let lower = t.to_lowercase();
    if lower.len() != t.len() {
        return None;
    }
    let lead = ["open notepad and type ", "open notepad then type ", "open notepad and then type ", "open up notepad and type "]
        .iter()
        .find(|l| lower.starts_with(*l))?;
    let mut body = t[lead.len()..].trim().trim_matches(|c: char| c == '"' || c == '“' || c == '”').trim().to_string();
    let lb = body.to_lowercase();
    if body.is_empty() || lb.contains(" then ") || lb.contains(" and save") || lb.contains(" and send") || lb.contains(" and press") {
        return None;
    }
    let _ = n;
    // Today's date or time, from this PC's clock.
    let now = crate::brain::local_now();
    let (date, time) = now.split_once(", ").map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((now.clone(), String::new()));
    let bare = lb.trim_end_matches(['.', '!']).trim();
    body = match bare {
        "today's date" | "todays date" | "the date" | "today's date please" | "the date today" => date,
        "the time" | "the current time" | "the time now" => time,
        "the date and time" | "today's date and time" | "the time and date" => now,
        _ => {
            // Speech adds a full stop to short phrases; "type hello world" means just those words.
            if body.split_whitespace().count() <= 4 && body.ends_with('.') && !body[..body.len() - 1].contains('.') {
                body.pop();
            }
            body
        }
    };
    let is_notepad = |title: &str| title.to_lowercase().ends_with("notepad");
    let app = crate::apps::find("notepad")?;
    crate::apps::launch(&app).ok()?;
    // The Notepad window that comes to the front.
    let until = Instant::now() + Duration::from_secs(8);
    let win = loop {
        let fg = input::foreground();
        if let Some(w) = input::info(fg).filter(|w| is_notepad(&w.title)) {
            break w;
        }
        if Instant::now() > until {
            return None;
        }
        std::thread::sleep(Duration::from_millis(150));
    };
    let uia = crate::uia::Uia::new().ok();
    let doc = |h: isize| uia.as_ref().and_then(|u| u.document_text(h)).unwrap_or_default();
    // Ready when its text area can be read (a fresh Notepad takes a moment), at most 1.2 s.
    let ready_by = Instant::now() + Duration::from_millis(1200);
    while Instant::now() < ready_by && uia.as_ref().and_then(|u| u.document_text(win.hwnd)).is_none() {
        std::thread::sleep(Duration::from_millis(80));
    }
    let _g = input::INPUT_LOCK.lock();
    input::bring_to_front(win.hwnd);
    std::thread::sleep(Duration::from_millis(150));
    // Notepad may reopen an old tab with text in it: a new tab, so nothing is typed into old work.
    if !doc(win.hwnd).trim().is_empty() {
        let _ = input::press_keys("ctrl+n");
        std::thread::sleep(Duration::from_millis(600));
    }
    let win = input::info(input::foreground()).filter(|w| is_notepad(&w.title)).unwrap_or(win);
    // One paste puts the words in at once (and the clipboard is put back); typing is the fallback.
    if !crate::agents::paste_keeping_clipboard(&body) {
        input::type_text(&body);
    }
    drop(_g);
    // The check waits for Notepad to show the words (up to 1.5 s), instead of reading it too soon.
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let want = squash(&body);
    let until = Instant::now() + Duration::from_millis(1500);
    let mut got = String::new();
    while Instant::now() < until {
        got = doc(input::foreground()).to_string();
        if got.is_empty() {
            got = doc(win.hwnd);
        }
        if squash(&got).contains(&want) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Some(if got.is_empty() || squash(&got).contains(&want) {
        Ok(format!("Typed \"{}\" into Notepad.", body.chars().take(60).collect::<String>()))
    } else {
        Err("Notepad doesn't show the text I typed, so something went wrong there".into())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums() {
        assert_eq!(sum_of("37 times 49").map(|x| (x.0, x.1 as i64)), Some(("37*49".into(), 1813)));
        assert_eq!(sum_of("15 percent of 2400").map(|x| (x.0, x.1 as i64)), Some(("2400*15/100".into(), 360)));
        assert_eq!(sum_of("15% of 2,400").map(|x| x.1 as i64), Some(360));
        assert_eq!(sum_of("12 plus 30 minus 2").map(|x| x.1 as i64), Some(40));
        assert_eq!(sum_of("2 plus 3 times 4"), None);
        assert_eq!(sum_of("the weather"), None);
    }

    #[test]
    fn routes_only_what_they_understand() {
        assert_eq!(place_of("my desktop"), Some("Desktop"));
        let f = |s: &str| folder_target(s, &norm(s));
        assert_eq!(f("make a folder called Tandem Bench on my desktop"), Some(("Tandem Bench".into(), "Desktop")));
        assert_eq!(f("create a new folder named \"Q4 reports\" in documents"), Some(("Q4 reports".into(), "Documents")));
        assert_eq!(f("make a folder called x"), None);
        assert_eq!(f("make a folder of all my photos on the desktop"), None);
        assert_eq!(strip_lead("Please, open Notepad"), "open Notepad");
        assert!(windows_version(&norm("open Settings and tell me my Windows version about the weather in many places and more words here")).is_none());
    }
}
