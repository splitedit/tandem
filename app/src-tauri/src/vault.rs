//! Saved secrets (passwords, codes, account numbers) for agents to type, kept in Windows
//! Credential Manager, never in Tandem's files, the AI's prompt or the Logs tab.
//!
//! The person adds one in Control Panel > Credential Manager > Windows Credentials > Add a generic
//! credential, with the address "Tandem:<name>" (for example Tandem:bank-pin) and the secret as
//! the password. The AI only ever sees the names, and writes {{secret:bank-pin}} where it should
//! be typed; the desktop driver puts the value in and hands it to agent-desktop on its standard
//! input, so it never appears on a command line or in a log.

const PREFIX: &str = "Tandem:";

#[cfg(windows)]
#[cfg_attr(feature = "admin", allow(dead_code))]
mod imp {
    use std::ffi::c_void;

    #[repr(C)]
    struct CredentialW {
        flags: u32,
        kind: u32,
        target_name: *mut u16,
        comment: *mut u16,
        last_written: [u32; 2],
        blob_size: u32,
        blob: *mut u8,
        persist: u32,
        attribute_count: u32,
        attributes: *mut c_void,
        target_alias: *mut u16,
        user_name: *mut u16,
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn CredEnumerateW(filter: *const u16, flags: u32, count: *mut u32, creds: *mut *mut *mut CredentialW) -> i32;
        fn CredReadW(target: *const u16, kind: u32, flags: u32, cred: *mut *mut CredentialW) -> i32;
        fn CredWriteW(cred: *const CredentialW, flags: u32) -> i32;
        fn CredDeleteW(target: *const u16, kind: u32, flags: u32) -> i32;
        fn CredFree(buf: *const c_void);
    }

    const CRED_TYPE_GENERIC: u32 = 1;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn from_wide(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        let mut n = 0usize;
        while *p.add(n) != 0 && n < 4096 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }

    pub fn targets(prefix: &str) -> Vec<String> {
        let filter = wide(&format!("{prefix}*"));
        let mut count: u32 = 0;
        let mut creds: *mut *mut CredentialW = std::ptr::null_mut();
        let mut out = Vec::new();
        unsafe {
            if CredEnumerateW(filter.as_ptr(), 0, &mut count, &mut creds) == 0 || creds.is_null() {
                return out;
            }
            for i in 0..count as usize {
                let c = *creds.add(i);
                if !c.is_null() && (*c).kind == CRED_TYPE_GENERIC {
                    out.push(from_wide((*c).target_name));
                }
            }
            CredFree(creds as *const c_void);
        }
        out
    }

    pub fn read(target: &str) -> Option<String> {
        let t = wide(target);
        let mut cred: *mut CredentialW = std::ptr::null_mut();
        unsafe {
            if CredReadW(t.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred) == 0 || cred.is_null() {
                return None;
            }
            let size = (*cred).blob_size as usize;
            let bytes = if size == 0 || (*cred).blob.is_null() {
                Vec::new()
            } else {
                std::slice::from_raw_parts((*cred).blob, size).to_vec()
            };
            CredFree(cred as *const c_void);
            // Credential Manager stores what is typed in its Password box as UTF-16.
            if bytes.len() % 2 == 0 && !bytes.is_empty() {
                let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                if let Ok(s) = String::from_utf16(&units) {
                    if !s.contains('\0') {
                        return Some(s);
                    }
                }
            }
            String::from_utf8(bytes).ok()
        }
    }

    /// Saves `value` (as UTF-16, the way read() expects) under `target`, for this Windows user.
    pub fn write(target: &str, value: &str) -> bool {
        let mut t = wide(target);
        let mut user = wide("Tandem");
        let mut blob: Vec<u8> = value.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        let cred = CredentialW {
            flags: 0,
            kind: CRED_TYPE_GENERIC,
            target_name: t.as_mut_ptr(),
            comment: std::ptr::null_mut(),
            last_written: [0, 0],
            blob_size: blob.len() as u32,
            blob: blob.as_mut_ptr(),
            persist: 2, // CRED_PERSIST_LOCAL_MACHINE: this user, this PC
            attribute_count: 0,
            attributes: std::ptr::null_mut(),
            target_alias: std::ptr::null_mut(),
            user_name: user.as_mut_ptr(),
        };
        unsafe { CredWriteW(&cred, 0) != 0 }
    }

    pub fn delete(target: &str) {
        let t = wide(target);
        unsafe {
            CredDeleteW(t.as_ptr(), CRED_TYPE_GENERIC, 0);
        }
    }
}

#[cfg(not(windows))]
#[cfg_attr(feature = "admin", allow(dead_code))]
mod imp {
    // The system's own password store: the login keychain on a Mac, the Secret Service
    // (GNOME Keyring, KWallet) on Linux. Neither lists entries by name, so a small index entry
    // keeps the names (never the values).
    const SERVICE: &str = "Tandem";
    const INDEX: &str = "Tandem index";

    fn entry(target: &str) -> Option<keyring::Entry> {
        keyring::Entry::new(SERVICE, target).ok()
    }

    fn index() -> Vec<String> {
        entry(INDEX)
            .and_then(|e| e.get_password().ok())
            .map(|s| s.lines().map(str::to_string).filter(|l| !l.is_empty()).collect())
            .unwrap_or_default()
    }

    fn save_index(v: &[String]) {
        if let Some(e) = entry(INDEX) {
            let _ = e.set_password(&v.join("\n"));
        }
    }

    pub fn targets(prefix: &str) -> Vec<String> {
        index().into_iter().filter(|t| t.starts_with(prefix)).collect()
    }

    pub fn read(target: &str) -> Option<String> {
        entry(target)?.get_password().ok()
    }

    pub fn write(target: &str, value: &str) -> bool {
        let ok = entry(target).map(|e| e.set_password(value).is_ok()).unwrap_or(false);
        if ok {
            let mut i = index();
            if !i.iter().any(|t| t == target) {
                i.push(target.to_string());
                save_index(&i);
            }
        }
        ok
    }

    pub fn delete(target: &str) {
        if let Some(e) = entry(target) {
            let _ = e.delete_credential();
        }
        let i: Vec<String> = index().into_iter().filter(|t| t != target).collect();
        save_index(&i);
    }
}

/// The names of the saved secrets (without "Tandem:"), for the AI.
pub fn list() -> Vec<String> {
    let mut v: Vec<String> = imp::targets(PREFIX)
        .into_iter()
        .filter_map(|t| t.strip_prefix(PREFIX).map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty() && s.len() <= 60)
        .collect();
    v.sort();
    v.dedup();
    v.truncate(40);
    v
}

/// The value of one saved secret, to be typed and then forgotten.
pub fn get(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() || name.len() > 60 {
        return None;
    }
    imp::read(&format!("{PREFIX}{name}"))
}

/// Tandem's own saved values (the account sign-in), under names that do not start with
/// "Tandem:", so they are never listed to the AI or typed by an agent.
#[cfg_attr(feature = "admin", allow(dead_code))]
pub fn save(target: &str, value: &str) -> bool {
    !target.starts_with(PREFIX) && imp::write(target, value)
}

#[cfg_attr(feature = "admin", allow(dead_code))]
pub fn read_named(target: &str) -> Option<String> {
    if target.starts_with(PREFIX) {
        return None;
    }
    imp::read(target).filter(|v| !v.is_empty())
}

#[cfg_attr(feature = "admin", allow(dead_code))]
pub fn forget(target: &str) {
    if !target.starts_with(PREFIX) {
        imp::delete(target);
    }
}
