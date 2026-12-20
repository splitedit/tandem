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

#[cfg(not(windows))]
pub fn open(target: &str, _args: &str) -> Result<(), String> {
    Err(format!("opening {target} is Windows only"))
}
