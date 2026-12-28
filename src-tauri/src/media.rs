//! The current media session (what Windows shows as "now playing").
//! Every slow call finishes on a Windows pool thread and posts its result, so a stuck player
//! cannot hold back a volume key.
use crate::flyout::{self, Show};
use crate::keys::{Action, HAS_SESSION};
use crate::taskbar;
use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;
use std::time::{Duration, Instant};
use windows::{
    Foundation::TypedEventHandler,
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionMediaProperties as Properties,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    },
    Storage::Streams::{DataReader, IRandomAccessStreamWithContentType},
    Win32::{
        Foundation::*,
        Graphics::Imaging::*,
        System::{Com::*, SystemInformation::GetSystemTimeAsFileTime},
        UI::WindowsAndMessaging::{PostThreadMessageW, WM_APP},
    },
    core::*,
};

pub const WM_MEDIA: u32 = WM_APP + 12; // lparam: Box<Event>

/// Premultiplied BGRA pixels.
#[derive(Debug, PartialEq)]
pub struct Cover {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// How far the track is, as of `read_at`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timeline {
    pub position: Duration,
    pub duration: Duration,
    pub read_at: Instant,
}

impl Timeline {
    // ponytail: assumes normal speed; at 2x the bar lags until the player reports again.
    pub fn position(&self, playing: bool, now: Instant) -> Duration {
        let moved =
            if playing { now.saturating_duration_since(self.read_at) } else { Duration::ZERO };
        (self.position + moved).min(self.duration)
    }
}

/// From what the player reported, in WinRT's 100 ns units. Players only report now and then, so the
/// time since `updated` counts too. None when the length is unknown, as in live streams.
fn timeline(
    start: i64,
    end: i64,
    position: i64,
    updated: i64,
    now: i64,
    playing: bool,
) -> Option<Timeline> {
    let length = end.checked_sub(start).filter(|l| *l > 0)?;
    let since = if playing && updated > 0 { now.saturating_sub(updated).max(0) } else { 0 };
    let position = position.saturating_sub(start).max(0).saturating_add(since).min(length);
    let time = |n: i64| Duration::from_nanos((n as u64).saturating_mul(100));
    Some(Timeline { position: time(position), duration: time(length), read_at: Instant::now() })
}

/// The place `to` into a track, in WinRT's units. Tracks need not start at zero.
fn seek_ticks(start: i64, end: i64, to: Duration) -> i64 {
    let to = i64::try_from(to.as_nanos() / 100).unwrap_or(i64::MAX);
    start.saturating_add(to).min(end.max(start))
}

