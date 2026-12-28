//! Carries out what the keys ask for. Owns the audio objects.
use crate::audio::Audio;
use crate::flyout::{self, Show};
use crate::keys::{Action, WM_ACTION, WM_LOCKS_UNKNOWN};
use crate::media::{Media, WM_MEDIA};
use crate::taskbar;
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::sync::mpsc;
use std::time::Duration;
use windows::Win32::{
    Foundation::*,
    System::{Com::*, Threading::*},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub const WM_VOLUME_CHANGED: u32 = WM_APP + 10;
pub const WM_DEVICE_CHANGED: u32 = WM_APP + 11;
const WM_SET_VOLUME: u32 = WM_APP + 13; // wparam: percent
const WM_SEEK: u32 = WM_APP + 14; // wparam: milliseconds into the track

static TID: AtomicU32 = AtomicU32::new(0);

/// Another program may turn a lock key into something else: then its state stays the same.
/// `last` is None while unknown.
// ponytail: misses toggles made while an administrator's program has the focus, so the next one
// may show nothing; read the state on key-down too if that ever bothers someone.
fn changed(last: &mut Option<bool>, now: bool) -> bool {
    last.replace(now) != Some(now)
}

fn run(ready: mpsc::Sender<u32>) {
    let mut m = MSG::default();
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE); // creates the queue
    }
    let tid = unsafe { GetCurrentThreadId() };
    let mut audio = Audio::new(tid).ok();
    let mut media = Media::new(tid);
    if let Some(v) = audio.as_ref().and_then(Audio::state) {
        flyout::show(Show::VolumeInfo(v));
    }
    let mut locks = [None; 2]; // Caps Lock, Num Lock
    let _ = ready.send(tid);
    while unsafe { GetMessageW(&mut m, None, 0, 0) }.as_bool() {
        let volume = match m.message {
            WM_ACTION => {
                let Some(action) = Action::from_u8(m.wParam.0 as u8) else { continue };
                match action {
                    Action::VolumeUp => audio.as_mut().and_then(|a| a.step(true)),
                    Action::VolumeDown => audio.as_mut().and_then(|a| a.step(false)),
                    Action::Mute => audio.as_mut().and_then(|a| a.toggle_mute()),
                    Action::CapsLock | Action::NumLock => {
                        let caps = action == Action::CapsLock;
                        let key = if caps { VK_CAPITAL } else { VK_NUMLOCK };
                        let on = unsafe { GetKeyState(key.0 as i32) } & 1 != 0;
                        if changed(&mut locks[!caps as usize], on) {
                            flyout::show(Show::Lock { caps, on });
                        }
                        None
                    }
                    Action::PlayPause | Action::Next | Action::Prev | Action::Stop => {
                        media.command(action);
                        flyout::show(Show::Media);
                        None
                    }
                }
            }
            WM_LOCKS_UNKNOWN => {
                locks = [None; 2];
                None
            }
            WM_SET_VOLUME => audio.as_mut().and_then(|a| a.set(m.wParam.0 as u8)),
            WM_SEEK => {
                media.seek(Duration::from_millis(m.wParam.0 as u64));
                None
            }
            WM_VOLUME_CHANGED => audio.as_mut().and_then(|a| a.changed_outside()),
            WM_MEDIA => {
                media.handle(m.lParam);
                None
            }
            WM_DEVICE_CHANGED => {
                taskbar::device_changed();
                if let Some(a) = audio.as_mut() {
                    a.reopen();
                    if let Some(v) = a.state() {
                        flyout::show(Show::VolumeInfo(v));
                    }
                }
                None
            }
            _ => {
                unsafe { DispatchMessageW(&m) };
                None
            }
        };
        if let Some(v) = volume {
            #[cfg(feature = "latency-log")]
            if m.message == WM_ACTION {
                crate::trace::volume_set((m.wParam.0 >> 32) as u32, m.lParam.0 as i64);
            }
            flyout::show(Show::Volume(v));
        }
    }
}

/// Returns the thread id once its message queue exists.
pub fn start() -> u32 {
    let (ready, wait) = mpsc::channel();
    std::thread::spawn(move || run(ready));
    let tid = wait.recv().unwrap_or(0);
    TID.store(tid, SeqCst);
    tid
}

fn post(message: u32, value: usize) {
    let _ = unsafe { PostThreadMessageW(TID.load(SeqCst), message, WPARAM(value), LPARAM(0)) };
}

pub fn set_volume(percent: u8) {
    post(WM_SET_VOLUME, percent as usize);
}

pub fn seek(to: Duration) {
    post(WM_SEEK, to.as_millis() as usize);
}

#[cfg(test)]
mod tests {
    use super::changed;

    #[test]
    fn a_lock_key_that_changed_nothing_is_not_news() {
        let mut last = None;
        assert!(changed(&mut last, true)); // nothing known yet
        assert!(!changed(&mut last, true));
        assert!(changed(&mut last, false));
    }
}
