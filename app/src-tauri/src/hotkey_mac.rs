// macOS: hold the Command key on its own to talk (the Mac's counterpart of the Windows key).
// Command shortcuts (Cmd+C, Cmd+Tab...) still work: listening only starts after Command has been
// held alone for HOLD_MS, and pressing any other key while it is held drops the recording.
// Esc stops every agent.
//
// The keyboard state is read every 30 ms from the system (CGEventSourceKeyState), which needs the
// Input Monitoring permission; macOS asks for it the first time.
use super::{Key, HOLD_MS};
use crate::mac_sys as sys;
use std::sync::mpsc::Sender;

const COMMAND_FLAG: u64 = 0x0010_0000;
const OTHER_MODS: u64 = 0x0002_0000 | 0x0004_0000 | 0x0008_0000 | 0x0080_0000; // shift, control, option, fn
const CMD_LEFT: u16 = 0x37;
const CMD_RIGHT: u16 = 0x36;
const ESCAPE: u16 = 0x35;

fn other_key_down() -> bool {
    (0u16..128).any(|k| k != CMD_LEFT && k != CMD_RIGHT && !(0x38..=0x3F).contains(&k) && sys::key_down(k))
}

pub fn install(tx: Sender<Key>) {
    if !sys::listen_trusted(true) {
        crate::live::note(
            "hotkey: holding Command to talk needs Input Monitoring: System Settings > Privacy & Security > Input Monitoring, then turn Tandem on",
        );
    }
    std::thread::spawn(move || {
        let mut down_at: Option<std::time::Instant> = None;
        let mut other = false;
        let mut active = false;
        let mut esc_was = false;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(30));
            let flags = sys::flags_now();
            let esc = sys::key_down(ESCAPE);
            if esc && !esc_was {
                let _ = tx.send(Key::Escape);
            }
            esc_was = esc;
            let cmd = flags & COMMAND_FLAG != 0;
            if cmd {
                if down_at.is_none() {
                    down_at = Some(std::time::Instant::now());
                    other = false;
                }
                if flags & OTHER_MODS != 0 || other_key_down() {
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