/// 1:23, or 1:02:03 from one hour on.
pub fn clock(time: Duration) -> String {
    let s = time.as_secs();
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaState {
    pub timeline: Option<Timeline>,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub can_prev: bool,
    pub can_next: bool,
    pub can_seek: bool,
    pub cover: Option<Arc<Cover>>,
}

/// Tells a track that started by itself from one that was chosen: the one before it had reached
/// its end. Players often report the new length before the new title, so the end is remembered.
#[derive(Default)]
struct Turn {
    /// When the current track was last seen near its end.
    ended: Option<Instant>,
    /// A new track came after such an end, and nobody was told yet.
    next: Option<Instant>,
}

impl Turn {
    /// Wide enough for players that fade one track into the next.
    const NEAR: Duration = Duration::from_secs(15);

    fn before_update(&mut self, old: &MediaState, now: Instant) {
        if let Some(t) = old.timeline
            && t.duration.saturating_sub(t.position(old.playing, now)) <= Self::NEAR
        {
            self.ended = Some(now);
        }
    }

    fn new_text(&mut self, had_title: bool, now: Instant) {
        let fresh = |at: &Instant| now.saturating_duration_since(*at) <= Self::NEAR;
        if self.ended.take().filter(fresh).is_some() && had_title {
            self.next = Some(now);
        }
    }

    /// True once per track, as soon as it plays.
    fn due(&mut self, playing: bool, now: Instant) -> bool {
        self.next = self.next.filter(|at| now.saturating_duration_since(*at) <= Self::NEAR);
        playing && self.next.take().is_some()
    }
}

pub enum Event {
    Ready(Manager),
    /// The Windows service did not answer.
    NoManager,
    /// It stopped answering, or it is time to ask again.
    Lost,
    SessionChanged,
    PropertiesChanged,
    PlaybackChanged,
    /// The number tells answers for an older session or track from current ones.
    Text(u32, String, String),
    Cover(u32, Option<Cover>),
}

#[derive(Clone, Copy)]
struct Post(u32);
impl Post {
    fn send(self, event: Event) {
        let boxed = Box::into_raw(Box::new(event));
        let sent =
            unsafe { PostThreadMessageW(self.0, WM_MEDIA, WPARAM(0), LPARAM(boxed as isize)) };
        if sent.is_err() {
            // SAFETY: the message was not sent, so the box is still ours.
            drop(unsafe { Box::from_raw(boxed) });
        }
    }
}

pub struct Media {
    post: Post,
    /// With the token of its CurrentSessionChanged.
    manager: Option<(Manager, i64)>,
    /// Requests in a row that got no manager.
    failures: u32,
    session: Option<(Session, [i64; 3])>,
    request: u32,
    state: MediaState,
    turn: Turn,
}

impl Media {
    /// `tid`: the thread that gets WM_MEDIA and calls `handle`.
    pub fn new(tid: u32) -> Self {
        let media = Media {
            post: Post(tid),
            manager: None,
            failures: 0,
            session: None,
            request: 0,
            state: MediaState::default(),
            turn: Turn::default(),
        };
        media.ask_manager();
        media
    }

    fn ask_manager(&self) {
        let post = self.post;
        let asked = Manager::RequestAsync().and_then(|asked| {
            asked.when(move |r| post.send(r.map_or(Event::NoManager, Event::Ready)))
        });
        if asked.is_err() {
            post.send(Event::NoManager);
        }
    }

    /// Until there is a session again, the media keys belong to Windows.
    fn lost(&mut self) {
        self.forget_manager();
        self.follow_session();
        self.ask_manager();
    }

    fn forget_manager(&mut self) {
        if let Some((old, changed)) = self.manager.take() {
            let _ = old.RemoveCurrentSessionChanged(changed);
        }
    }

    /// `message` is the lparam of a WM_MEDIA message, used once.
    pub fn handle(&mut self, message: LPARAM) {
        // SAFETY: only Post::send sends WM_MEDIA, always with a boxed Event.
        match *unsafe { Box::from_raw(message.0 as *mut Event) } {
            Event::Ready(manager) => {
                let post = self.post;
                let changed = TypedEventHandler::new(move |_, _| {
                    post.send(Event::SessionChanged);
                    Ok(())
                });
                self.forget_manager();
                let token = manager.CurrentSessionChanged(&changed).unwrap_or(0);
                self.manager = Some((manager, token));
                self.failures = 0;
                self.follow_session();
            }
            Event::Lost => self.lost(),
            // Right after logon the service may not be up yet. Gives up after about a minute.
            Event::NoManager if self.failures < 5 => {
                self.failures += 1;
                let (post, wait) = (self.post, Duration::from_secs(4 * self.failures as u64));
                std::thread::spawn(move || {
                    std::thread::sleep(wait);
                    post.send(Event::Lost);
                });
            }
            Event::NoManager => {}
            Event::SessionChanged => self.follow_session(),
            Event::PropertiesChanged => self.ask_properties(),
            Event::PlaybackChanged => {
                self.read_playback();
                self.publish();
            }
            Event::Text(request, title, artist) if request == self.request => {
                if title != self.state.title || artist != self.state.artist {
                    self.state.cover = None; // the new one is on its way
                    let now = Instant::now();
                    self.turn.before_update(&self.state, now);
                    self.turn.new_text(!self.state.title.is_empty(), now);
                    self.state.timeline = None; // or the old end would count for the next track
                }
                self.read_playback(); // the length is the new track's
                self.state.title = title;
                self.state.artist = artist;
                self.publish();
            }
            Event::Cover(request, cover) if request == self.request => {
                self.state.cover = cover.map(Arc::new);
                self.publish();
            }
            Event::Text(..) | Event::Cover(..) => {}
        }
    }

    fn follow_session(&mut self) {
        if let Some((old, [properties, playback, timeline])) = self.session.take() {
            let _ = old.RemoveMediaPropertiesChanged(properties);
            let _ = old.RemovePlaybackInfoChanged(playback);
            let _ = old.RemoveTimelinePropertiesChanged(timeline);
        }
        self.state = MediaState::default();
        self.turn = Turn::default();
        self.request += 1;
        let session = self.manager.as_ref().and_then(|(m, _)| m.GetCurrentSession().ok());
        HAS_SESSION.store(session.is_some(), SeqCst);
        if let Some(session) = session {
            let post = self.post;
            let properties =
                session.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                    post.send(Event::PropertiesChanged);
                    Ok(())
                }));
            let playback = session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                post.send(Event::PlaybackChanged);
                Ok(())
            }));
            let timeline =
                session.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                    post.send(Event::PlaybackChanged);
                    Ok(())
                }));
            self.session =
                Some((session, [properties, playback, timeline].map(|token| token.unwrap_or(0))));
            self.read_playback();
            self.ask_properties();
        }
        self.publish();
    }

    fn publish(&mut self) {
        let state = self.session.is_some().then(|| self.state.clone());
        taskbar::media(state.clone());
        flyout::show(Show::MediaInfo(state));
        if self.turn.due(self.state.playing, Instant::now()) {
            flyout::show(Show::NextTrack);
        }
    }

    fn read_playback(&mut self) {
        let Some((session, _)) = &self.session else { return };
        self.turn.before_update(&self.state, Instant::now());
        if let Ok(info) = session.GetPlaybackInfo() {
            self.state.playing = info.PlaybackStatus() == Ok(Status::Playing);
            if let Ok(controls) = info.Controls() {
                self.state.can_prev = controls.IsPreviousEnabled().unwrap_or(false);
                self.state.can_next = controls.IsNextEnabled().unwrap_or(false);
                self.state.can_seek = controls.IsPlaybackPositionEnabled().unwrap_or(false);
            }
        }
        self.state.timeline = read_timeline(session, self.state.playing).ok().flatten();
    }

    fn ask_properties(&mut self) {
        let Some((session, _)) = &self.session else { return };
        self.request += 1;
        let (post, request) = (self.post, self.request);
        if let Ok(asked) = session.TryGetMediaPropertiesAsync() {
            let _ = asked.when(move |r| {
                if let Ok(p) = r {
                    let text =
                        |s: Result<HSTRING>| s.map(|s| s.to_string_lossy()).unwrap_or_default();
                    post.send(Event::Text(request, text(p.Title()), text(p.Artist())));
                    if load_cover(&p, post, request).is_err() {
                        post.send(Event::Cover(request, None));
                    }
                }
            });
        }
    }

    /// Starts the command and does not wait for the player.
    pub fn command(&self, action: Action) {
        let Some((session, _)) = &self.session else { return };
        let post = self.post;
        let asked = match action {
            Action::PlayPause => session.TryTogglePlayPauseAsync(),
            Action::Next => session.TrySkipNextAsync(),
            Action::Prev => session.TrySkipPreviousAsync(),
            Action::Stop => session.TryStopAsync(),
            _ => return,
        };
        // A player that refuses answers "false". An error means that the service is gone.
        let sent = asked.and_then(|asked| {
            asked.when(move |r| {
                if r.is_err() {
                    post.send(Event::Lost);
                }
            })
        });
        if sent.is_err() {
            post.send(Event::Lost);
        }
    }

    pub fn seek(&self, to: Duration) {
        if let Some((session, _)) = &self.session {
            let _ = seek_in(session, to);
        }
    }
}

