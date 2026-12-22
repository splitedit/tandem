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

#[cfg(not(windows))]
mod imp {
    pub fn get() -> Result<(u8, bool), String> {
        Ok((50, false))
    }
    pub fn set(_pct: u8) -> Result<(), String> {
        Ok(())
    }
}

/// (level 0 to 100, muted)
pub fn get() -> Result<(u8, bool), String> {
    imp::get()
}

pub fn set(pct: u8) -> Result<(), String> {
    imp::set(pct)
}
