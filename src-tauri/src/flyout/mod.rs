//! The flyout: its own thread, a window that never takes focus, and its timing.
mod draw;
mod layout;
mod place;
mod slot;

pub use slot::Show;

use crate::action;
use crate::audio::VolumeState;
use crate::canvas::{Fonts, Gpu};
use crate::keys;
use crate::labels::label;
use crate::media::{MediaState, Timeline};
use crate::mixer::{self, AppVolume};
use crate::settings::{Lang, Place, Settings};
use crate::theme::{self, Theme};
use draw::{Mixer, View};
use layout::{Area, Target};
use place::Rect;
use slot::Slot;
use std::cell::RefCell;
use std::sync::atomic::{AtomicIsize, Ordering::SeqCst};
use std::sync::{Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{LibraryLoader::GetModuleHandleW, Threading::*},
        UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};

const WM_WAKE: u32 = WM_APP + 20;
const WM_APPLY: u32 = WM_APP + 21; // lparam: Box<Settings>
const WM_PREVIEW: u32 = WM_APP + 22; // wparam: 1 on, 0 off
/// In the wparam of mouse messages: the left button is down.
const MK_LBUTTON: usize = 1;
const HIDE_TIMER: usize = 1;
/// Moves the progress bar, once per second, only while it is on screen.
const PROGRESS_TIMER: usize = 2;
const FADE_IN_MS: f32 = 100.0;
const FADE_OUT_MS: f32 = 200.0;

static HWND_: AtomicIsize = AtomicIsize::new(0);
static SLOT: Mutex<Slot> = Mutex::new(Slot::new());

thread_local! {
    static FLYOUT: RefCell<Option<Flyout>> = const { RefCell::new(None) };
}

fn hwnd() -> HWND {
    HWND(HWND_.load(SeqCst) as *mut _)
}
fn slot() -> MutexGuard<'static, Slot> {
    SLOT.lock().unwrap_or_else(|e| e.into_inner())
}

/// From any thread. Only the newest state of each kind is drawn.
pub fn show(show: Show) {
    if slot().store(show) {
        let _ = unsafe { PostMessageW(Some(hwnd()), WM_WAKE, WPARAM(0), LPARAM(0)) };
    }
}

/// Called when the user dropped the flyout: monitor and place.
pub type Moved = Box<dyn Fn(String, Place) + Send>;

/// The open list of programs.
struct Expanded {
    /// None until the first answer: the flyout grows only then, once.
    apps: Option<Vec<AppVolume>>,
    first: usize,
    /// Came while a program's bar was being dragged.
    waiting: Option<Vec<AppVolume>>,
    /// What the mouse wheel moved and is not a whole row yet.
    wheel: i32,
}

struct Flyout {
    hwnd: HWND,
    settings: Settings,
    theme: Theme,
    fonts: Fonts,
    gpu: Option<Gpu>,
    current: Option<Show>,
    /// 0 is hidden, 1 is fully shown.
    alpha: f32,
    /// Where alpha is heading, and since when it moves.
    target: f32,
    ticked: Instant,
    hovered: bool,
    media: Option<MediaState>,
    /// Came while a bar was being dragged. It could change the width of the flyout, and the bar
    /// would move away from under the pointer.
    waiting_media: Option<Option<MediaState>>,
    /// Last volume seen, for the preview.
    volume: VolumeState,
    /// While the settings window is open the flyout stays on screen, with sample media if needed.
    preview: Option<MediaState>,
    /// The button or bar under the pointer.
    over: Option<Target>,
    /// The button the mouse went down on.
    pressed: Option<Target>,
    /// The bar being dragged, and how far along it the pointer is, from 0 to 1.
    slide: Option<(Target, Area, f32)>,
    /// Length of the track when dragging began, to notice another one.
    slide_length: Option<Duration>,
    /// Pointer and window positions when dragging began.
    drag: Option<(POINT, RECT)>,
    mixer: Option<Expanded>,
    moved: Moved,
    scale: f32,
    /// Chosen when the flyout appears, so it does not jump when the focus moves.
    monitor: Monitor,
    /// Pointer position when the flyout appeared.
    pointer: POINT,
}

struct Monitor {
    work: Rect,
    scale: f32,
    /// Device path, stable across restarts.
    id: String,
}

/// The one that holds the foreground window: where the game is.
fn monitor() -> Monitor {
    monitor_info(unsafe { MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY) })
}

