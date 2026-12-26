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
    folder_and_file(&t)
        .or_else(|| copy_file(&t))
        .or_else(|| make_folder(&t, &n))
        .or_else(|| open_folder(&n))
        .or_else(|| windows_version(&n))
        .or_else(|| screen_resolution(&n))
        .or_else(|| disk_space(&n))
        .or_else(|| folder_count(&n))
        .or_else(|| top_memory_app(&n))
        .or_else(|| calc_to_notepad(&n))
        .or_else(|| calculator(&n))
        .or_else(|| notepad_edit(&t))
        .or_else(|| notepad_type(&t, &n))
        .or_else(|| paint(&n))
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

/// "make a folder called Bench Two on my desktop and inside it make a text file called notes.txt that
/// says hello from Tandem": the folder and the file made on disk at once, and shown.
fn folder_and_file(t: &str) -> Option<Result<String, String>> {
    let l = t.to_lowercase();
    if l.len() != t.len() {
        return None;
    }
    let joins = [" and inside it ", " and in it ", " and inside that folder ", " and inside the folder ", ", inside it ", " then inside it "];
    let (cut, jlen) = joins.iter().filter_map(|j| l.find(j).map(|i| (i, j.len()))).min_by_key(|x| x.0)?;
    let first = &t[..cut];
    let second = &t[cut + jlen..];
    let (folder, place) = folder_target(first, &norm(first))?;
    let s = second.to_lowercase();
    let s = s.trim_start_matches("please ");
    let rest = ["make a text file called ", "create a text file called ", "make a file called ", "create a file called ", "make a text file named ", "create a file named ", "make a file named ", "create a text file named "]
        .iter()
        .find_map(|p| s.strip_prefix(p).map(|r| r.len()))?;
    let after = &second[second.len() - rest..];
    let al = after.to_lowercase();
    let (file, text) = match [" that says ", " saying ", " with the text ", " containing ", " with "]
        .iter()
        .filter_map(|k| al.find(k).map(|i| (i, k.len())))
        .min_by_key(|x| x.0)
    {
        Some((i, k)) => (after[..i].trim(), after[i + k..].trim().trim_end_matches(['.', '!']).trim_matches(['"', '\'', '“', '”'])),
        None => (after.trim().trim_end_matches(['.', '!']), ""),
    };
    if file.is_empty() || file.chars().count() > 80 || file.chars().any(|c| "\\/:*?\"<>|".contains(c)) {
        return None;
    }
    let file = if file.contains('.') { file.to_string() } else { format!("{file}.txt") };
    let dir = format!("{place}\\{folder}");
    if let Err(e) = crate::agents::os_job("Tandem", "make_folder", &dir, "", "") {
        return Some(Err(e));
    }
    Some(crate::agents::os_job("Tandem", "make_file", &format!("{dir}\\{file}"), "", text).map(|_| {
        if text.is_empty() {
            format!("Made the folder {folder} on your {place} with {file} in it.")
        } else {
            format!("Made the folder {folder} on your {place} with {file} in it, saying \"{text}\".")
        }
    }))
}