/// Does not wait for the player either.
fn seek_in(session: &Session, to: Duration) -> Result<()> {
    let t = session.GetTimelineProperties()?;
    let ticks = seek_ticks(t.StartTime()?.Duration, t.EndTime()?.Duration, to);
    session.TryChangePlaybackPositionAsync(ticks).map(|_| ())
}

fn read_timeline(session: &Session, playing: bool) -> Result<Option<Timeline>> {
    let t = session.GetTimelineProperties()?;
    let now = unsafe { GetSystemTimeAsFileTime() };
    let now = (now.dwHighDateTime as i64) << 32 | now.dwLowDateTime as i64;
    let (start, end, position) =
        (t.StartTime()?.Duration, t.EndTime()?.Duration, t.Position()?.Duration);
    Ok(timeline(start, end, position, t.LastUpdatedTime()?.UniversalTime, now, playing))
}

fn load_cover(properties: &Properties, post: Post, request: u32) -> Result<()> {
    properties.Thumbnail()?.OpenReadAsync()?.when(move |stream| {
        let reading = stream.and_then(|s| read_cover(s, post, request));
        if reading.is_err() {
            post.send(Event::Cover(request, None));
        }
    })
}

fn read_cover(stream: IRandomAccessStreamWithContentType, post: Post, request: u32) -> Result<()> {
    const MAX_BYTES: u64 = 16 << 20;
    let size = stream.Size()?;
    if size == 0 || size > MAX_BYTES {
        return Err(E_INVALIDARG.into());
    }
    let reader = DataReader::CreateDataReader(&stream)?;
    reader.LoadAsync(size as u32)?.when(move |loaded| {
        let cover = loaded.and_then(|n| {
            let mut bytes = vec![0; n as usize];
            reader.ReadBytes(&mut bytes)?;
            decode(&bytes)
        });
        post.send(Event::Cover(request, cover.ok()));
    })
}

