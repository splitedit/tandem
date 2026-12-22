//! Opens web addresses, files, folders and apps the way the Run box and a double click do:
//! Windows' own ShellExecute, called directly. No rundll32, no cmd, no PowerShell, so security
//! software sees an ordinary program opening a link, not a pattern that malware uses.

/// Opens `target` (an https address, a file, a folder or a program) with optional `args`.
#[cfg(windows)]
pub fn open(target: &str, args: &str) -> Result<(), String> {
    use std::ffi::c_void;
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut c_void,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> *mut c_void;
    }
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let target = target.trim();
    if target.is_empty() {
        return Err("nothing to open".into());
    }
    let op = wide("open");
    let file = wide(target);
    let params = wide(args.trim());
    // SAFETY: every pointer is a NUL-terminated UTF-16 buffer that lives until the call returns;
    // the null ones are allowed by ShellExecuteW. 1 is SW_SHOWNORMAL.
    let r = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            if args.trim().is_empty() { std::ptr::null() } else { params.as_ptr() },
            std::ptr::null(),
            1,
        )
    };
    let code = r as isize;
    if code > 32 {
        Ok(())
    } else {
        Err(match code {
            2 | 3 => format!("Windows couldn't find {target}"),
            5 => format!("Windows refused to open {target}"),
            31 => format!("nothing on this PC opens {target}"),
            _ => format!("Windows couldn't open {target} (code {code})"),
        })
    }
}

/// Splits "a \"b c\" d" into a, b c, d.
#[cfg(not(windows))]
fn split_args(args: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in args.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Opens a file, folder, web address or app the way the system does when you double-click it:
/// `open` on a Mac, the desktop's default handler (xdg-open) on Linux. With `args`, the target is
/// a program and is started with them.
#[cfg(not(windows))]
pub fn open(target: &str, args: &str) -> Result<(), String> {
    use std::process::{Command, Stdio};
    let target = target.trim();
    if target.is_empty() {
        return Err("nothing to open".into());
    }
    let args = split_args(args.trim());
    let web = target.starts_with("http://") || target.starts_with("https://");
    let mut cmd;
    #[cfg(target_os = "macos")]
    {
        cmd = Command::new("open");
        if !args.is_empty() && !web {
            cmd.arg("-a").arg(target).arg("--args").args(&args);
        } else {
            cmd.arg(target);
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let program = !web && !args.is_empty() && (std::path::Path::new(target).is_file() || !target.contains('/'));
        if program {
            cmd = Command::new(target);
            cmd.args(&args);
        } else {
            cmd = Command::new("xdg-open");
            cmd.arg(target);
        }
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("couldn't open {target}: {e}"))
}

/// The local date and time from the system clock and time zone: (year, month, day, weekday with
/// Sunday 0, hour, minute).
#[cfg(not(windows))]
pub fn local_tm() -> (u16, u16, u16, u16, u16, u16) {
    let mut t: libc::time_t = 0;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: time() fills t; localtime_r only writes into the tm we own.
    unsafe {
        libc::time(&mut t);
        libc::localtime_r(&t, &mut tm);
    }
    ((tm.tm_year + 1900) as u16, (tm.tm_mon + 1) as u16, tm.tm_mday as u16, tm.tm_wday as u16, tm.tm_hour as u16, tm.tm_min as u16)
}
