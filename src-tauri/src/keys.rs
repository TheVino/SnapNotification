//! Takes the volume and media keys with a low-level keyboard hook.
//! Every key press on the PC waits for the hook callback, so it only decides and posts a message:
//! no COM, disk, locks or heap allocation in there.
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::sync::mpsc;
use windows::Win32::{
    Foundation::*,
    System::{
        LibraryLoader::GetModuleHandleW, Performance::QueryPerformanceCounter,
        SystemInformation::GetTickCount, Threading::*,
    },
    UI::{
        Input::{KeyboardAndMouse::*, *},
        WindowsAndMessaging::*,
    },
};
use windows::core::{Result, w};

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    VolumeUp,
    VolumeDown,
    Mute,
    PlayPause,
    Next,
    Prev,
    Stop,
    CapsLock,
    NumLock,
}

impl Action {
    pub fn from_u8(n: u8) -> Option<Self> {
        use Action::*;
        [VolumeUp, VolumeDown, Mute, PlayPause, Next, Prev, Stop, CapsLock, NumLock]
            .into_iter()
            .find(|a| *a as u8 == n)
    }
}

/// What can be controlled right now. Without it, the key belongs to Windows.
#[derive(Clone, Copy)]
pub struct Flags {
    pub audio: bool,
    pub session: bool,
}

#[derive(Debug, PartialEq)]
pub struct Decision {
    pub swallow: bool,
    pub action: Option<Action>,
}

/// `down_was_swallowed`: on key-down, that the key is being held and this is Windows repeating it.
pub fn decide(vk: u16, down: bool, down_was_swallowed: bool, flags: Flags) -> Decision {
    let (action, available) = match VIRTUAL_KEY(vk) {
        VK_VOLUME_UP => (Action::VolumeUp, flags.audio),
        VK_VOLUME_DOWN => (Action::VolumeDown, flags.audio),
        VK_VOLUME_MUTE => (Action::Mute, flags.audio),
        VK_MEDIA_PLAY_PAUSE => (Action::PlayPause, flags.session),
        VK_MEDIA_NEXT_TRACK => (Action::Next, flags.session),
        VK_MEDIA_PREV_TRACK => (Action::Prev, flags.session),
        VK_MEDIA_STOP => (Action::Stop, flags.session),
        VK_CAPITAL => {
            return Decision { swallow: false, action: (!down).then_some(Action::CapsLock) };
        }
        VK_NUMLOCK => {
            return Decision { swallow: false, action: (!down).then_some(Action::NumLock) };
        }
        _ => return Decision { swallow: false, action: None },
    };
    if down && down_was_swallowed && !matches!(action, Action::VolumeUp | Action::VolumeDown) {
        // Holding mute must not toggle it again and again, nor holding next skip many tracks.
        Decision { swallow: true, action: None }
    } else if down {
        let available = available || down_was_swallowed;
        Decision { swallow: available, action: available.then_some(action) }
    } else {
        // Windows must see both halves of a key press or neither.
        Decision { swallow: down_was_swallowed, action: None }
    }
}

/// Windows repeats a held key at most one second after the event before it. Later than that, the
/// release was lost (for example on the lock screen) and this is a new press.
fn repeats(time: u32, last_hook_time: u32) -> bool {
    time.wrapping_sub(last_hook_time) < 1100
}

/// Raw input reports a key only after the hook has seen it, and never one the hook swallowed.
/// So a raw key newer than the hook's last event means Windows removed the hook.
pub fn hook_lost(raw_time: u32, last_hook_time: u32) -> bool {
    raw_time.wrapping_sub(last_hook_time) as i32 > 100
}

/// To the action thread. wparam: action in the low 8 bits, ms from key event to hook in the high 32.
/// lparam: QPC at hook entry.
pub const WM_ACTION: u32 = WM_APP + 1;
/// To the action thread: lock keys may have changed while the hook was away.
pub const WM_LOCKS_UNKNOWN: u32 = WM_APP + 4;
const WM_PAUSE: u32 = WM_APP + 2;
#[cfg(any(debug_assertions, feature = "latency-log"))]
const WM_DROP: u32 = WM_APP + 3;

pub static HAS_AUDIO: AtomicBool = AtomicBool::new(false);
pub static HAS_SESSION: AtomicBool = AtomicBool::new(false);
static PAUSED: AtomicBool = AtomicBool::new(false);
static KEY_TID: AtomicU32 = AtomicU32::new(0);
static ACTION_TID: AtomicU32 = AtomicU32::new(0);
static LAST_HOOK_TIME: AtomicU32 = AtomicU32::new(0);
/// One bit per volume and media key whose key-down was swallowed.
static SWALLOWED: AtomicU32 = AtomicU32::new(0);