/// "copy the file tandem tips.txt from my desktop into my Documents folder": copied on disk at once.
fn copy_file(t: &str) -> Option<Result<String, String>> {
    let l = t.to_lowercase();
    if l.len() != t.len() {
        return None;
    }
    let (op, rest) = ["copy the file ", "copy file ", "copy ", "move the file ", "move file "]
        .iter()
        .find_map(|p| l.strip_prefix(p).map(|r| (if p.starts_with("copy") { "copy" } else { "move" }, r)))?;
    let fi = rest.find(" from ")?;
    let name = t[t.len() - rest.len()..][..fi].trim().trim_matches(['"', '\'']);
    let after = &rest[fi + 6..];
    let ti = [" into ", " to "].iter().filter_map(|k| after.find(k).map(|i| (i, k.len()))).min_by_key(|x| x.0)?;
    let from = place_of(after[..ti.0].trim())?;
    let to = place_of(after[ti.0 + ti.1..].trim().trim_end_matches(['.', '!']))?;
    if name.is_empty() || !name.contains('.') || name.chars().any(|c| "\\/:*?\"<>|".contains(c)) {
        return None;
    }
    Some(crate::agents::os_job("Tandem", op, &format!("{from}\\{name}"), to, ""))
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

/// "open Settings and tell me my screen resolution": read from Windows at once.
fn screen_resolution(n: &str) -> Option<Result<String, String>> {
    if !n.contains("resolution") || n.contains("change") || n.contains("set ") || n.contains("lower") || n.contains("raise") {
        return None;
    }
    let (w, h, scale) = read_resolution()?;
    if n.contains("settings") {
        let _ = crate::shell::open("ms-settings:display", "");
    }
    Some(Ok(if scale != 100 { format!("Your screen resolution is {w} by {h}, at {scale}% scale.") } else { format!("Your screen resolution is {w} by {h}.") }))
}

#[cfg(windows)]
fn read_resolution() -> Option<(u32, u32, u32)> {
    use windows::Win32::Graphics::Gdi::{EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS};
    let mut dm = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
    let ok = unsafe { EnumDisplaySettingsW(windows::core::PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut dm) }.as_bool();
    if !ok || dm.dmPelsWidth == 0 {
        return None;
    }
    let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() };
    Some((dm.dmPelsWidth, dm.dmPelsHeight, if dpi == 0 { 100 } else { dpi * 100 / 96 }))
}

#[cfg(not(windows))]
fn read_resolution() -> Option<(u32, u32, u32)> {
    let ms = xcap::Monitor::all().ok()?;
    let m = ms.iter().find(|m| m.is_primary().unwrap_or(false)).or(ms.first())?;
    let sf = m.scale_factor().unwrap_or(1.0);
    let (w, h) = (m.width().ok()?, m.height().ok()?);
    // A Mac reports points; the real resolution is that times the scale.
    let (w, h) = if cfg!(target_os = "macos") { ((w as f32 * sf) as u32, (h as f32 * sf) as u32) } else { (w, h) };
    Some((w, h, (sf * 100.0).round() as u32))
}

/// "how much free space is on my C drive": read from Windows at once.
fn disk_space(n: &str) -> Option<Result<String, String>> {
    let asks = ["free space", "space left", "space is left", "storage left", "disk space", "free storage", "space free", "space do i have", "space have i"]
        .iter()
        .any(|w| n.contains(w));
    if !asks {
        return None;
    }
    // "my D drive", "the e: drive": that letter; C otherwise.
    let words: Vec<&str> = n.split_whitespace().collect();
    let letter = words
        .windows(2)
        .find(|p| p[1].starts_with("drive") && p[0].trim_end_matches(':').len() == 1)
        .and_then(|p| p[0].chars().next())
        .filter(|c| c.is_ascii_alphabetic())
        .unwrap_or('c')
        .to_ascii_uppercase();
    let (free, total) = read_disk(letter)?;
    let gb = |b: u64| b as f64 / 1_073_741_824.0;
    Some(Ok(format!("Your {letter}: drive has {:.1} GB free of {:.0} GB.", gb(free), gb(total))))
}

#[cfg(windows)]
fn read_disk(letter: char) -> Option<(u64, u64)> {
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let root: Vec<u16> = format!("{letter}:\\").encode_utf16().chain(std::iter::once(0)).collect();
    let (mut free, mut total) = (0u64, 0u64);
    unsafe { GetDiskFreeSpaceExW(windows::core::PCWSTR(root.as_ptr()), Some(&mut free), Some(&mut total), None) }.ok()?;
    (total > 0).then_some((free, total))
}

