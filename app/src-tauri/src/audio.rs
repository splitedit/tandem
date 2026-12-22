//! The PC's speaker volume, for the setup's volume check: what it is now (and whether it is muted),
//! and setting it to a level, which also unmutes it.

#[cfg(windows)]
mod imp {
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

    fn endpoint() -> Result<IAudioEndpointVolume, String> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
            let dev = en.GetDefaultAudioEndpoint(eRender, eConsole).map_err(|_| "no speakers found".to_string())?;
            dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).map_err(|e| e.to_string())
        }
    }

    pub fn get() -> Result<(u8, bool), String> {
        let v = endpoint()?;
        unsafe {
            let level = v.GetMasterVolumeLevelScalar().map_err(|e| e.to_string())?;
            let muted = v.GetMute().map_err(|e| e.to_string())?.as_bool();
            Ok(((level * 100.0).round().clamp(0.0, 100.0) as u8, muted))
        }
    }

    pub fn set(pct: u8) -> Result<(), String> {
        let v = endpoint()?;
        unsafe {
            v.SetMute(false, std::ptr::null()).map_err(|e| e.to_string())?;
            v.SetMasterVolumeLevelScalar(f32::from(pct.min(100)) / 100.0, std::ptr::null()).map_err(|e| e.to_string())
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    fn osa(script: &str) -> Result<String, String> {
        let out = std::process::Command::new("osascript").args(["-e", script]).output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    pub fn get() -> Result<(u8, bool), String> {
        let level: f64 = osa("output volume of (get volume settings)")?.parse().map_err(|_| "no speakers found".to_string())?;
        let muted = osa("output muted of (get volume settings)").map(|s| s == "true").unwrap_or(false);
        Ok((level.round().clamp(0.0, 100.0) as u8, muted))
    }

    pub fn set(pct: u8) -> Result<(), String> {
        osa(&format!("set volume output volume {} without output muted", pct.min(100))).map(|_| ())
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::process::Command;

    fn run(prog: &str, args: &[&str]) -> Option<String> {
        let out = Command::new(prog).args(args).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).to_string())
    }

    /// PipeWire's wpctl first (most desktops now), then PulseAudio's pactl.
    pub fn get() -> Result<(u8, bool), String> {
        if let Some(s) = run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]) {
            // "Volume: 0.45" or "Volume: 0.45 [MUTED]"
            let v: f64 = s.split_whitespace().nth(1).and_then(|n| n.parse().ok()).unwrap_or(0.5);
            return Ok(((v * 100.0).round().clamp(0.0, 100.0) as u8, s.contains("MUTED")));
        }
        if let Some(s) = run("pactl", &["get-sink-volume", "@DEFAULT_SINK@"]) {
            let pct = s.split('/').nth(1).and_then(|p| p.trim().trim_end_matches('%').parse::<u8>().ok()).unwrap_or(50);
            let muted = run("pactl", &["get-sink-mute", "@DEFAULT_SINK@"]).map(|m| m.contains("yes")).unwrap_or(false);
            return Ok((pct.min(100), muted));
        }
        Err("no sound system found (wpctl or pactl)".into())
    }

    pub fn set(pct: u8) -> Result<(), String> {
        let pct = pct.min(100);
        if run("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &format!("{:.2}", f64::from(pct) / 100.0)]).is_some() {
            let _ = run("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "0"]);
            return Ok(());
        }
        if run("pactl", &["set-sink-volume", "@DEFAULT_SINK@", &format!("{pct}%")]).is_some() {
            let _ = run("pactl", &["set-sink-mute", "@DEFAULT_SINK@", "0"]);
            return Ok(());
        }
        Err("no sound system found (wpctl or pactl)".into())
    }
}

/// (level 0 to 100, muted)
pub fn get() -> Result<(u8, bool), String> {
    imp::get()
}

pub fn set(pct: u8) -> Result<(), String> {
    imp::set(pct)
}
