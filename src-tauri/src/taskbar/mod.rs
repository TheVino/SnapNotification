//! The media widget inside the Windows taskbar. It has a thread of its own: a window inside another
//! program's window shares that program's input queue, and nothing else may wait for Explorer.
mod draw;
mod room;
pub mod sound;

use crate::canvas::{Fonts, Gpu};
use crate::flyout::{self, Show};
use crate::media::MediaState;
use crate::settings::Settings;
use crate::theme::{self, Theme};
use draw::Look;
use room::Room;
use serde::Serialize;
use sound::{BANDS, Sound};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::SeqCst};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Com::*, LibraryLoader::GetModuleHandleW, Threading::*},
        UI::{
            Accessibility::*, Controls::*, HiDpi::*, Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
    core::*,
};

/// Media, settings or room changed: look at them again.
const WM_NEWS: u32 = WM_APP + 30;
/// Another playback device.
const WM_DEVICE: u32 = WM_APP + 31;
const FRAME_TIMER: usize = 1;
const FRAME_MS: u32 = 30;
/// While something covers the taskbar: only to notice when it is gone.
const COVERED_MS: u32 = 1000;
const SETTLED_TIMER: usize = 2;
/// After a change of settings Explorer still moves its buttons for a moment.
const SETTLED_MS: u32 = 2000;
/// DIPs between the widget and what is beside it.
const GAP: f32 = 8.0;

/// What the widget thread reads.
struct Shared {
    settings: Option<Settings>,
    media: Option<MediaState>,
    room: Option<Room>,
    /// The last question about the room had no answer.
    failed: bool,
    status: Option<Status>,
    /// The newest widget thread. It waits for the one before it.
    thread: Option<JoinHandle<()>>,
}

/// For the settings page.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Status {
    /// The Windows Widgets button takes the left end.
    pub widgets: bool,
    pub fits: bool,
    /// False: this is not the taskbar of Windows 11, or it does not answer.
    pub readable: bool,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    settings: None,
    media: None,
    room: None,
    failed: false,
    status: None,
    thread: None,
});
static ON_STATUS: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
/// Goes up each time the widget is turned on or off. A thread of an older turn ends.
static TURN: AtomicU32 = AtomicU32::new(0);
/// The hidden window that gets the messages, or 0.
static HOST: AtomicIsize = AtomicIsize::new(0);
static ASKING: AtomicBool = AtomicBool::new(false);
/// Something moved while Explorer was answering.
static STALE: AtomicBool = AtomicBool::new(false);

thread_local! {
    static WIDGET: RefCell<Option<Widget>> = const { RefCell::new(None) };
}

fn shared() -> MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(|e| e.into_inner())
}

fn post(message: u32) {
    let host = HWND(HOST.load(SeqCst) as *mut _);
    if !host.is_invalid() {
        let _ = unsafe { PostMessageW(Some(host), message, WPARAM(0), LPARAM(0)) };
    }
}

/// Turns the widget on or off, or gives it a new look. Does not wait.
pub fn apply(settings: &Settings) {
    let mut s = shared();
    let was = s.settings.as_ref().is_some_and(|s| s.taskbar_media);
    s.settings = Some(settings.clone());
    if was != settings.taskbar_media {
        let turn = TURN.fetch_add(1, SeqCst) + 1;
        s.status = None;
        if settings.taskbar_media {
            let before = s.thread.take();
            s.thread = Some(thread::spawn(move || {
                if let Some(before) = before {
                    let _ = before.join();
                }
                let _ = run(turn);
                HOST.store(0, SeqCst);
            }));
        }
    }
    drop(s);
    post(WM_NEWS);
}

/// From any thread: what is playing now.
pub fn media(state: Option<MediaState>) {
    let mut s = shared();
    let same = |a: &MediaState, b: &MediaState| a.title == b.title && a.artist == b.artist;
    let new_track = match (&s.media, &state) {
        (Some(old), Some(new)) => !same(old, new),
        (old, new) => old.is_some() != new.is_some(),
    };
    s.media = state;
    drop(s);
    post(WM_NEWS);
    if new_track && HOST.load(SeqCst) != 0 {
        ask_room(); // the weather button changes its width now and then, and nothing tells
    }
}

/// From any thread: the sound now comes out somewhere else.
pub fn device_changed() {
    post(WM_DEVICE);
}