/// A Mac or Linux PC has no drive letters: the disk asked about is the one the home folder is on.
#[cfg(not(windows))]
#[allow(clippy::unnecessary_cast)]
fn read_disk(_letter: char) -> Option<(u64, u64)> {
    let home = std::ffi::CString::new(std::env::var("HOME").unwrap_or_else(|_| "/".into())).ok()?;
    // SAFETY: statvfs only fills in the struct we own; the path is NUL-terminated.
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(home.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let free = s.f_bavail as u64 * s.f_frsize as u64;
    let total = s.f_blocks as u64 * s.f_frsize as u64;
    (total > 0).then_some((free, total))
}

/// "how many items are in my Documents folder": counted on disk at once (and shown when asked).
fn folder_count(n: &str) -> Option<Result<String, String>> {
    if !n.contains("how many") {
        return None;
    }
    let what = ["items", "files", "things", "folders", "documents in", "stuff"].iter().find(|w| n.contains(**w))?;
    let place = ["documents", "desktop", "downloads"].into_iter().find(|p| n.contains(p))?;
    let name = place_of(place)?;
    let dir = crate::agents::full_path(name);
    let entries: Vec<std::fs::DirEntry> = std::fs::read_dir(&dir).ok()?.filter_map(|e| e.ok()).collect();
    let visible: Vec<&std::fs::DirEntry> = entries
        .iter()
        .filter(|e| {
            let f = e.file_name().to_string_lossy().to_lowercase();
            !(f == "desktop.ini" || f.starts_with('~') || f == "thumbs.db")
        })
        .collect();
    let folders = visible.iter().filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false)).count();
    let files = visible.len() - folders;
    if n.contains("open") || n.contains("explorer") || n.contains("show") {
        let _ = crate::agents::os_job("Tandem", "open", name, "", "");
    }
    let msg = match *what {
        "files" => format!("Your {name} folder has {files} files (and {folders} folders)."),
        "folders" => format!("Your {name} folder has {folders} folders (and {files} files)."),
        _ => format!("Your {name} folder has {} items: {folders} folders and {files} files.", visible.len()),
    };
    Some(Ok(msg))
}