fn monitor_at(point: POINT) -> Monitor {
    monitor_info(unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTOPRIMARY) })
}

fn monitor_info(handle: HMONITOR) -> Monitor {
    unsafe {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let _ = GetMonitorInfoW(handle, &mut info as *mut _ as *mut MONITORINFO);
        let r = info.monitorInfo.rcWork;
        let (mut dpi, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        let mut device =
            DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        let name = PCWSTR(info.szDevice.as_ptr());
        let _ = EnumDisplayDevicesW(name, 0, &mut device, EDD_GET_DEVICE_INTERFACE_NAME);
        let end = device.DeviceID.iter().position(|c| *c == 0).unwrap_or(0);
        Monitor {
            work: Rect { l: r.left, t: r.top, r: r.right, b: r.bottom },
            scale: dpi as f32 / 96.0,
            id: String::from_utf16_lossy(&device.DeviceID[..end]),
        }
    }
}

/// Of a mouse message, in pixels from the top left of the flyout.
fn point(l: LPARAM) -> (i32, i32) {
    (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32)
}

fn percent(fraction: f32) -> u8 {
    (fraction * 100.0).round() as u8
}

fn theme_for(settings: &Settings) -> Theme {
    let dark = theme::windows_dark();
    // The accent shade must suit the theme's own background, not the Windows one.
    let dark_theme = Theme::from_settings(settings, dark, [0; 3]).dark;
    Theme::from_settings(settings, dark, theme::windows_accent(dark_theme))
}

/// What the preview shows when nothing is playing.
fn sample(lang: Lang) -> MediaState {
    let duration = Duration::from_secs(225);
    MediaState {
        timeline: Some(Timeline { position: duration / 3, duration, read_at: Instant::now() }),
        title: label(lang, "sample_title").into(),
        artist: label(lang, "sample_artist").into(),
        can_prev: true,
        can_next: true,
        can_seek: true,
        ..Default::default()
    }
}

/// Whether this news brings up the flyout.
fn wanted(show: &Show, s: &Settings, paused: bool, has_media: bool) -> bool {
    match show {
        Show::MediaAsked => has_media,
        _ if paused => false, // Windows shows its own
        Show::Volume(_) => s.show_volume,
        Show::Lock { .. } => s.show_locks,
        Show::Media => s.show_media && has_media,
        Show::NextTrack => s.show_next && has_media,
        Show::MediaInfo(_) | Show::VolumeInfo(_) | Show::MixerInfo(_) => false,
    }
}

impl Flyout {
    fn new(hwnd: HWND, settings: Settings, moved: Moved) -> Result<Self> {
        Ok(Flyout {
            hwnd,
            theme: theme_for(&settings),
            settings,
            fonts: Fonts::new()?,
            gpu: None,
            // The first drawing is the slowest one, so do it now, hidden.
            current: Some(Show::Volume(Default::default())),
            alpha: 0.0,
            target: 0.0,
            ticked: Instant::now(),
            hovered: false,
            media: None,
            waiting_media: None,
            volume: VolumeState { percent: 50, muted: false },
            preview: None,
            over: None,
            pressed: None,
            slide: None,
            slide_length: None,
            drag: None,
            mixer: None,
            moved,
            scale: 1.0,
            monitor: monitor(),
            pointer: POINT::default(),
        })
    }

    fn wake(&mut self) {
        let mut shows = slot().take();
        let mut news = false;
        // The progress bar is not held: another track ends its dragging, below.
        let hold = self.slide.is_some_and(|s| s.0 != Target::Progress);
        if !hold && let Some(media) = self.waiting_media.take() {
            self.media = media;
            news = true;
        }
        shows.retain_mut(|s| {
            if let Show::Volume(v) | Show::VolumeInfo(v) = s {
                self.volume = *v;
                if let Some(Show::Volume(shown)) = &mut self.current {
                    *shown = *v;
                    news = true;
                }
            }
            if let Show::MixerInfo(apps) = s {
                news |= self.take_apps(std::mem::take(apps));
                return false;
            }
            let Show::MediaInfo(info) = s else { return true };
            if hold {
                self.waiting_media = Some(info.take());
                return false;
            }
            self.media = info.take();
            // Another track or none: what is being dragged is no longer there.
            let length = self.media.as_ref().and_then(|m| m.timeline).map(|t| t.duration);
            if matches!(self.slide, Some((Target::Progress, ..))) && length != self.slide_length {
                self.end_slide();
            }
            news = true;
            false
        });
        if news
            && self.current == Some(Show::Media)
            && self.media.is_none()
            && self.preview.is_none()
        {
            self.fade_to(0.0); // the player closed; keep the last picture while fading
            return;
        }
        let wanted = |s: &Show| wanted(s, &self.settings, keys::paused(), self.media.is_some());
        let Some(show) = shows.into_iter().rfind(wanted) else {
            if news {
                self.render(); // nothing happens while hidden
            }
            return;
        };
        {
            // A media key right after a volume key: the media is already there, keep the volume row.
            let asked = show == Show::MediaAsked;
            let show = if show == Show::NextTrack || asked { Show::Media } else { show };
            let keep = show == Show::Media
                && self.settings.show_media
                && matches!(self.current, Some(Show::Volume(_)));
            if !keep {
                self.current = Some(show);
            }
            if !matches!(self.current, Some(Show::Volume(_))) {
                self.collapse(); // the list belongs to the volume row
            }
            if let Some((bar, ..)) = self.slide
                && let Some(view) = self.view()
                && !view.targets(self.theme.layout).iter().any(|t| t.0 == bar)
            {
                self.end_slide(); // that bar is no longer on screen
            }
            if !self.hovered {
                // It may land under a resting pointer.
                let _ = unsafe { GetCursorPos(&mut self.pointer) };
                // Never moves away from under the mouse.
                self.monitor = if asked { monitor_at(self.pointer) } else { monitor() };
            }
            self.render();
            self.fade_to(1.0);
            #[cfg(feature = "latency-log")]
            crate::trace::presented();
            self.restart_timer();
        }
    }

    fn view(&self) -> Option<View<'_>> {
        let any = self.media.as_ref().or(self.preview.as_ref());
        let media = any.filter(|_| self.settings.show_media);
        let over = self.slide.map(|s| s.0).or(self.over);
        let seek = self.slide.filter(|s| s.0 == Target::Progress).map(|s| s.2);
        let mixer = self
            .mixer
            .as_ref()
            .and_then(|m| m.apps.as_ref().map(|apps| Mixer { apps, first: m.first }));
        let with_media = |media, volume| View::Media { media, volume, over, seek, mixer };
        Some(match self.current.as_ref()? {
            Show::Volume(v) => {
                media.map_or(View::Volume { volume: *v, over, mixer }, |m| with_media(m, Some(*v)))
            }
            Show::Lock { caps, on } => View::Lock { caps: *caps, on: *on },
            Show::Media => with_media(any?, None::<VolumeState>),
            _ => return None, // never the current one
        })
    }

    fn target_at(&self, l: LPARAM) -> Option<(Target, Area)> {
        self.find(point(l))
    }

    fn find(&self, at: (i32, i32)) -> Option<(Target, Area)> {
        layout::hit(&self.view()?.targets(self.theme.layout), self.scale, at)
    }

    /// Draws the current state and puts the window in place, still at its current alpha.
    fn render(&mut self) {
        let mut gpu = self.gpu.take();
        let Some(view) = self.view() else {
            self.gpu = gpu;
            return;
        };
        let m = &self.monitor;
        let (w, h) = view.size(self.theme.layout);
        let scale = place::fit(m.work, (w, h), m.scale * self.theme.size as f32 / 100.0);
        let size = ((w * scale).round() as i32, (h * scale).round() as i32);
        let spot = place::monitor_place(&self.settings, &m.id);
        let (x, y) = place::place(m.work, size, &spot);
        let pixels = (size.0 as u32, size.1 as u32);
        for _ in 0..2 {
            if gpu.is_none() {
                gpu = Gpu::new(self.hwnd, pixels).ok();
            }
            let Some(g) = &mut gpu else { return };
            let (fonts, theme, lang) = (&self.fonts, &self.theme, self.settings.lang);
            if draw::draw(g, pixels, scale, fonts, theme, lang, &view).is_ok() {
                break;
            }
            gpu = None; // device lost: build it again, once
        }
        let moving =
            matches!(&view, View::Media { media, .. } if media.playing && media.timeline.is_some());
        self.gpu = gpu;
        self.scale = scale;
        unsafe {
            if moving {
                SetTimer(Some(self.hwnd), PROGRESS_TIMER, 1000, None);
            } else {
                let _ = KillTimer(Some(self.hwnd), PROGRESS_TIMER);
            }
        }
        let held = if self.drag.is_some() { SWP_NOMOVE } else { SET_WINDOW_POS_FLAGS(0) };
        let flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER | held;
        let _ = unsafe { SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, size.0, size.1, flags) };
    }

    fn fade_to(&mut self, target: f32) {
        if self.target != target {
            self.target = target;
            self.ticked = Instant::now();
        }
        if target == 1.0 && !unsafe { IsWindowVisible(self.hwnd) }.as_bool() {
            self.alpha = 0.2; // the first frame must already be visible
            self.set_alpha();
            let _ = unsafe { GetCursorPos(&mut self.pointer) };
            let _ = unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
        }
    }

    fn fading(&self) -> bool {
        self.alpha != self.target
    }

    /// One frame of the fade.
    fn tick(&mut self) {
        let ms = self.ticked.elapsed().as_secs_f32() * 1000.0;
        self.ticked = Instant::now();
        self.alpha = if self.target > self.alpha {
            (self.alpha + ms / FADE_IN_MS).min(1.0)
        } else {
            (self.alpha - ms / FADE_OUT_MS).max(0.0)
        };
        self.set_alpha();
        if self.alpha == 0.0 {
            let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            let _ = unsafe { KillTimer(Some(self.hwnd), PROGRESS_TIMER) };
            #[cfg(feature = "latency-log")]
            crate::trace::write();
            self.current = None;
            self.collapse();
            self.hovered = false;
            self.over = None;
            self.slide = None;
        }
    }

    fn set_alpha(&self) {
        let alpha = (self.alpha * 255.0) as u8;
        let _ = unsafe { SetLayeredWindowAttributes(self.hwnd, COLORREF(0), alpha, LWA_ALPHA) };
    }

    fn restart_timer(&self) {
        unsafe { SetTimer(Some(self.hwnd), HIDE_TIMER, self.settings.time_ms, None) };
    }

    fn timer(&mut self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), HIDE_TIMER) };
        if self.preview.is_some() {
            self.current = Some(Show::Volume(self.volume));
            self.render();
        } else if !self.hovered {
            self.fade_to(0.0);
        }
    }

    fn set_preview(&mut self, on: bool) {
        if on {
            self.preview = Some(sample(self.settings.lang));
            self.current = Some(Show::Volume(self.volume));
            self.monitor = monitor();
            self.render();
            self.fade_to(1.0);
        } else {
            self.preview = None;
            self.render();
            self.restart_timer();
        }
    }

    fn press(&mut self, l: LPARAM) {
        self.enter(); // it may have appeared under a resting pointer
        self.pressed = None;
        let target = self.target_at(l);
        if let Some((
            bar @ (Target::Volume | Target::Progress | Target::AppVolume(_) | Target::Scroll),
            place,
        )) = target
        {
            unsafe { SetCapture(self.hwnd) };
            self.slide_length = self.media.as_ref().and_then(|m| m.timeline).map(|t| t.duration);
            self.slide = Some((bar, place, -1.0));
            self.slide_to(l);
        } else if let Some((button, _)) = target {
            self.pressed = Some(button);
        } else if self.settings.unlocked {
            let (mut at, mut from) = (POINT::default(), RECT::default());
            unsafe {
                let _ = GetCursorPos(&mut at);
                let _ = GetWindowRect(self.hwnd, &mut from);
                SetCapture(self.hwnd);
            }
            self.drag = Some((at, from));
        }
    }

    /// Remembers the place on the monitor where the flyout was dropped.
    fn drop_here(&mut self) {
        let mut r = RECT::default();
        let handle = unsafe {
            let _ = GetWindowRect(self.hwnd, &mut r);
            MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST)
        };
        self.monitor = monitor_info(handle);
        let place = place::to_place(
            self.monitor.work,
            (r.right - r.left, r.bottom - r.top),
            (r.left, r.top),
        );
        self.settings.positions.insert(self.monitor.id.clone(), place);
        (self.moved)(self.monitor.id.clone(), place);
        self.render(); // the monitor may have another scale
    }

    fn hover(&mut self, l: LPARAM) {
        if let Some((at, from)) = self.drag {
            let mut now = POINT::default();
            let _ = unsafe { GetCursorPos(&mut now) };
            let (x, y) = (from.left + now.x - at.x, from.top + now.y - at.y);
            let flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE;
            let _ = unsafe { SetWindowPos(self.hwnd, None, x, y, 0, 0, flags) };
            return;
        }
        if self.slide.is_some() {
            self.slide_to(l);
            return;
        }
        // A flyout that appears under a resting pointer gets a move message too. That is not a hover:
        // it would never hide.
        let mut now = POINT::default();
        let _ = unsafe { GetCursorPos(&mut now) };
        if !self.hovered && now == self.pointer {
            return;
        }
        let over = self.target_at(l).map(|t| t.0);
        if over != self.over {
            self.over = over;
            self.render();
        }
        self.enter();
    }

    /// The volume follows the pointer. A track moves only when the button is let go.
    fn slide_to(&mut self, l: LPARAM) {
        let Some((bar, place, old)) = self.slide else { return };
        let (x, y) = point(l);
        let new = match bar {
            Target::Scroll => place.fraction_down(y, self.scale),
            _ => place.fraction(x, self.scale),
        };
        self.slide = Some((bar, place, new));
        let percent_moved = percent(new) != percent(old) || old < 0.0;
        match bar {
            Target::Progress => self.render(),
            Target::Scroll => {
                if let Some(m) = &mut self.mixer {
                    let first = layout::scroll_to(new, m.apps.as_ref().map_or(0, Vec::len));
                    if first != m.first {
                        m.first = first;
                        self.render();
                    }
                }
            }
            Target::AppVolume(n) if percent_moved => {
                let apps = self.mixer.as_mut().and_then(|m| m.apps.as_mut());
                if let Some(app) = apps.and_then(|a| a.get_mut(n)) {
                    // Shown at once; the list is read again a moment later.
                    app.percent = percent(new);
                    app.muted &= app.percent == 0;
                    mixer::set(&app.id, app.percent);
                    self.render();
                }
            }
            Target::Volume if percent_moved => action::set_volume(percent(new)),
            _ => {}
        }
    }

    /// Leaving is not noticed while a bar is dragged, so ask again: if the pointer is already
    /// outside, Windows answers at once.
    fn end_slide(&mut self) -> Option<(Target, Area, f32)> {
        let slide = self.slide.take()?;
        let _ = unsafe { ReleaseCapture() };
        if let Some(apps) = self.mixer.as_mut().and_then(|m| m.waiting.take()) {
            self.take_apps(apps);
        }
        if self.waiting_media.is_some() {
            let _ = unsafe { PostMessageW(Some(self.hwnd), WM_WAKE, WPARAM(0), LPARAM(0)) };
        }
        self.hovered = false;
        self.enter();
        Some(slide)
    }

    /// The button came up without a message for us, for example on the lock screen.
    fn let_go(&mut self) {
        if self.drag.take().is_some() {
            let _ = unsafe { ReleaseCapture() };
        }
        self.end_slide();
    }

    /// The pointer is on the flyout: it stays until the pointer leaves.
    fn enter(&mut self) {
        if !self.hovered {
            self.hovered = true;
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            let _ = unsafe { TrackMouseEvent(&mut track) };
            self.fade_to(1.0);
        }
    }

    fn leave(&mut self) {
        if self.slide.is_some() {
            return; // still in use
        }
        self.hovered = false;
        self.pressed = None;
        if self.over.take().is_some() {
            self.render();
        }
        self.restart_timer();
    }

    /// A click counts when the button goes down and up on the same place.
    fn release(&mut self, l: LPARAM) {
        if let Some((bar, _, fraction)) = self.end_slide() {
            let timeline = self.media.as_mut().and_then(|m| m.timeline.as_mut());
            if let (Target::Progress, Some(t)) = (bar, timeline) {
                // Shown at once; the player reports the real position a moment later.
                t.position = t.duration.mul_f32(fraction);
                t.read_at = Instant::now();
                action::seek(t.position);
            }
            self.render();
            return;
        }
        if self.drag.take().is_some() {
            let _ = unsafe { ReleaseCapture() };
            self.drop_here();
            return;
        }
        let pressed = self.pressed.take();
        if pressed != self.target_at(l).map(|t| t.0) {
            return;
        }
        match pressed {
            Some(Target::Button(action)) => keys::send(action),
            Some(Target::Expand) if self.mixer.is_some() => {
                self.collapse();
                self.resized();
            }
            Some(Target::Expand) => {
                self.mixer = Some(Expanded { apps: None, first: 0, waiting: None, wheel: 0 });
                mixer::open(self.settings.lang);
            }
            Some(Target::AppMute(n)) => {
                let apps = self.mixer.as_ref().and_then(|m| m.apps.as_ref());
                if let Some(app) = apps.and_then(|a| a.get(n)) {
                    mixer::toggle_mute(&app.id);
                }
            }
            _ => {}
        }
    }

    fn collapse(&mut self) {
        if self.mixer.take().is_some() {
            mixer::close();
            if matches!(self.slide, Some((Target::AppVolume(_) | Target::Scroll, ..))) {
                self.slide = None;
                let _ = unsafe { ReleaseCapture() };
            }
            self.pressed = None;
        }
    }

    /// A new list. True when there is something to draw.
    fn take_apps(&mut self, apps: Vec<AppVolume>) -> bool {
        let Some(m) = &mut self.mixer else { return false }; // closed meanwhile
        if matches!(self.slide, Some((Target::AppVolume(_), ..))) {
            m.waiting = Some(apps); // rows must not move under a dragged bar
            return false;
        }
        m.first = layout::scroll(m.first, apps.len(), 0);
        let same_rows = m
            .apps
            .as_ref()
            .is_some_and(|old| old.iter().map(|a| &a.id).eq(apps.iter().map(|a| &a.id)));
        m.apps = Some(apps);
        if !same_rows {
            self.pressed = None; // another program may be under the pointer now
            self.resized();
        }
        true
    }

    fn wheel(&mut self, delta: i32) {
        let Some(m) = &mut self.mixer else { return };
        if self.slide.is_some() {
            return;
        }
        m.wheel += delta;
        let rows = m.wheel / WHEEL_DELTA as i32;
        m.wheel %= WHEEL_DELTA as i32;
        let first = layout::scroll(m.first, m.apps.as_ref().map_or(0, Vec::len), -rows);
        if first != m.first {
            m.first = first;
            self.pressed = None;
            self.resized();
        }
    }

    /// Draws, then looks again at what is under a pointer that did not move.
    fn resized(&mut self) {
        self.render();
        let mut at = POINT::default();
        let _ = unsafe { GetCursorPos(&mut at) };
        let _ = unsafe { ScreenToClient(self.hwnd, &mut at) };
        let over = self.find((at.x, at.y)).map(|t| t.0);
        if self.hovered && over != self.over {
            self.over = over;
            self.render();
        }
    }

    fn apply(&mut self, settings: Settings) {
        self.settings = settings;
        if self.preview.is_some() {
            self.preview = Some(sample(self.settings.lang));
        }
        self.restyle();
    }

    /// Resolution, taskbar or number of monitors: stay on the same one, inside what is left of it.
    fn screen_changed(&mut self) {
        let handle = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
        self.monitor = monitor_info(handle);
        self.render();
    }

    /// After a change of settings, or of the Windows colors.
    fn restyle(&mut self) {
        self.theme = theme_for(&self.settings);
        let t = self.theme.clone();
        let corner = match t.radius {
            _ if !t.backdrop => DWMWCP_DONOTROUND,
            0 => DWMWCP_DONOTROUND,
            4 => DWMWCP_ROUNDSMALL,
            _ => DWMWCP_ROUND,
        };
        let backdrop = if t.backdrop { DWMSBT_TRANSIENTWINDOW } else { DWMSBT_NONE };
        let set = |what, value: i32| unsafe {
            DwmSetWindowAttribute(self.hwnd, what, &value as *const _ as *const _, 4)
        };
        // Windows 10 refuses the first two. Then the flyout is a plain rectangle in the theme color.
        let _ = set(DWMWA_WINDOW_CORNER_PREFERENCE, corner.0);
        let acrylic = set(DWMWA_SYSTEMBACKDROP_TYPE, backdrop.0).is_ok();
        let _ = set(DWMWA_USE_IMMERSIVE_DARK_MODE, t.dark as i32);
        if t.backdrop && !acrylic {
            self.theme.background[3] = 255;
        }
        let glass = if t.backdrop && acrylic { -1 } else { 0 };
        let margins = MARGINS {
            cxLeftWidth: glass,
            cxRightWidth: glass,
            cyTopHeight: glass,
            cyBottomHeight: glass,
        };
        let _ = unsafe { DwmExtendFrameIntoClientArea(self.hwnd, &margins) };
        self.render();
    }
}