pub fn qpc() -> i64 {
    let mut now = 0;
    let _ = unsafe { QueryPerformanceCounter(&mut now) };
    now
}

/// Mute (0xAD) to play/pause (0xB3) are consecutive codes. Other keys have no bit.
fn bit(vk: u16) -> u32 {
    if (VK_VOLUME_MUTE.0..=VK_MEDIA_PLAY_PAUSE.0).contains(&vk) {
        1 << (vk - VK_VOLUME_MUTE.0)
    } else {
        0
    }
}

extern "system" fn hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let entered = qpc();
        // SAFETY: for HC_ACTION, Windows passes a valid KBDLLHOOKSTRUCT.
        let key = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
        let last = LAST_HOOK_TIME.swap(key.time, SeqCst);
        let (vk, down) = (key.vkCode as u16, !key.flags.contains(LLKHF_UP));
        let flags = Flags { audio: HAS_AUDIO.load(SeqCst), session: HAS_SESSION.load(SeqCst) };
        let was_swallowed =
            SWALLOWED.load(SeqCst) & bit(vk) != 0 && (!down || repeats(key.time, last));
        let d = decide(vk, down, was_swallowed, flags);
        if down && d.swallow {
            SWALLOWED.fetch_or(bit(vk), SeqCst);
        } else {
            SWALLOWED.fetch_and(!bit(vk), SeqCst);
        }
        if let Some(action) = d.action {
            let delay = unsafe { GetTickCount() }.wrapping_sub(key.time) as usize;
            let packed = WPARAM(action as usize | delay << 32);
            let _ = unsafe {
                PostThreadMessageW(
                    ACTION_TID.load(SeqCst),
                    WM_ACTION,
                    packed,
                    LPARAM(entered as isize),
                )
            };
        }
        if d.swallow {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

struct Hook {
    handle: Option<HHOOK>,
    sink: HWND,
}

impl Hook {
    fn remove(&mut self) {
        if let Some(h) = self.handle.take() {
            let _ = unsafe { UnhookWindowsHookEx(h) }; // fails when Windows removed it first
        }
    }
    /// If this fails, the next raw key tries again.
    fn install(&mut self) {
        self.remove();
        SWALLOWED.store(0, SeqCst);
        unsafe {
            LAST_HOOK_TIME.store(GetTickCount(), SeqCst);
            let action_tid = ACTION_TID.load(SeqCst);
            let _ = PostThreadMessageW(action_tid, WM_LOCKS_UNKNOWN, WPARAM(0), LPARAM(0));
            let module = GetModuleHandleW(None).ok().map(HINSTANCE::from);
            self.handle = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), module, 0).ok();
        }
    }
    fn watch(&self, on: bool) -> Result<()> {
        let device = RAWINPUTDEVICE {
            usUsagePage: 1, // generic desktop
            usUsage: 6,     // keyboard
            dwFlags: if on { RIDEV_INPUTSINK } else { RIDEV_REMOVE },
            hwndTarget: if on { self.sink } else { HWND::default() },
        };
        unsafe { RegisterRawInputDevices(&[device], size_of::<RAWINPUTDEVICE>() as u32) }
    }
}

fn run(ready: mpsc::Sender<()>) -> Result<()> {
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let none = WINDOW_EX_STYLE(0);
        let parent = Some(HWND_MESSAGE);
        let sink = CreateWindowExW(
            none,
            w!("STATIC"),
            None,
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            parent,
            None,
            None,
            None,
        )?;
        let mut hook = Hook { handle: None, sink };
        hook.install();
        hook.watch(true)?;
        KEY_TID.store(GetCurrentThreadId(), SeqCst);
        let _ = ready.send(());
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            match m.message {
                WM_INPUT if hook_lost(m.time, LAST_HOOK_TIME.load(SeqCst)) => hook.install(),
                WM_PAUSE if m.wParam.0 == 1 => {
                    hook.remove();
                    let _ = hook.watch(false);
                }
                WM_PAUSE => {
                    hook.install();
                    let _ = hook.watch(true);
                }
                #[cfg(any(debug_assertions, feature = "latency-log"))]
                WM_DROP => hook.remove(),
                _ => {}
            }
            DispatchMessageW(&m); // also frees the raw input data
        }
    }
    Ok(())
}

/// Same as pressing the key, for the flyout's buttons.
pub fn send(action: Action) {
    let packed = WPARAM(action as usize);
    let _ = unsafe {
        PostThreadMessageW(ACTION_TID.load(SeqCst), WM_ACTION, packed, LPARAM(qpc() as isize))
    };
}

/// Returns once the hook is in place.
pub fn start(action_tid: u32) {
    ACTION_TID.store(action_tid, SeqCst);
    let (ready, wait) = mpsc::channel();
    std::thread::spawn(move || run(ready));
    let _ = wait.recv();
}