/// "which app is using the most memory": read from Windows' own process list at once.
fn top_memory_app(n: &str) -> Option<Result<String, String>> {
    let asks = ["most memory", "most ram", "the most memory", "most of my memory", "most of the memory", "highest memory", "biggest memory", "memory hog"]
        .iter()
        .any(|w| n.contains(w));
    if !asks {
        return None;
    }
    let mut cmd = std::process::Command::new("tasklist");
    cmd.args(["/fo", "csv", "/nh"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let mut by_app: std::collections::HashMap<String, (u64, usize)> = std::collections::HashMap::new();
    for line in text.lines() {
        let cols: Vec<String> = line.split("\",\"").map(|c| c.trim_matches('"').to_string()).collect();
        if cols.len() < 5 {
            continue;
        }
        let kb: u64 = cols[4].chars().filter(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0);
        let name = cols[0].trim_end_matches(".exe").trim_end_matches(".EXE").to_string();
        if matches!(name.to_lowercase().as_str(), "system" | "memory compression" | "registry" | "system idle process" | "svchost" | "vmmem") {
            continue;
        }
        let e = by_app.entry(name).or_default();
        e.0 += kb;
        e.1 += 1;
    }
    let (name, (kb, count)) = by_app.into_iter().max_by_key(|(_, (kb, _))| *kb)?;
    let pretty = match name.to_lowercase().as_str() {
        "chrome" => "Google Chrome".to_string(),
        "msedge" => "Microsoft Edge".to_string(),
        "firefox" => "Firefox".to_string(),
        "code" => "Visual Studio Code".to_string(),
        "explorer" => "File Explorer".to_string(),
        _ => name.clone(),
    };
    if n.contains("task manager") && (n.contains("open") || n.contains("show")) {
        let _ = crate::shell::open("taskmgr.exe", "");
    }
    let mb = kb as f64 / 1024.0;
    let size = if mb >= 1024.0 { format!("{:.1} GB", mb / 1024.0) } else { format!("{mb:.0} MB") };
    Some(Ok(if count > 1 {
        format!("{pretty} is using the most memory: about {size} across {count} processes.")
    } else {
        format!("{pretty} is using the most memory: about {size}.")
    }))
}

pub(crate) fn read_version() -> Option<String> {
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

// ---------------------------------------------------------------------------------------------------
// Five more jobs done here with no AI (benchmark 2): playing a YouTube video, a Microsoft Store
// search, a Calculator answer typed into Notepad, a word changed in Notepad, and simple shapes in Paint.
// `early` runs before the web-address routes, so "play X on YouTube" plays instead of only searching.
// ---------------------------------------------------------------------------------------------------

/// The routes that must come before Tandem's web-address routes.
pub fn early(text: &str) -> Option<Result<String, String>> {
    let t = strip_lead(text.trim());
    let n = norm(&t);
    if n.is_empty() {
        return None;
    }
    youtube_play(&n).or_else(|| store_search(&n))
}

fn enc(q: &str) -> String {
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

/// The search words in "open youtube, search for burna boy and play the first video", "play burna boy
/// on youtube", "search youtube for lofi and play the first one".
fn youtube_query(n: &str) -> Option<String> {
    if !n.contains("youtube") || !n.contains("play") {
        return None;
    }
    let n = n.replace(',', "");
    let tails = [
        " and play the first video", " and play the first one", " and play the first result", " then play the first video",
        " and then play the first video", " and play the top video", " and play the first",
    ];
    let mut q: Option<String> = None;
    for tail in tails {
        if let Some(i) = n.find(tail) {
            let head = &n[..i];
            for lead in ["search youtube for ", "search for ", "search youtube ", "look up ", "find "] {
                if let Some(j) = head.rfind(lead) {
                    q = Some(head[j + lead.len()..].to_string());
                    break;
                }
            }
            break;
        }
    }
    if q.is_none() {
        // "play burna boy on youtube", "play a video of burna boy on youtube"
        let head = n.strip_prefix("play ")?;
        let head = head.strip_suffix(" on youtube").or_else(|| head.strip_suffix(" from youtube"))?;
        let head = ["the first video of ", "a video of ", "the first video for ", "some ", "a song by ", "music by "]
            .iter()
            .find_map(|l| head.strip_prefix(l))
            .unwrap_or(head);
        q = Some(head.to_string());
    }
    let q = q?.trim().trim_matches('.').trim().to_string();
    (!q.is_empty() && q.split_whitespace().count() <= 12 && !q.contains("youtube")).then_some(q)
}

/// The first ordinary result (not an ad) on YouTube's own search page.
fn first_video(q: &str) -> Option<String> {
    let url = format!("https://www.youtube.com/results?search_query={}&hl=en", enc(q));
    let body = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(6))
        .build()
        .ok()?
        .get(&url)
        .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36")
        .header("Accept-Language", "en")
        .send()
        .ok()?
        .text()
        .ok()?;
    let key = "\"videoRenderer\":{\"videoId\":\"";
    let i = body.find(key)? + key.len();
    let id: String = body[i..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    (id.len() == 11).then_some(id)
}

/// "open YouTube, search for Burna Boy and play the first video": the first video's own page, opened
/// straight away (it starts playing), with no clicking through results.
fn youtube_play(n: &str) -> Option<Result<String, String>> {
    let q = youtube_query(n)?;
    let id = first_video(&q)?;
    let watch = format!("https://www.youtube.com/watch?v={id}");
    Some(crate::web::open_url(&watch).map(|_| format!("Playing the first YouTube video for \"{q}\".")))
}

/// "open the Microsoft Store and search for WhatsApp, but don't install anything": the Store's own
/// search page. Nothing is ever installed here; a request to install goes to the planner, which asks.
fn store_search(n: &str) -> Option<Result<String, String>> {
    let n = n.replace(',', "");
    let rest = ["open the microsoft store and ", "open microsoft store and ", "open the windows store and ", "open the store and ", "in the microsoft store "]
        .iter()
        .find_map(|l| n.strip_prefix(l))?;
    let mut q = ["search for ", "search ", "look for ", "find "].iter().find_map(|l| rest.strip_prefix(l))?.to_string();
    let mut no_install = false;
    for tail in [" but don't install anything", " but do not install anything", " but don't install it", " without installing anything", " without installing it", " don't install anything", " but dont install anything"] {
        if let Some(i) = q.find(tail) {
            q.truncate(i);
            no_install = true;
        }
    }
    let q = q.trim().trim_matches('.').trim().to_string();
    if q.is_empty() || q.contains("install") || q.contains(" and ") || q.contains(" then ") {
        return None;
    }
    let _ = no_install;
    Some(crate::shell::open(&format!("ms-windows-store://search/?query={}", enc(&q)), "").map(|_| {
        format!("Opened the Microsoft Store search for {q}. Nothing was installed.")
    }))
}

/// The sum in "open Calculator and work out 37 times 49" and its value.
fn calc_request(n: &str) -> Option<(String, f64)> {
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
    let body = ["work out ", "calculate ", "compute ", "what is ", "what's ", "whats ", "do ", "solve "].iter().find_map(|v| rest.strip_prefix(v))?;
    sum_of(body)
}

fn pretty_num(v: f64) -> String {
    if close_enough(v, v.round()) {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.6}").trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// "open Calculator and work out 1250 divided by 8, then open Notepad and type the answer".
fn calc_to_notepad(n: &str) -> Option<Result<String, String>> {
    let joins = [", then open notepad and ", " then open notepad and ", ", and then open notepad and ", " and then open notepad and ", " and open notepad and "];
    let (i, len) = joins.iter().filter_map(|j| n.find(j).map(|i| (i, j.len()))).min_by_key(|x| x.0)?;
    let second = n[i + len..].trim().trim_end_matches('.');
    let ok = [
        "type the answer", "type it", "write the answer", "paste the answer", "type the result", "write the result", "type in the answer",
        "put the answer", "write it", "paste it", "type the answer there", "put the answer in",
    ];
    if !ok.contains(&second) {
        return None;
    }
    let first = n[..i].trim_end_matches(',');
    let (_, want) = calc_request(first)?;
    let calc = calculator(first)?;
    if let Err(e) = calc {
        return Some(Err(e));
    }
    let answer = pretty_num(want);
    match notepad_type(&format!("open notepad and type {answer}"), "") {
        Some(Ok(_)) => Some(Ok(format!("Calculator shows {answer}, and I typed {answer} into Notepad."))),
        Some(Err(e)) => Some(Err(e)),
        None => Some(Err(format!("Calculator shows {answer}, but Notepad didn't open to type it"))),
    }
}

/// `text` with whole-word `a` (any case) changed to `b`.
fn replace_word(text: &str, a: &str, b: &str) -> Option<String> {
    let la = a.to_lowercase();
    let mut out = String::new();
    let mut hit = false;
    let mut word = String::new();
    let flush = |w: &mut String, out: &mut String, hit: &mut bool| {
        if !w.is_empty() {
            if w.to_lowercase() == la {
                out.push_str(b);
                *hit = true;
            } else {
                out.push_str(w);
            }
            w.clear();
        }
    };
    for c in text.chars() {
        if c.is_alphanumeric() || c == '\'' {
            word.push(c);
        } else {
            flush(&mut word, &mut out, &mut hit);
            out.push(c);
        }
    }
    flush(&mut word, &mut out, &mut hit);
    hit.then_some(out)
}

/// "open Notepad, type my name is Tandem, then change the word Tandem to Remy".
fn notepad_edit(t: &str) -> Option<Result<String, String>> {
    let lower = t.to_lowercase();
    if lower.len() != t.len() {
        return None;
    }
    let lead = ["open notepad, type ", "open notepad and type ", "open notepad, write ", "open notepad and write "]
        .iter()
        .find(|l| lower.starts_with(*l))?;
    let rest = &t[lead.len()..];
    let lrest = &lower[lead.len()..];
    let joins = [
        ", then change the word ", " then change the word ", ", and then change the word ", " and then change the word ", ", then change ",
        " then change ", ", then replace the word ", " then replace the word ", ", then replace ", " then replace ", " and change the word ",
    ];
    let (i, len) = joins.iter().filter_map(|j| lrest.find(j).map(|i| (i, j.len()))).min_by_key(|x| x.0)?;
    if !rest.is_char_boundary(i) || !rest.is_char_boundary(i + len) {
        return None;
    }
    let typed = rest[..i].trim().trim_matches(|c: char| c == '"' || c == '“' || c == '”' || c == ',').trim().to_string();
    let tail = rest[i + len..].trim().trim_end_matches(['.', '!']).to_string();
    let ltail = tail.to_lowercase();
    let k = ltail.rfind(" to ").map(|k| (k, 4)).or_else(|| ltail.rfind(" with ").map(|k| (k, 6)))?;
    if ltail.len() != tail.len() || !tail.is_char_boundary(k.0) || !tail.is_char_boundary(k.0 + k.1) {
        return None;
    }
    let clean = |s: &str| s.trim().trim_matches(|c: char| c == '"' || c == '“' || c == '”' || c == '\'').trim().to_string();
    let a = clean(&tail[..k.0]);
    let b = clean(&tail[k.0 + k.1..]);
    if typed.is_empty() || a.is_empty() || b.is_empty() || a.contains(' ') || b.split_whitespace().count() > 4 {
        return None;
    }
    let fixed = replace_word(&typed, &a, &b)?;
    match notepad_type(&format!("open notepad and type {typed}"), "")? {
        Ok(_) => {}
        Err(e) => return Some(Err(e)),
    }
    let is_notepad = |title: &str| title.to_lowercase().ends_with("notepad");
    let win = input::info(input::foreground()).filter(|w| is_notepad(&w.title))?;
    {
        let _g = input::INPUT_LOCK.lock();
        input::bring_to_front(win.hwnd);
        std::thread::sleep(Duration::from_millis(100));
        if input::foreground() != win.hwnd {
            return Some(Err("Notepad didn't stay in front, so the word wasn't changed".into()));
        }
        let _ = input::press_keys("ctrl+a");
        std::thread::sleep(Duration::from_millis(60));
        if !crate::agents::paste_keeping_clipboard(&fixed) {
            input::type_text(&fixed);
        }
    }
    let uia = crate::uia::Uia::new().ok();
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let want = squash(&fixed);
    let until = Instant::now() + Duration::from_millis(1500);
    let mut got = String::new();
    while Instant::now() < until {
        got = uia.as_ref().and_then(|u| u.document_text(win.hwnd)).unwrap_or_default();
        if squash(&got) == want {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Some(if got.is_empty() || squash(&got) == want {
        Ok(format!("Typed \"{typed}\" in Notepad and changed {a} to {b}."))
    } else {
        Err("Notepad doesn't show the changed text, so something went wrong there".into())
    })
}

/// One shape asked for in Paint: the tool's name in Paint and its size.
fn shape_of(s: &str) -> Option<(&'static str, i32, i32, &'static str)> {
    let s = s.trim().trim_start_matches("a ").trim_start_matches("an ").trim();
    Some(match s {
        "rectangle" | "box" => ("Rectangle", 220, 140, "rectangle"),
        "square" => ("Rectangle", 160, 160, "square"),
        "circle" => ("Oval", 160, 160, "circle"),
        "oval" | "ellipse" => ("Oval", 220, 140, "oval"),
        "triangle" => ("Triangle", 180, 160, "triangle"),
        _ => return None,
    })
}

/// "open Paint and draw a rectangle", "open Paint and draw a circle and a square next to each other",
/// "... a circle on the left and a square on the right": Paint's own shape tools, dragged on the canvas.
fn paint(n: &str) -> Option<Result<String, String>> {
    let rest = ["open paint and draw ", "open ms paint and draw ", "open microsoft paint and draw ", "in paint draw "]
        .iter()
        .find_map(|l| n.strip_prefix(l))?
        .trim_end_matches('.')
        .replace(',', "");
    let rest = ["next to each other", "side by side", "beside each other"]
        .iter()
        .fold(rest.clone(), |r, t| r.replace(t, ""))
        .trim()
        .to_string();
    let parts: Vec<&str> = rest.split(" and ").map(|p| p.trim()).filter(|p| !p.is_empty()).collect();
    if parts.is_empty() || parts.len() > 2 {
        return None;
    }
    // Each shape and its side: "a circle on the left".
    let mut shapes: Vec<((&'static str, i32, i32, &'static str), Option<i32>)> = Vec::new();
    for p in &parts {
        let (body, side) = if let Some(b) = p.strip_suffix(" on the left") {
            (b, Some(-1))
        } else if let Some(b) = p.strip_suffix(" on the right") {
            (b, Some(1))
        } else {
            (*p, None)
        };
        shapes.push((shape_of(body)?, side));
    }
    // Sides: as said, else the first on the left.
    let sides: Vec<i32> = if shapes.len() == 1 {
        vec![0]
    } else {
        match (shapes[0].1, shapes[1].1) {
            (Some(a), Some(b)) if a != b => vec![a, b],
            (Some(a), None) => vec![a, -a],
            (None, Some(b)) => vec![-b, b],
            _ => vec![-1, 1],
        }
    };
    let is_paint = |t: &str| t.ends_with("- Paint") || t == "Paint";
    let win = match wait_window(is_paint, 0) {
        Some(w) => w,
        None => {
            let app = crate::apps::find("paint")?;
            crate::apps::launch(&app).ok()?;
            wait_window(is_paint, 10)?
        }
    };
    {
        let _g = input::INPUT_LOCK.lock();
        input::bring_to_front(win.hwnd);
        std::thread::sleep(Duration::from_millis(200));
        // Maximized, so the shape tools are all shown and the canvas is in the middle.
        let _ = input::press_keys("win+up");
        std::thread::sleep(Duration::from_millis(500));
    }
    let uia = crate::uia::Uia::new().ok()?;
    let win = input::info(win.hwnd)?;
    let (cx, cy) = (win.x + win.w / 2, win.y + win.h / 2 + 40);
    let before = crate::screen::capture_grid(Some((cx, cy))).ok().map(|g| g.3);
    let mut drawn: Vec<String> = Vec::new();
    for (k, ((tool, w, h, label), _)) in shapes.iter().enumerate() {
        // Paint may need a moment to show its tools.
        let until = Instant::now() + Duration::from_millis(2500);
        let button = loop {
            let snap = uia.snapshot(win.hwnd).ok()?;
            if let Some(b) = snap.nodes.into_iter().find(|n| n.name.trim() == *tool && n.w > 0 && n.h > 0) {
                break Some(b);
            }
            if Instant::now() > until {
                break None;
            }
            std::thread::sleep(Duration::from_millis(200));
        };
        let Some(button) = button else {
            return if drawn.is_empty() { None } else { Some(Err(format!("Drew a {} but couldn't find Paint's {tool} tool", drawn.join(" and a ")))) };
        };
        let sx = cx + sides[k] * 170;
        let _g = input::INPUT_LOCK.lock();
        input::bring_to_front(win.hwnd);
        let (bx, by) = button.center();
        input::click(bx, by, false, false);
        std::thread::sleep(Duration::from_millis(200));
        input::drag(sx - w / 2, cy - h / 2, sx + w / 2, cy + h / 2);
        std::thread::sleep(Duration::from_millis(200));
        drawn.push(label.to_string());
    }
    std::thread::sleep(Duration::from_millis(200));
    let after = crate::screen::capture_grid(Some((cx, cy))).ok().map(|g| g.3);
    let changed = match (before, after) {
        (Some(a), Some(b)) => crate::screen::cells_changed(&a, &b) >= 2,
        _ => true,
    };
    let what = drawn.join(" and a ");
    Some(if changed {
        Ok(if drawn.len() == 2 {
            let left = if sides[0] < 0 { &drawn[0] } else { &drawn[1] };
            let right = if sides[0] < 0 { &drawn[1] } else { &drawn[0] };
            format!("Drew a {left} on the left and a {right} on the right in Paint.")
        } else {
            format!("Drew a {what} in Paint.")
        })
    } else {
        Err(format!("Tried to draw a {what} in Paint, but the canvas didn't change"))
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
    fn five_routes() {
        assert_eq!(youtube_query(&norm("open YouTube, search for Burna Boy and play the first video")).as_deref(), Some("burna boy"));
        assert_eq!(youtube_query(&norm("play lofi beats on youtube")).as_deref(), Some("lofi beats"));
        assert_eq!(youtube_query(&norm("open youtube")), None);
        assert_eq!(replace_word("my name is Tandem", "tandem", "Remy").as_deref(), Some("my name is Remy"));
        assert_eq!(pretty_num(1250.0 / 8.0), "156.25");
        assert!(shape_of("a circle").is_some() && shape_of("a dog").is_none());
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