fn with(f: impl FnOnce(&mut Flyout)) {
    FLYOUT.with(|cell| {
        // Some Win32 calls send messages back into the window procedure; those nested ones can wait.
        if let Ok(mut flyout) = cell.try_borrow_mut()
            && let Some(flyout) = flyout.as_mut()
        {
            f(flyout);
        }
    });
}

extern "system" fn wndproc(hwnd: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_WAKE => with(Flyout::wake),
        WM_TIMER if w.0 == PROGRESS_TIMER => with(Flyout::render),
        WM_TIMER => with(Flyout::timer),
        WM_MOUSEMOVE => with(|f| {
            if w.0 & MK_LBUTTON == 0 {
                f.let_go();
            }
            f.hover(l);
        }),
        WM_MOUSELEAVE => with(Flyout::leave),
        WM_LBUTTONDOWN => with(|f| f.press(l)),
        WM_LBUTTONUP => with(|f| f.release(l)),
        WM_APPLY => {
            // SAFETY: `apply` made this box and posted it exactly once.
            let settings = unsafe { Box::from_raw(l.0 as *mut Settings) };
            with(|f| f.apply(*settings));
        }
        WM_MOUSEWHEEL => with(|f| f.wheel((w.0 >> 16) as i16 as i32)),
        // Something else took the mouse.
        WM_CAPTURECHANGED => with(Flyout::let_go),
        WM_PREVIEW => with(|f| f.set_preview(w.0 == 1)),
        WM_DISPLAYCHANGE => with(Flyout::screen_changed),
        WM_SETTINGCHANGE if w.0 == SPI_SETWORKAREA.0 as usize => with(Flyout::screen_changed),
        WM_SETTINGCHANGE | WM_DWMCOLORIZATIONCOLORCHANGED => with(Flyout::restyle),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        // Windows draws acrylic only behind active windows, and this one never is.
        WM_NCACTIVATE => return unsafe { DefWindowProcW(hwnd, m, WPARAM(1), LPARAM(-1)) },
        WM_NCCALCSIZE => {}
        _ => return unsafe { DefWindowProcW(hwnd, m, w, l) },
    }
    LRESULT(0)
}