/// None: turned off, or not known yet.
pub fn status() -> Option<Status> {
    shared().status
}

/// Once, at startup.
pub fn on_status(f: Box<dyn Fn() + Send + Sync>) {
    let _ = ON_STATUS.set(f);
}

/// Never more than one question at a time, however slow Explorer is.
fn ask_room() {
    STALE.store(true, SeqCst);
    if ASKING.swap(true, SeqCst) {
        return;
    }
    thread::spawn(|| {
        while STALE.swap(false, SeqCst) {
            let room = room::ask().or_else(|_| {
                thread::sleep(Duration::from_secs(1)); // Explorer may be starting
                room::ask()
            });
            {
                let mut s = shared();
                s.failed = room.is_err();
                s.room = room.ok().or(s.room);
            }
            post(WM_NEWS);
        }
        ASKING.store(false, SeqCst);
        if STALE.load(SeqCst) {
            ask_room(); // it moved between the last two lines
        }
    });
}

/// `failed`: Explorer was asked and gave no useful answer.
fn status_of(room: Option<Room>, fits: Option<bool>, failed: bool) -> Option<Status> {
    let widgets = room.is_some_and(|r| r.widgets.is_some_and(|w| w.0 < r.start));
    match fits {
        Some(fits) => Some(Status { widgets, fits, readable: true }),
        None => failed.then_some(Status { widgets, fits: false, readable: false }),
    }
}

struct Widget {
    hwnd: HWND,
    tray: HWND,
    hook: HWINEVENTHOOK,
    gpu: Option<Gpu>,
    fonts: Fonts,
    theme: Theme,
    settings: Settings,
    media: Option<MediaState>,
    room: Option<Room>,
    hover: bool,
    /// The taskbar is on screen, not slid away.
    up: bool,
    /// Pixels per DIP and size in pixels, while the widget is on screen.
    canvas: Option<(f32, (u32, u32))>,
    /// Milliseconds between two looks at the sound, while it matters.
    ticking: Option<u32>,
    levels: [f32; BANDS],
    sound: Option<Sound>,
    /// When the sound was last opened, or tried.
    opened: Option<Instant>,
    /// Something is in front of the taskbar, as of `checked`.
    covered: bool,
    checked: Instant,
}

impl Widget {
    fn new() -> Result<Self> {
        unsafe {
            let tray = FindWindowW(w!("Shell_TrayWnd"), None)?;
            let settings = shared().settings.clone().unwrap_or_default();
            let fonts = Fonts::new()?;
            let module: HINSTANCE = GetModuleHandleW(None)?.into();
            let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE;
            let style = WS_CHILD | WS_CLIPSIBLINGS;
            let name = w!("SnapNotificationTaskbar");
            let parent = Some(tray);
            let hwnd = CreateWindowExW(
                ex,
                name,
                None,
                style,
                0,
                0,
                1,
                1,
                parent,
                None,
                Some(module),
                None,
            )?;
            let mut pid = 0;
            let tid = GetWindowThreadProcessId(tray, Some(&mut pid));
            let (event, flags) = (EVENT_OBJECT_LOCATIONCHANGE, WINEVENT_OUTOFCONTEXT);
            Ok(Widget {
                hwnd,
                tray,
                hook: SetWinEventHook(event, event, None, Some(moved), pid, tid, flags),
                gpu: None,
                fonts,
                theme: look(&settings),
                settings,
                media: None,
                room: None,
                hover: false,
                up: false,
                canvas: None,
                ticking: None,
                levels: [0.0; BANDS],
                sound: None,
                opened: None,
                covered: false,
                checked: Instant::now(),
            })
        }
    }

