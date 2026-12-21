//! The PC's master volume (the default playback device), as a percentage.
//! Used by the volume slider in the launcher menu and in the Guide menu.

/// The sliders move in steps of this many percent.
pub const STEP: u8 = 10;

/// Current volume, 0..=100; 0 while muted.
pub fn get() -> Result<u8, String> {
    imp::get()
}

/// Sets the volume, 0..=100, and unmutes unless it is 0.
pub fn set(percent: u8) -> Result<(), String> {
    imp::set(percent.min(100))
}

/// Moves the volume `steps` slider steps up (or down when negative) from the
/// nearest step; returns the new volume.
pub fn nudge(steps: i32) -> Result<u8, String> {
    let level = (get()? as i32 + STEP as i32 / 2) / STEP as i32 + steps;
    let percent = (level * STEP as i32).clamp(0, 100) as u8;
    set(percent)?;
    Ok(percent)
}

#[tauri::command]
pub fn get_volume() -> Result<u8, String> {
    get()
}

#[tauri::command]
pub fn set_volume(percent: u8) -> Result<(), String> {
    set(percent)
}

#[cfg(windows)]
mod imp {
    use windows::core::{Result, GUID};
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    /// Runs `f` on the default playback device's volume control. COM is set up
    /// for the call; a thread that already has it (e.g. the UI thread) keeps its own.
    fn with_endpoint<T>(f: impl FnOnce(&IAudioEndpointVolume) -> Result<T>) -> std::result::Result<T, String> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_err() && hr != RPC_E_CHANGED_MODE {
            return Err(format!("Couldn't start COM: {hr}"));
        }
        let result = (|| unsafe {
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
            f(&volume)
        })();
        if hr.is_ok() {
            unsafe { CoUninitialize() };
        }
        result.map_err(|e| format!("Couldn't reach the speakers: {}", e.message()))
    }

    pub fn get() -> std::result::Result<u8, String> {
        with_endpoint(|v| unsafe {
            if v.GetMute()?.as_bool() {
                return Ok(0);
            }
            Ok((v.GetMasterVolumeLevelScalar()? * 100.0).round() as u8)
        })
    }

    pub fn set(percent: u8) -> std::result::Result<(), String> {
        with_endpoint(|v| unsafe {
            v.SetMasterVolumeLevelScalar(percent as f32 / 100.0, std::ptr::null::<GUID>())?;
            v.SetMute(percent == 0, std::ptr::null::<GUID>())
        })
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn get() -> Result<u8, String> {
        Err("Volume control is only implemented on Windows".into())
    }
    pub fn set(_percent: u8) -> Result<(), String> {
        get().map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn step_rounding() {
        // nudge's level arithmetic, without touching the real device.
        let level = |p: i32| (p + super::STEP as i32 / 2) / super::STEP as i32;
        assert_eq!(level(37), 4);
        assert_eq!(level(35), 4);
        assert_eq!(level(34), 3);
        assert_eq!(level(100), 10);
    }
}