/// Any image format Windows knows, scaled down to what the largest flyout can show.
fn decode(bytes: &[u8]) -> Result<Cover> {
    const MAX_SIDE: u32 = 600;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let frame = wic
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?
            .GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 {
            return Err(E_INVALIDARG.into());
        }
        let shrink = (MAX_SIDE as f32 / w.max(h) as f32).min(1.0);
        let fit = |side: u32| ((side as f32 * shrink) as u32).max(1);
        let (width, height) = (fit(w), fit(h));
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&frame, width, height, WICBitmapInterpolationModeFant)?;
        to_cover(&wic, &scaler.cast()?)
    }
}

pub fn to_cover(wic: &IWICImagingFactory, picture: &IWICBitmapSource) -> Result<Cover> {
    unsafe {
        let (mut width, mut height) = (0, 0);
        picture.GetSize(&mut width, &mut height)?;
        let bgra = wic.CreateFormatConverter()?;
        bgra.Initialize(
            picture,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let mut pixels = vec![0; (width * height * 4) as usize];
        bgra.CopyPixels(std::ptr::null(), width * 4, &mut pixels)?;
        Ok(Cover { width, height, pixels })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: i64 = 10_000_000; // in WinRT's 100 ns units

    /// A track of 200 s, playing, `position` seconds in.
    fn at(position: u64, now: Instant) -> MediaState {
        let (position, duration) = (Duration::from_secs(position), Duration::from_secs(200));
        let timeline = Some(Timeline { position, duration, read_at: now });
        MediaState { timeline, playing: true, ..Default::default() }
    }

    #[test]
    fn a_track_that_ended_announces_the_next_one_once() {
        let (mut t, now) = (Turn::default(), Instant::now());
        t.before_update(&at(190, now), now); // within 15 s of the end
        t.new_text(true, now + Duration::from_secs(1));
        assert!(!t.due(false, now + Duration::from_secs(1))); // still loading
        assert!(t.due(true, now + Duration::from_secs(2)));
        assert!(!t.due(true, now + Duration::from_secs(3)));
    }

    #[test]
    fn a_moment_without_a_title_does_not_lose_the_news() {
        let (mut t, now) = (Turn::default(), Instant::now());
        t.before_update(&at(199, now), now);
        t.new_text(true, now); // the title went away
        t.new_text(false, now + Duration::from_secs(1)); // and the next one came
        assert!(t.due(true, now + Duration::from_secs(1)));
    }

    #[test]
    fn skipping_in_the_middle_announces_nothing() {
        let (mut t, now) = (Turn::default(), Instant::now());
        t.before_update(&at(60, now), now);
        t.new_text(true, now + Duration::from_secs(1));
        assert!(!t.due(true, now + Duration::from_secs(1)));
    }

    #[test]
    fn an_old_ending_a_first_track_or_no_length_announce_nothing() {
        let now = Instant::now();
        let mut t = Turn::default();
        t.before_update(&at(190, now), now);
        t.new_text(true, now + Duration::from_secs(20));
        assert!(!t.due(true, now + Duration::from_secs(20)));
        let mut t = Turn::default();
        t.before_update(&at(190, now), now);
        t.new_text(false, now);
        assert!(!t.due(true, now));
        let mut t = Turn::default();
        t.before_update(&MediaState { playing: true, ..Default::default() }, now);
        t.new_text(true, now);
        assert!(!t.due(true, now));
    }

    #[test]
    fn position_moves_only_while_playing() {
        let start = Instant::now();
        let t = Timeline {
            position: Duration::from_secs(10),
            duration: Duration::from_secs(60),
            read_at: start,
        };
        let later = start + Duration::from_secs(5);
        assert_eq!(t.position(true, later), Duration::from_secs(15));
        assert_eq!(t.position(false, later), Duration::from_secs(10));
        assert_eq!(t.position(true, start + Duration::from_secs(500)), Duration::from_secs(60));
    }

    #[test]
    fn timeline_counts_the_time_since_the_player_reported() {
        let now = 1000 * SECOND;
        let read = |pos, end, updated, playing| timeline(0, end, pos, updated, now, playing);
        assert_eq!(
            read(10 * SECOND, 60 * SECOND, now - 5 * SECOND, true).unwrap().position.as_secs(),
            15
        );
        assert_eq!(
            read(10 * SECOND, 60 * SECOND, now - 5 * SECOND, false).unwrap().position.as_secs(),
            10
        );
        // Never reported, or reported in the future: the position as it is.
        assert_eq!(read(10 * SECOND, 60 * SECOND, 0, true).unwrap().position.as_secs(), 10);
        assert_eq!(
            read(10 * SECOND, 60 * SECOND, now + SECOND, true).unwrap().position.as_secs(),
            10
        );
        // Broken values stay inside the track.
        assert_eq!(read(-SECOND, 60 * SECOND, now, true).unwrap().position.as_secs(), 0);
        assert_eq!(read(90 * SECOND, 60 * SECOND, now, true).unwrap().position.as_secs(), 60);
    }

    #[test]
    fn no_duration_means_no_timeline() {
        assert!(timeline(0, 0, 5 * SECOND, 0, 0, true).is_none());
        assert!(timeline(9, 3, 0, 0, 0, true).is_none());
    }

    #[test]
    fn seeking_counts_from_the_start_and_stays_inside_the_track() {
        let to = |s| seek_ticks(3 * SECOND, 63 * SECOND, Duration::from_secs(s));
        assert_eq!(to(48), 51 * SECOND);
        assert_eq!(to(0), 3 * SECOND);
        assert_eq!(to(500), 63 * SECOND);
        assert_eq!(seek_ticks(9, 3, Duration::from_secs(1)), 9);
    }

    #[test]
    fn times_are_written_like_a_player() {
        let clock = |s| clock(Duration::from_secs(s));
        assert_eq!(
            (clock(5), clock(83), clock(3723)),
            ("0:05".into(), "1:23".into(), "1:02:03".into())
        );
    }

    #[test]
    fn decodes_and_shrinks_a_cover() {
        let c = decode(include_bytes!("../icons/icon.png")).unwrap();
        assert!(c.width > 0 && c.width <= 600 && c.height <= 600);
        assert_eq!(c.pixels.len(), (c.width * c.height * 4) as usize);
    }

    /// Talks to the real Windows service: `cargo test --lib asks_again -- --ignored`
    #[test]
    #[ignore]
    fn asks_again_after_losing_the_service() {
        use windows::Win32::{System::Threading::GetCurrentThreadId, UI::WindowsAndMessaging::*};
        let mut m = MSG::default();
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE); // creates the queue
        }
        let mut media = Media::new(unsafe { GetCurrentThreadId() });
        let mut until_ready = |media: &mut Media| {
            let end = Instant::now() + Duration::from_secs(5);
            while media.manager.is_none() && Instant::now() < end {
                while unsafe { PeekMessageW(&mut m, None, WM_MEDIA, WM_MEDIA, PM_REMOVE) }.as_bool()
                {
                    media.handle(m.lParam);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            media.manager.is_some()
        };
        assert!(until_ready(&mut media));
        media.lost();
        assert!(media.manager.is_none() && media.session.is_none());
        assert!(!HAS_SESSION.load(SeqCst));
        assert!(until_ready(&mut media));
    }

    #[test]
    fn a_broken_image_is_an_error_not_a_crash() {
        assert!(decode(b"").is_err());
        assert!(decode(b"not an image").is_err());
    }
}