    fn is_up(&self) -> bool {
        let mut r = RECT::default();
        let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            // This taskbar is always on the main monitor, but hidden it lies almost entirely
            // outside, and the nearest one could then be a monitor below.
            let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
            let _ = GetWindowRect(self.tray, &mut r);
            let _ = GetMonitorInfoW(monitor, &mut m);
        }
        // A hidden taskbar leaves a line of 2 pixels.
        r.bottom.min(m.rcMonitor.bottom) - r.top.max(m.rcMonitor.top) > 8
    }

    fn news(&mut self) {
        {
            let s = shared();
            self.settings = s.settings.clone().unwrap_or_default();
            self.media = s.media.clone();
            self.room = s.room;
        }
        self.theme = look(&self.settings);
        self.up = self.is_up();
        self.render();
    }

    /// The taskbar moved.
    fn slid(&mut self) {
        let up = self.is_up();
        if up != self.up {
            self.up = up;
            self.render();
            if up {
                ask_room();
            }
        }
    }

    /// Pixels per DIP, the size in pixels, and the left edge if there is room.
    fn place(&self) -> Option<(f32, (i32, i32), Option<i32>)> {
        let room = self.room?;
        let scale = unsafe { GetDpiForWindow(self.tray) } as f32 / 96.0;
        let size = [draw::width(self.settings.taskbar_sound), draw::HEIGHT]
            .map(|v| (v * scale).round() as i32);
        let gap = (GAP * scale).round() as i32;
        Some((scale, (size[0], size[1]), room::spot(room.widgets, room.start, size[0], gap)))
    }

    fn render(&mut self) {
        let place = self.place();
        self.tell(place.map(|p| p.2.is_some()));
        self.canvas = None;
        if let (Some(_), Some((scale, size, Some(x)))) = (&self.media, place) {
            if self.up {
                self.canvas = Some((scale, (size.0 as u32, size.1 as u32)));
                let mut bar = RECT::default();
                let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
                unsafe {
                    let _ = GetClientRect(self.tray, &mut bar);
                    let y = (bar.bottom - size.1) / 2;
                    let _ = SetWindowPos(self.hwnd, Some(HWND_TOP), x, y, size.0, size.1, flags);
                }
            }
        } else {
            let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        }
        self.pace();
        self.paint();
    }

    fn paint(&mut self) {
        let (Some(media), Some((scale, size))) = (&self.media, self.canvas) else { return };
        let look = Look {
            fonts: &self.fonts,
            theme: &self.theme,
            lang: self.settings.lang,
            hover: self.hover,
            levels: self.settings.taskbar_sound.then_some(self.levels),
        };
        for _ in 0..2 {
            if self.gpu.is_none() {
                self.gpu = Gpu::new(self.hwnd, size).ok();
            }
            let Some(gpu) = &mut self.gpu else { return };
            if draw::draw(gpu, size, scale, &look, media).is_ok() {
                return;
            }
            self.gpu = None; // device lost: build it again, once
        }
    }

    /// Listens only while the bars can be seen and the player is playing.
    fn pace(&mut self) {
        let playing = self.media.as_ref().is_some_and(|m| m.playing);
        let run = self.settings.taskbar_sound && playing && self.canvas.is_some();
        let ticking = run.then_some(if self.covered { COVERED_MS } else { FRAME_MS });
        if ticking == self.ticking {
            return;
        }
        if self.ticking.is_none() {
            // The taskbar may still be sliding in, so look at it only later.
            (self.covered, self.checked) = (false, Instant::now());
        }
        self.ticking = ticking;
        if ticking != Some(FRAME_MS) {
            self.sound = None;
            if self.levels != [0.0; BANDS] {
                self.levels = [0.0; BANDS];
                self.paint(); // or the last bars would still be there afterwards, in silence
            }
        }
        unsafe {
            match ticking {
                Some(ms) => {
                    SetTimer(Some(self.hwnd), FRAME_TIMER, ms, None);
                }
                None => {
                    self.covered = false;
                    let _ = KillTimer(Some(self.hwnd), FRAME_TIMER);
                }
            }
        }
    }

    /// A game or video in full screen, over a taskbar that does not hide itself.
    fn is_covered(&self) -> bool {
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut r);
            let middle = POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 };
            GetAncestor(WindowFromPoint(middle), GA_ROOT) != self.tray
        }
    }

    fn frame(&mut self) {
        if self.checked.elapsed() >= Duration::from_millis(COVERED_MS as u64 - 50) {
            (self.covered, self.checked) = (self.is_covered(), Instant::now());
            self.pace();
        }
        if self.ticking != Some(FRAME_MS) {
            return;
        }
        let second = Duration::from_secs(1);
        if self.sound.is_none() && self.opened.is_none_or(|o| o.elapsed() >= second) {
            self.opened = Some(Instant::now());
            self.sound = Sound::open().ok();
        }
        let heard = match self.sound.as_mut().map(Sound::read) {
            Some(Ok(heard)) => heard,
            Some(Err(_)) => {
                self.sound = None; // the device is gone
                None
            }
            None => None,
        };
        let levels = sound::fall(self.levels, heard.unwrap_or_default());
        if levels != self.levels {
            self.levels = levels;
            self.paint();
        }
    }

    fn device_changed(&mut self) {
        (self.sound, self.opened) = (None, None);
    }

    fn tell(&self, fits: Option<bool>) {
        let mut s = shared();
        let status = status_of(self.room, fits, s.failed);
        // Turned off meanwhile: the page already knows.
        if s.status != status && s.settings.as_ref().is_some_and(|s| s.taskbar_media) {
            s.status = status;
            drop(s);
            if let Some(f) = ON_STATUS.get() {
                f();
            }
        }
    }

    fn hover(&mut self, on: bool) {
        if self.hover == on {
            return;
        }
        self.hover = on;
        if on {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            let _ = unsafe { TrackMouseEvent(&mut track) };
            ask_room(); // on a taskbar that never hides, little else asks
        }
        self.render();
    }
}

