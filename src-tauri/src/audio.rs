//! Volume of the default playback device (Core Audio).
use crate::action::{WM_DEVICE_CHANGED, WM_VOLUME_CHANGED};
use crate::keys::HAS_AUDIO;
use std::sync::atomic::Ordering::SeqCst;
use windows::{
    Win32::{
        Foundation::*,
        Media::Audio::{Endpoints::*, *},
        System::Com::*,
        UI::WindowsAndMessaging::PostThreadMessageW,
    },
    core::*,
};

/// Marks our own changes, so the change callback can ignore them.
const OURS: GUID = GUID::from_u128(0x5d0c4c1e_8f0b_4b8e_9d6b_6a1f0c7e2a51);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VolumeState {
    pub percent: u8,
    pub muted: bool,
}

/// Two percent, like Windows, always landing on a whole percent.
pub fn step(current: f32, up: bool) -> f32 {
    let delta = if up { 2.0 } else { -2.0 };
    (current * 100.0 + delta).round().clamp(0.0, 100.0) / 100.0
}

#[implement(IAudioEndpointVolumeCallback)]
struct OnVolume(u32);
impl IAudioEndpointVolumeCallback_Impl for OnVolume_Impl {
    fn OnNotify(&self, data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        // SAFETY: Core Audio passes valid data for the length of this call.
        if let Some(d) = unsafe { data.as_ref() }
            && d.guidEventContext != OURS
        {
            let _ = unsafe { PostThreadMessageW(self.0, WM_VOLUME_CHANGED, WPARAM(0), LPARAM(0)) };
        }
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct OnDevice(u32);
impl IMMNotificationClient_Impl for OnDevice_Impl {
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eMultimedia {
            let _ = unsafe { PostThreadMessageW(self.0, WM_DEVICE_CHANGED, WPARAM(0), LPARAM(0)) };
        }
        Ok(())
    }
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

pub struct Audio {
    tid: u32,
    devices: IMMDeviceEnumerator,
    _on_device: IMMNotificationClient,
    endpoint: Option<(IAudioEndpointVolume, IAudioEndpointVolumeCallback)>,
    last: Option<VolumeState>,
}

impl Audio {
    /// `tid`: the thread that gets WM_VOLUME_CHANGED and WM_DEVICE_CHANGED. COM must be initialized.
    pub fn new(tid: u32) -> Result<Self> {
        let on_device: IMMNotificationClient = OnDevice(tid).into();
        let devices: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
        unsafe { devices.RegisterEndpointNotificationCallback(&on_device)? };
        let mut audio = Audio { tid, devices, _on_device: on_device, endpoint: None, last: None };
        audio.reopen();
        Ok(audio)
    }

    pub fn state(&self) -> Option<VolumeState> {
        self.last
    }

    /// Follows the current default device. Without one, volume keys go back to Windows.
    pub fn reopen(&mut self) {
        if let Some((volume, callback)) = self.endpoint.take() {
            let _ = unsafe { volume.UnregisterControlChangeNotify(&callback) };
        }
        self.endpoint = self.open().ok();
        self.last = self.read().ok();
        HAS_AUDIO.store(self.last.is_some(), SeqCst);
    }

    fn open(&self) -> Result<(IAudioEndpointVolume, IAudioEndpointVolumeCallback)> {
        let callback: IAudioEndpointVolumeCallback = OnVolume(self.tid).into();
        unsafe {
            let device = self.devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
            let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
            volume.RegisterControlChangeNotify(&callback)?;
            Ok((volume, callback))
        }
    }

    fn endpoint(&self) -> Result<&IAudioEndpointVolume> {
        self.endpoint.as_ref().map(|e| &e.0).ok_or_else(|| ERROR_NOT_FOUND.to_hresult().into())
    }

    fn read(&self) -> Result<VolumeState> {
        let v = self.endpoint()?;
        unsafe {
            let percent = (v.GetMasterVolumeLevelScalar()? * 100.0).round() as u8;
            Ok(VolumeState { percent, muted: v.GetMute()?.as_bool() })
        }
    }

    /// Volume up also unmutes; volume down keeps the mute.
    fn try_step(&self, up: bool) -> Result<VolumeState> {
        let v = self.endpoint()?;
        unsafe {
            v.SetMasterVolumeLevelScalar(step(v.GetMasterVolumeLevelScalar()?, up), &OURS)?;
            if up && v.GetMute()?.as_bool() {
                v.SetMute(false, &OURS)?;
            }
        }
        self.read()
    }

    /// Choosing a volume by hand also unmutes, unless it is zero.
    fn try_set(&self, percent: u8) -> Result<VolumeState> {
        let v = self.endpoint()?;
        unsafe {
            v.SetMasterVolumeLevelScalar(percent.min(100) as f32 / 100.0, &OURS)?;
            if percent > 0 && v.GetMute()?.as_bool() {
                v.SetMute(false, &OURS)?;
            }
        }
        self.read()
    }

    fn try_mute(&self) -> Result<VolumeState> {
        let v = self.endpoint()?;
        unsafe { v.SetMute(!v.GetMute()?.as_bool(), &OURS)? };
        self.read()
    }

    /// A device can vanish between two presses: reopen and try once more.
    fn change(&mut self, f: impl Fn(&Self) -> Result<VolumeState>) -> Option<VolumeState> {
        let state = f(self).or_else(|_| {
            self.reopen();
            f(self)
        });
        HAS_AUDIO.store(state.is_ok(), SeqCst);
        self.last = state.ok();
        self.last
    }

    pub fn step(&mut self, up: bool) -> Option<VolumeState> {
        self.change(|a| a.try_step(up))
    }

    pub fn set(&mut self, percent: u8) -> Option<VolumeState> {
        self.change(|a| a.try_set(percent))
    }

    pub fn toggle_mute(&mut self) -> Option<VolumeState> {
        self.change(Self::try_mute)
    }

    /// The new state, if someone else really changed it.
    pub fn changed_outside(&mut self) -> Option<VolumeState> {
        let now = self.read().ok()?;
        (self.last.replace(now) != Some(now)).then_some(now)
    }
}

#[cfg(test)]
mod tests {
    use super::step;

    #[test]
    fn one_press_is_two_percent() {
        assert_eq!(step(0.50, true), 0.52);
        assert_eq!(step(0.50, false), 0.48);
    }
    #[test]
    fn stays_between_zero_and_one() {
        assert_eq!(step(0.99, true), 1.0);
        assert_eq!(step(0.01, false), 0.0);
    }
    #[test]
    fn lands_on_whole_percents_without_drifting() {
        assert_eq!(step(0.333, true), 0.35);
        assert_eq!((0..50).fold(0.0, |v, _| step(v, true)), 1.0);
    }
}