fn run(settings: Settings, moved: Moved, ready: mpsc::Sender<()>) -> Result<()> {
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let module: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = w!("SnapNotificationFlyout");
        let cursor = LoadCursorW(None, IDC_ARROW)?;
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: module,
            lpszClassName: class,
            hCursor: cursor,
            ..Default::default()
        });
        let ex = WS_EX_TOOLWINDOW
            | WS_EX_TOPMOST
            | WS_EX_NOACTIVATE
            | WS_EX_LAYERED
            | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd =
            CreateWindowExW(ex, class, None, WS_POPUP, 0, 0, 1, 1, None, None, Some(module), None)?;
        let mut flyout = Flyout::new(hwnd, settings, moved)?;
        flyout.restyle();
        flyout.current = None;
        FLYOUT.set(Some(flyout));
        DefWindowProcW(hwnd, WM_NCACTIVATE, WPARAM(1), LPARAM(-1));
        HWND_.store(hwnd.0 as isize, SeqCst);
        let _ = ready.send(());

        let mut m = MSG::default();
        loop {
            let fading = FLYOUT.with_borrow(|f| f.as_ref().is_some_and(Flyout::fading));
            if fading {
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
                with(Flyout::tick);
                if DwmFlush().is_err() {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            } else if GetMessageW(&mut m, None, 0, 0).as_bool() {
                DispatchMessageW(&m);
            } else {
                return Ok(());
            }
        }
    }
}