impl Drop for Widget {
    fn drop(&mut self) {
        let _ = unsafe { UnhookWinEvent(self.hook) };
    }
}

/// The taskbar has its own light or dark mode. Only the accent comes from the settings.
fn look(settings: &Settings) -> Theme {
    let dark = theme::windows_dark();
    let plain = Settings { theme: "system".into(), accent: settings.accent, ..Default::default() };
    Theme::from_settings(&plain, dark, theme::windows_accent(dark))
}

fn with(f: impl FnOnce(&mut Widget)) {
    WIDGET.with(|cell| {
        // Some Win32 calls send messages back into the window procedure; those nested ones can wait.
        if let Ok(mut widget) = cell.try_borrow_mut()
            && let Some(widget) = widget.as_mut()
        {
            f(widget);
        }
    });
}

/// Something in the taskbar's thread moved.
extern "system" fn moved(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if object != OBJID_WINDOW.0 {
        return;
    }
    with(|w| {
        if hwnd == w.tray {
            w.slid();
        } else if hwnd != w.hwnd && w.up {
            // The old window behind the centered icons still follows them.
            let mut name = [0; 16];
            let length = unsafe { GetClassNameW(hwnd, &mut name) } as usize;
            if String::from_utf16_lossy(&name[..length]) == "ReBarWindow32" {
                ask_room();
            }
        }
    });
}

extern "system" fn widget_proc(hwnd: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_TIMER => with(Widget::frame),
        WM_MOUSEMOVE => with(|w| w.hover(true)),
        WM_MOUSELEAVE => with(|w| w.hover(false)),
        WM_LBUTTONUP => flyout::show(Show::MediaAsked),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        _ => return unsafe { DefWindowProcW(hwnd, m, w, l) },
    }
    LRESULT(0)
}

/// The drawing first, then its window. That one is already gone if Explorer ended.
fn detach() {
    let hwnd = WIDGET.with_borrow(|w| w.as_ref().map(|w| w.hwnd));
    WIDGET.set(None);
    if let Some(hwnd) = hwnd {
        let _ = unsafe { DestroyWindow(hwnd) };
    }
}

/// Into the current taskbar. Without one, Explorer says when it is back.
fn attach() {
    detach();
    if let Ok(widget) = Widget::new() {
        WIDGET.set(Some(widget));
        with(Widget::news);
        ask_room();
    }
}

