// Linux: hold the Super key (the Windows key) on its own to talk. Super shortcuts still work:
// listening only starts after Super has been held alone for HOLD_MS, and any other key pressed
// while it is held drops the recording. Esc stops every agent.
//
// The keyboard is read every 30 ms. First choice is the kernel's own key state (/dev/input), which
// works on X11 and Wayland alike for people in the "input" group; otherwise the X server's
// (X11 sessions, and XWayland apps on Wayland).
use super::{Key, HOLD_MS};
use crate::linux_sys as sys;
use std::os::unix::io::AsRawFd;
use std::sync::mpsc::Sender;

const KEY_ESC: usize = 1;
const KEY_LEFTMETA: usize = 125;
const KEY_RIGHTMETA: usize = 126;
const KEY_BYTES: usize = 96; // KEY_MAX (0x2ff) / 8 + 1

const fn ioc_read(nr: u64, size: u64) -> u64 {
    (2 << 30) | (size << 16) | ((b'E' as u64) << 8) | nr
}

fn bit(buf: &[u8], i: usize) -> bool {
    buf.get(i / 8).map(|b| b & (1 << (i % 8)) != 0).unwrap_or(false)
}

/// Keyboards under /dev/input that this user may read (they have letter keys).
fn keyboards() -> Vec<std::fs::File> {
    let Ok(dir) = std::fs::read_dir("/dev/input") else { return Vec::new() };
    dir.filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with("event"))
        .filter_map(|e| std::fs::File::open(e.path()).ok())
        .filter(|f| {
            let mut bits = [0u8; KEY_BYTES];
            // EVIOCGBIT(EV_KEY): which keys this device has. A keyboard has A (30) and Z (44).
            let r = unsafe { libc::ioctl(f.as_raw_fd(), ioc_read(0x21, KEY_BYTES as u64) as _, bits.as_mut_ptr()) };
            r >= 0 && bit(&bits, 30) && bit(&bits, 44)
        })
        .collect()
}

/// The keys held down right now as Linux key codes (a bitmap), from wherever they can be read.
enum Source {
    Evdev(Vec<std::fs::File>),
    X11,
}

impl Source {
    fn held(&self) -> Option<[u8; KEY_BYTES]> {
        let mut all = [0u8; KEY_BYTES];
        match self {
            Source::Evdev(files) => {
                for f in files {
                    let mut buf = [0u8; KEY_BYTES];
                    let r = unsafe { libc::ioctl(f.as_raw_fd(), ioc_read(0x18, KEY_BYTES as u64) as _, buf.as_mut_ptr()) };
                    if r >= 0 {
                        for (a, b) in all.iter_mut().zip(buf) {
                            *a |= b;
                        }
                    }
                }
            }
            Source::X11 => {
                // X key codes are Linux key codes plus 8.
                let x = sys::x()?.keymap()?;
                for code in 8..256usize {
                    if bit(&x, code) && code - 8 < KEY_BYTES * 8 {
                        all[(code - 8) / 8] |= 1 << ((code - 8) % 8);
                    }
                }
            }
        }
        Some(all)
    }
}

pub fn install(tx: Sender<Key>) {
    let kb = keyboards();
    let source = if !kb.is_empty() {
        Source::Evdev(kb)
    } else if sys::x().is_some() {
        if sys::wayland() {
            crate::live::note("hotkey: on Wayland, holding Super only works while an XWayland app is in front; add yourself to the \"input\" group (sudo usermod -aG input $USER, then log in again) for it to work everywhere");
        }
        Source::X11
    } else {
        crate::live::note("hotkey: can't read the keyboard; add yourself to the \"input\" group (sudo usermod -aG input $USER, then log in again) to hold Super to talk");
        return;
    };
    std::thread::spawn(move || {
        let mut down_at: Option<std::time::Instant> = None;
        let mut other = false;
        let mut active = false;
        let mut esc_was = false;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(30));
            let Some(keys) = source.held() else { continue };
            let esc = bit(&keys, KEY_ESC);
            if esc && !esc_was {
                let _ = tx.send(Key::Escape);
            }
            esc_was = esc;
            let meta = bit(&keys, KEY_LEFTMETA) || bit(&keys, KEY_RIGHTMETA);
            if meta {
                if down_at.is_none() {
                    down_at = Some(std::time::Instant::now());
                    other = false;
                }
                // Any other keyboard key (mouse buttons live above 0x100 and don't count).
                if (1..0x100).any(|k| k != KEY_LEFTMETA && k != KEY_RIGHTMETA && bit(&keys, k)) {
                    other = true;
                    if active {
                        active = false;
                        let _ = tx.send(Key::Cancel);
                    }
                }
                let held = down_at.map(|t| t.elapsed().as_millis() as u64).unwrap_or(0);
                if !active && !other && held >= HOLD_MS && crate::hover::hold_to_talk() && crate::hover::ready() {
                    active = true;
                    let _ = tx.send(Key::Press);
                }
            } else {
                down_at = None;
                if active {
                    active = false;
                    let _ = tx.send(Key::Release);
                }
            }
        }
    });
}