/// Returns once the window exists and has drawn one hidden frame.
pub fn start(settings: Settings, moved: Moved) {
    let (ready, wait) = mpsc::channel();
    std::thread::spawn(move || run(settings, moved, ready));
    let _ = wait.recv();
}

/// Keeps the flyout on screen while the settings window is open.
pub fn set_preview(on: bool) {
    let _ = unsafe { PostMessageW(Some(hwnd()), WM_PREVIEW, WPARAM(on as usize), LPARAM(0)) };
}

/// Redraws with these settings.
pub fn apply(settings: Settings) {
    let boxed = Box::into_raw(Box::new(settings));
    if unsafe { PostMessageW(Some(hwnd()), WM_APPLY, WPARAM(0), LPARAM(boxed as isize)) }.is_err() {
        // SAFETY: the message was not sent, so the box is still ours.
        drop(unsafe { Box::from_raw(boxed) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::VolumeState;

    #[test]
    fn a_click_on_the_widget_always_opens_the_media() {
        let off = Settings { show_media: false, ..Settings::default() };
        assert!(wanted(&Show::MediaAsked, &off, true, true));
        assert!(!wanted(&Show::MediaAsked, &off, false, false)); // nothing to show
        assert!(!wanted(&Show::Media, &off, false, true));
        assert!(!wanted(&Show::Volume(Default::default()), &Settings::default(), true, true));
    }

    #[test]
    fn the_next_track_has_its_own_switch() {
        let on = Settings { show_next: true, show_media: false, ..Settings::default() };
        assert!(wanted(&Show::NextTrack, &on, false, true));
        assert!(!wanted(&Show::NextTrack, &on, true, true));
        assert!(!wanted(&Show::NextTrack, &on, false, false));
        assert!(!wanted(&Show::NextTrack, &Settings::default(), false, true));
    }

    /// In a window that can never be on screen. The slot belongs to all tests, so only one uses it.
    #[test]
    fn a_dragged_volume_bar_stays_where_it_is() {
        let none = Some(HWND_MESSAGE);
        let name = w!("STATIC");
        let hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                name,
                None,
                WS_POPUP,
                0,
                0,
                1,
                1,
                none,
                None,
                None,
                None,
            )
        };
        let mut f = Flyout::new(hwnd.unwrap(), Settings::default(), Box::new(|_, _| {})).unwrap();
        f.current = Some(Show::Volume(Default::default()));
        let bar = |f: &Flyout| {
            let all = f.view().unwrap().targets(f.theme.layout);
            all.into_iter().find(|t| t.0 == Target::Volume)
        };
        let before = bar(&f).unwrap();
        f.slide = Some((before.0, before.1, 0.5));
        show(Show::MediaInfo(Some(sample(Lang::Pt)))); // a player opens: the flyout would get wider
        f.wake();
        assert_eq!(bar(&f), Some(before));
        assert!(f.end_slide().is_some());
        f.wake();
        assert_ne!(bar(&f), Some(before));

        f.slide = Some((before.0, before.1, 0.5));
        show(Show::Lock { caps: true, on: true });
        f.wake();
        assert!(f.slide.is_none()); // no bar any more
    }

    #[test]
    fn the_sample_speaks_the_chosen_language() {
        assert_eq!(sample(Lang::Pt).title, "Nome da música");
        assert_eq!(sample(Lang::En).title, "Track title");
        assert_eq!(sample(Lang::En).artist, "Artist");
    }

    /// Not a check, a way to look: `SNAP=<settings json> cargo test --lib look -- --ignored`
    #[test]
    #[ignore]
    fn look() {
        let json = std::env::var("SNAP").unwrap_or_default();
        start(crate::settings::parse(&json, crate::settings::Lang::Pt), Box::new(|_, _| {}));
        show(Show::Volume(VolumeState { percent: 46, muted: false }));
        std::thread::sleep(std::time::Duration::from_millis(1500));
        show(Show::Lock { caps: true, on: true });
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let long =
            "A title that is much too long to fit on a single line of any layout of the flyout";
        let timeline = crate::media::Timeline {
            position: std::time::Duration::from_secs(83),
            duration: std::time::Duration::from_secs(225),
            read_at: Instant::now(),
        };
        let mut media = MediaState {
            timeline: Some(timeline),
            title: long.into(),
            artist: "Artist".into(),
            playing: true,
            ..Default::default()
        };
        media.can_next = true;
        show(Show::MediaInfo(Some(media.clone())));
        show(Show::Media);
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let pixels = [40, 90, 200, 255].repeat(64 * 36);
        media.cover =
            Some(std::sync::Arc::new(crate::media::Cover { width: 64, height: 36, pixels }));
        media.title = String::new();
        show(Show::MediaInfo(Some(media)));
        show(Show::Volume(VolumeState { percent: 80, muted: true }));
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
}