extern "system" fn host_proc(hwnd: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    thread_local!(static CREATED: u32 = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    match m {
        WM_NEWS => with(Widget::news),
        WM_DEVICE => with(Widget::device_changed),
        WM_SETTINGCHANGE | WM_DWMCOLORIZATIONCOLORCHANGED | WM_DISPLAYCHANGE => {
            with(Widget::news);
            ask_room();
            unsafe { SetTimer(Some(hwnd), SETTLED_TIMER, SETTLED_MS, None) };
        }
        WM_TIMER => {
            let _ = unsafe { KillTimer(Some(hwnd), SETTLED_TIMER) };
            ask_room();
        }
        _ if m == CREATED.with(|c| *c) => attach(),
        _ => return unsafe { DefWindowProcW(hwnd, m, w, l) },
    }
    LRESULT(0)
}

fn run(turn: u32) -> Result<()> {
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let module: HINSTANCE = GetModuleHandleW(None)?.into();
        let cursor = LoadCursorW(None, IDC_ARROW)?;
        let host_name = w!("SnapNotificationTaskbarHost");
        // From the second time on they are already registered.
        for (name, proc) in [
            (
                w!("SnapNotificationTaskbar"),
                widget_proc as unsafe extern "system" fn(_, _, _, _) -> _,
            ),
            (host_name, host_proc),
        ] {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: module,
                lpszClassName: name,
                hCursor: cursor,
                ..Default::default()
            });
        }
        // Not a message-only window: those do not hear of a new taskbar.
        let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let host = CreateWindowExW(
            ex,
            host_name,
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(module),
            None,
        )?;
        HOST.store(host.0 as isize, SeqCst);
        attach();
        let mut m = MSG::default();
        while TURN.load(SeqCst) == turn && GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
        detach();
        DestroyWindow(host)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many widgets of this process are in the taskbar.
    fn widgets() -> usize {
        let (mut found, mut last) = (0, None);
        unsafe {
            let tray = FindWindowW(w!("Shell_TrayWnd"), None).unwrap();
            let name = w!("SnapNotificationTaskbar");
            while let Ok(next) = FindWindowExW(Some(tray), last, name, None) {
                let mut pid = 0;
                GetWindowThreadProcessId(next, Some(&mut pid));
                found += (pid == GetCurrentProcessId()) as usize;
                last = Some(next);
            }
        }
        found
    }

    #[test]
    fn a_taskbar_that_cannot_be_read_is_reported() {
        let room = Room { widgets: Some((6, 158)), start: 882 };
        let good = Some(Status { widgets: true, fits: true, readable: true });
        let bad = Some(Status { widgets: false, fits: false, readable: false });
        assert_eq!(status_of(None, None, false), None); // not known yet
        assert_eq!(status_of(None, None, true), bad);
        assert_eq!(status_of(Some(room), Some(true), false), good);
        assert_eq!(status_of(Some(room), Some(true), true), good); // the last answer still serves
    }

    /// These two send messages only to their own windows, but in the real taskbar.
    #[test]
    #[ignore]
    fn a_second_taskbar_message_leaves_one_widget() {
        apply(&Settings { taskbar_media: true, ..Settings::default() });
        thread::sleep(Duration::from_secs(1));
        post(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
        thread::sleep(Duration::from_secs(1));
        let found = widgets();
        apply(&Settings::default());
        thread::sleep(Duration::from_millis(500));
        assert_eq!((found, widgets()), (1, 0));
    }

    #[test]
    #[ignore]
    fn the_pointer_on_the_widget_checks_the_place_again() {
        apply(&Settings { taskbar_media: true, ..Settings::default() });
        thread::sleep(Duration::from_secs(1));
        let right = shared().room;
        shared().room = Some(Room { widgets: None, start: 5000 }); // out of date
        unsafe {
            let tray = FindWindowW(w!("Shell_TrayWnd"), None).unwrap();
            let mut hwnd = None;
            while let Ok(next) =
                FindWindowExW(Some(tray), hwnd, w!("SnapNotificationTaskbar"), None)
            {
                let mut pid = 0;
                GetWindowThreadProcessId(next, Some(&mut pid));
                hwnd = Some(next);
                if pid == GetCurrentProcessId() {
                    let _ = PostMessageW(hwnd, WM_MOUSEMOVE, WPARAM(0), LPARAM(0));
                }
            }
        }
        thread::sleep(Duration::from_secs(1));
        let now = shared().room;
        apply(&Settings::default());
        thread::sleep(Duration::from_millis(500));
        assert_eq!(now, right);
    }

    /// Needs a real taskbar: `cargo test --lib turning -- --ignored`
    #[test]
    #[ignore]
    fn turning_it_on_and_off_quickly_leaves_one_or_none() {
        let on = Settings { taskbar_media: true, ..Settings::default() };
        let off = Settings::default();
        for _ in 0..10 {
            apply(&on);
            apply(&off);
        }
        apply(&on);
        thread::sleep(Duration::from_secs(2));
        assert_eq!(widgets(), 1);
        assert!(status().is_some());
        apply(&off);
        thread::sleep(Duration::from_millis(500));
        assert_eq!(widgets(), 0);
        assert_eq!((status(), HOST.load(SeqCst)), (None, 0));
    }
}