fn tell(message: u32, value: usize) {
    let _ = unsafe { PostThreadMessageW(KEY_TID.load(SeqCst), message, WPARAM(value), LPARAM(0)) };
}

/// While paused every key belongs to Windows.
pub fn set_paused(paused: bool) {
    PAUSED.store(paused, SeqCst);
    tell(WM_PAUSE, paused as usize);
}

pub fn paused() -> bool {
    PAUSED.load(SeqCst)
}

/// Pretends Windows removed the hook, to test the recovery.
#[cfg(any(debug_assertions, feature = "latency-log"))]
pub fn drop_hook() {
    tell(WM_DROP, 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Flags = Flags { audio: true, session: true };
    const NONE: Flags = Flags { audio: false, session: false };
    const VOLUME: [(VIRTUAL_KEY, Action); 3] = [
        (VK_VOLUME_UP, Action::VolumeUp),
        (VK_VOLUME_DOWN, Action::VolumeDown),
        (VK_VOLUME_MUTE, Action::Mute),
    ];
    const MEDIA: [(VIRTUAL_KEY, Action); 4] = [
        (VK_MEDIA_PLAY_PAUSE, Action::PlayPause),
        (VK_MEDIA_NEXT_TRACK, Action::Next),
        (VK_MEDIA_PREV_TRACK, Action::Prev),
        (VK_MEDIA_STOP, Action::Stop),
    ];

    fn down(vk: VIRTUAL_KEY, flags: Flags) -> Decision {
        decide(vk.0, true, false, flags)
    }
    fn swallowed(action: Action) -> Decision {
        Decision { swallow: true, action: Some(action) }
    }
    const PASSED: Decision = Decision { swallow: false, action: None };

    #[test]
    fn volume_keys_need_an_audio_device() {
        for (vk, action) in VOLUME {
            assert_eq!(down(vk, Flags { audio: true, session: false }), swallowed(action));
            assert_eq!(down(vk, Flags { audio: false, session: true }), PASSED);
        }
    }

    #[test]
    fn media_keys_need_a_session() {
        for (vk, action) in MEDIA {
            assert_eq!(down(vk, Flags { audio: false, session: true }), swallowed(action));
            assert_eq!(down(vk, Flags { audio: true, session: false }), PASSED);
        }
    }

    #[test]
    fn key_up_follows_its_key_down_whatever_changed_since() {
        for vk in VOLUME.iter().chain(&MEDIA).map(|k| k.0.0) {
            for flags in [ALL, NONE] {
                assert_eq!(
                    decide(vk, false, true, flags),
                    Decision { swallow: true, action: None }
                );
                assert_eq!(decide(vk, false, false, flags), PASSED);
            }
        }
    }

    #[test]
    fn lock_keys_are_watched_on_release_never_taken() {
        for (vk, action) in [(VK_CAPITAL, Action::CapsLock), (VK_NUMLOCK, Action::NumLock)] {
            assert_eq!(down(vk, ALL), PASSED);
            assert_eq!(
                decide(vk.0, false, false, ALL),
                Decision { swallow: false, action: Some(action) }
            );
        }
    }

    #[test]
    fn a_held_key_repeats_only_the_volume() {
        for (vk, action) in VOLUME.iter().chain(&MEDIA) {
            let steps = matches!(action, Action::VolumeUp | Action::VolumeDown);
            for flags in [ALL, Flags { audio: true, session: false }] {
                let held = decide(vk.0, true, true, flags);
                let expected = steps.then_some(*action);
                assert_eq!(held, Decision { swallow: true, action: expected }, "{action:?}");
            }
        }
    }

    #[test]
    fn a_press_long_after_a_lost_release_is_a_new_one() {
        assert!(repeats(1500, 1000)); // the longest delay before Windows repeats is one second
        assert!(!repeats(9000, 1000));
        assert!(repeats(10, 4_294_967_290)); // the tick count wrapped
    }

    #[test]
    fn other_keys_pass() {
        assert_eq!(down(VK_A, ALL), PASSED);
        assert_eq!(decide(VK_A.0, false, false, ALL), PASSED);
    }

    #[test]
    fn action_survives_a_message() {
        for (_, action) in VOLUME.iter().chain(&MEDIA) {
            assert_eq!(Action::from_u8(*action as u8), Some(*action));
        }
        assert_eq!(Action::from_u8(200), None);
    }

    #[test]
    fn a_raw_key_well_after_the_last_hook_event_means_the_hook_is_gone() {
        assert!(!hook_lost(1000, 1000));
        assert!(!hook_lost(1000, 1050));
        assert!(hook_lost(1200, 1000));
        assert!(!hook_lost(10, 4_294_967_290)); // the tick count wrapped
    }
}
