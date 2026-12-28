//! What the flyout looks like. Units are DIPs, before the monitor scale and the size setting.
use super::layout::{self, Area, BUTTONS, PAD, ROW, Target};
use crate::audio::VolumeState;
use crate::canvas::{Fonts, Gpu, Painter, area, faint, rect};
use crate::keys::Action;
use crate::labels::label;
use crate::media::{MediaState, Timeline, clock};
use crate::mixer::AppVolume;
use crate::settings::{Lang, Layout};
use crate::theme::Theme;
use std::time::{Duration, Instant};
use windows::{Win32::Graphics::Direct2D::*, core::*};

/// The list under the volume row.
#[derive(Clone, Copy)]
pub struct Mixer<'a> {
    pub apps: &'a [AppVolume],
    /// The first visible one.
    pub first: usize,
}

/// One picture of the flyout.
pub enum View<'a> {
    Volume {
        volume: VolumeState,
        over: Option<Target>,
        mixer: Option<Mixer<'a>>,
    },
    Lock {
        caps: bool,
        on: bool,
    },
    Media {
        media: &'a MediaState,
        volume: Option<VolumeState>,
        /// What the mouse points at.
        over: Option<Target>,
        /// While the progress bar is being dragged: how far along the track, from 0 to 1.
        seek: Option<f32>,
        /// Only with a volume row.
        mixer: Option<Mixer<'a>>,
    },
}

impl View<'_> {
    fn mixer(&self) -> Option<Mixer<'_>> {
        match self {
            View::Volume { mixer, .. } | View::Media { mixer, volume: Some(_), .. } => *mixer,
            _ => None,
        }
    }

    pub fn size(&self, layout: Layout) -> (f32, f32) {
        let (w, h) = self.collapsed(layout);
        (w, h + self.mixer().map_or(0.0, |m| layout::mixer_height(m.apps.len())))
    }

    /// The size without the list, which comes last.
    fn collapsed(&self, layout: Layout) -> (f32, f32) {
        match self {
            View::Volume { .. } => (280.0, ROW),
            View::Lock { .. } => (230.0, ROW),
            View::Media { media, volume, .. } => {
                let (w, h) = layout::media(layout, media.timeline.is_some()).size;
                (w, if volume.is_some() { h + ROW - 8.0 } else { h })
            }
        }
    }

    /// Everything that can be clicked right now, and where.
    pub fn targets(&self, layout: Layout) -> Vec<(Target, Area)> {
        let (w, h) = self.collapsed(layout);
        let mut volume_row = vec![
            (Target::Volume, layout::volume_bar(h - ROW, w)),
            (Target::Expand, layout::expand(h - ROW, w)),
        ];
        if let Some(m) = self.mixer() {
            volume_row.extend(layout::mixer(h, w, m.apps.len(), m.first));
        }
        match self {
            View::Volume { .. } => volume_row,
            View::Lock { .. } => vec![],
            View::Media { media, volume, .. } => {
                let l = layout::media(layout, media.timeline.is_some());
                let mut all: Vec<_> = BUTTONS
                    .into_iter()
                    .zip(l.buttons)
                    .filter(|(action, _)| match action {
                        Action::Prev => media.can_prev,
                        Action::Next => media.can_next,
                        _ => true,
                    })
                    .map(|(action, place)| (Target::Button(action), place))
                    .collect();
                if let (Some(a), Some(t), true) = (l.progress, &media.timeline, media.can_seek) {
                    all.push((Target::Progress, layout::progress_bar(a, t.duration)));
                }
                if volume.is_some() {
                    all.extend(volume_row);
                }
                all
            }
        }
    }
}

pub fn draw(
    gpu: &mut Gpu,
    size: (u32, u32),
    scale: f32,
    fonts: &Fonts,
    theme: &Theme,
    lang: Lang,
    view: &View,
) -> Result<()> {
    let cover = match view {
        View::Media { media, .. } => media.cover.as_ref(),
        _ => None,
    };
    gpu.frame(size, scale, cover, |dc, bitmap| {
        Painter { dc, fonts, theme }.paint(lang, view, bitmap)
    })
}

impl Painter<'_> {
    fn paint(&self, lang: Lang, view: &View, cover: Option<&ID2D1Bitmap1>) -> Result<()> {
        let t = self.theme;
        let (w, h) = view.size(t.layout);
        unsafe { self.dc.Clear(None) };
        // With acrylic, Windows cuts the corners of the whole window; otherwise they are cut here.
        self.round(
            rect(0.0, 0.0, w, h),
            if t.backdrop { 0.0 } else { t.radius as f32 },
            t.background,
        )?;
        let bottom = view.collapsed(t.layout).1;
        let row = |v: &VolumeState, over: Option<Target>| {
            self.volume(v, bottom - ROW, w, over)?;
            let place = layout::expand(bottom - ROW, w);
            if over == Some(Target::Expand) {
                self.round(area(place), 4.0, faint(t.text))?;
            }
            let icon = if view.mixer().is_some() { "\u{E70E}" } else { "\u{E70D}" };
            self.text(icon, &self.fonts.small_icon, area(place), t.text_dim)?;
            view.mixer().map_or(Ok(()), |m| self.mixer(lang, m, bottom, w, over))
        };
        match view {
            View::Volume { volume, over, .. } => row(volume, *over),
            View::Lock { caps, on } => self.lock(lang, *caps, *on, w),
            View::Media { media, volume, over, seek, .. } => {
                self.media(lang, media, cover, *over, *seek)?;
                volume.map_or(Ok(()), |v| row(&v, *over))
            }
        }
    }

    fn mixer(&self, lang: Lang, m: Mixer, top: f32, w: f32, over: Option<Target>) -> Result<()> {
        let t = self.theme;
        self.round(rect(PAD, top, w - 2.0 * PAD, 1.0), 0.0, t.track)?;
        if m.apps.is_empty() {
            let line = rect(PAD, top + layout::MIXER_TOP, w - 2.0 * PAD, layout::APP_ROW);
            return self.text(label(lang, "no_apps"), &self.fonts.small, line, t.text_dim);
        }
        for (target, place) in layout::mixer(top, w, m.apps.len(), m.first) {
            match target {
                Target::AppMute(n) => {
                    let app = &m.apps[n];
                    if over == Some(target) {
                        self.round(area(place), 4.0, faint(t.text))?;
                    }
                    let inner = Area { x: place.x + 4.0, y: place.y + 4.0, w: 20.0, h: 20.0 };
                    let c = if app.muted { t.text_dim } else { t.text };
                    match &app.icon {
                        // Its own icon stays recognizable; the crossed speaker says muted.
                        Some(icon) if !app.muted => self.picture(icon, inner, 1.0)?,
                        _ => {
                            let icon = if app.muted { "\u{E74F}" } else { "\u{E767}" };
                            self.text(icon, &self.fonts.icon, area(place), c)?;
                        }
                    }
                    let name = rect(PAD + 30.0, place.y, 90.0, place.h);
                    self.text(&app.name, &self.fonts.small, name, c)?;
                }
                Target::AppVolume(n) => {
                    let app = &m.apps[n];
                    let thick = if over == Some(target) { 8.0 } else { 4.0 };
                    let c = if app.muted { t.text_dim } else { t.accent };
                    self.bar(place, thick, app.percent.min(100) as f32 / 100.0, c)?;
                    let number = rect(w - PAD - 32.0, place.y, 32.0, place.h);
                    let c = if app.muted { t.text_dim } else { t.text };
                    self.text(&app.percent.to_string(), &self.fonts.small_right, number, c)?;
                }
                _ => {}
            }
        }
        if m.apps.len() > layout::MIXER_ROWS {
            // How far down the list we are.
            let count = m.apps.len() as f32;
            let whole = layout::MIXER_ROWS as f32 * layout::APP_ROW;
            let y = top + layout::MIXER_TOP + whole * m.first as f32 / count;
            let h = whole * layout::MIXER_ROWS as f32 / count;
            let (thick, c) = match over {
                Some(Target::Scroll) => (6.0, t.text_dim),
                _ => (3.0, t.track),
            };
            self.round(rect(w - 5.5 - thick / 2.0, y, thick, h), thick / 2.0, c)?;
        }
        Ok(())
    }

    fn volume(&self, v: &VolumeState, top: f32, w: f32, over: Option<Target>) -> Result<()> {
        let t = self.theme;
        let icon = match v.percent {
            _ if v.muted => "\u{E74F}",
            0 => "\u{E992}",
            1..=32 => "\u{E993}",
            33..=65 => "\u{E994}",
            _ => "\u{E995}",
        };
        self.text(icon, &self.fonts.icon, rect(PAD - 4.0, top, 24.0, ROW), t.text)?;
        let thick = if over == Some(Target::Volume) { 8.0 } else { 4.0 };
        let c = if v.muted { t.text_dim } else { t.accent };
        self.bar(layout::volume_bar(top, w), thick, v.percent.min(100) as f32 / 100.0, c)?;
        let number = rect(w - PAD - 60.0, top, 32.0, ROW);
        self.text(&v.percent.to_string(), &self.fonts.number, number, t.text)
    }

    fn lock(&self, lang: Lang, caps: bool, on: bool, w: f32) -> Result<()> {
        let t = self.theme;
        let key = match (caps, on) {
            (true, true) => "caps_on",
            (true, false) => "caps_off",
            (false, true) => "num_on",
            (false, false) => "num_off",
        };
        let (icon, c) = if on { ("\u{E72E}", t.accent) } else { ("\u{E785}", t.text_dim) };
        self.text(icon, &self.fonts.icon, rect(PAD - 4.0, 0.0, 24.0, ROW), c)?;
        let area = rect(PAD + 32.0, 0.0, w - 2.0 * PAD - 32.0, ROW);
        self.text(label(lang, key), &self.fonts.body, area, t.text)
    }

    fn media(
        &self,
        lang: Lang,
        m: &MediaState,
        cover: Option<&ID2D1Bitmap1>,
        over: Option<Target>,
        seek: Option<f32>,
    ) -> Result<()> {
        let t = self.theme;
        let l = layout::media(t.layout, m.timeline.is_some());
        match cover {
            Some(bitmap) => self.cover(bitmap, l.cover)?,
            None => {
                self.round(area(l.cover), 4.0, faint(t.text))?;
                self.text("\u{E8D6}", &self.fonts.big_icon, area(l.cover), t.text_dim)?;
            }
        }
        let title = if m.title.trim().is_empty() { label(lang, "media") } else { &m.title };
        self.text(title, &self.fonts.body, area(l.title), t.text)?;
        self.text(&m.artist, &self.fonts.small, area(l.artist), t.text_dim)?;
        if let (Some(place), Some(timeline)) = (l.progress, &m.timeline) {
            let position = match seek {
                Some(fraction) => timeline.duration.mul_f32(fraction),
                None => timeline.position(m.playing, Instant::now()),
            };
            self.progress(timeline, position, place, over == Some(Target::Progress))?;
        }
        for (place, action) in l.buttons.into_iter().zip(BUTTONS) {
            let (icon, enabled) = match action {
                Action::Prev => ("\u{E892}", m.can_prev),
                Action::Next => ("\u{E893}", m.can_next),
                _ if m.playing => ("\u{E769}", true),
                _ => ("\u{E768}", true),
            };
            if enabled && over == Some(Target::Button(action)) {
                self.round(area(place), 4.0, faint(t.text))?;
            }
            let c = if enabled { t.text } else { t.track };
            self.text(icon, &self.fonts.icon, area(place), c)?;
        }
        Ok(())
    }

    /// Elapsed time, bar, total time.
    fn progress(&self, timeline: &Timeline, position: Duration, a: Area, over: bool) -> Result<()> {
        let t = self.theme;
        let bar = layout::progress_bar(a, timeline.duration);
        let side = bar.x - a.x;
        let end = rect(bar.x + bar.w, a.y, side, a.h);
        self.text(&clock(position), &self.fonts.small, rect(a.x, a.y, side, a.h), t.text_dim)?;
        self.text(&clock(timeline.duration), &self.fonts.small_right, end, t.text_dim)?;
        let fraction = position.as_secs_f32() / timeline.duration.as_secs_f32();
        self.bar(bar, if over { 6.0 } else { 3.0 }, fraction, t.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn targets(media: &MediaState, volume: Option<VolumeState>) -> Vec<Target> {
        let view = View::Media { media, volume, over: None, seek: None, mixer: None };
        view.targets(Layout::Compact).into_iter().map(|t| t.0).collect()
    }

    #[test]
    fn only_what_works_can_be_clicked() {
        let play = Target::Button(Action::PlayPause);
        let duration = Duration::from_secs(60);
        let timeline = Timeline { position: Duration::ZERO, duration, read_at: Instant::now() };
        let mut media = MediaState { timeline: Some(timeline), ..Default::default() };
        assert_eq!(targets(&media, None), [play]);
        media.can_seek = true;
        assert_eq!(targets(&media, None), [play, Target::Progress]);
        let all = [play, Target::Progress, Target::Volume, Target::Expand];
        assert_eq!(targets(&media, Some(Default::default())), all);
        media.timeline = None;
        media.can_next = true;
        assert_eq!(targets(&media, None), [play, Target::Button(Action::Next)]);
        assert!(View::Lock { caps: true, on: true }.targets(Layout::Compact).is_empty());
    }

    /// With and without media, collapsed and with 0, 1 and 9 programs.
    fn views<'a>(m: &'a MediaState, v: VolumeState, apps: &'a [AppVolume]) -> Vec<View<'a>> {
        let mut all = vec![];
        for count in [None, Some(0), Some(1), Some(9)] {
            let mixer = count.map(|n| Mixer { apps: &apps[..n], first: n.min(3) });
            all.push(View::Volume { volume: v, over: None, mixer });
            all.push(View::Media { media: m, volume: Some(v), over: None, seek: None, mixer });
        }
        all
    }

    #[test]
    fn click_areas_stay_inside_the_flyout_and_apart() {
        let duration = Duration::from_secs(7200);
        let timeline = Timeline { position: Duration::ZERO, duration, read_at: Instant::now() };
        let media = MediaState {
            timeline: Some(timeline),
            can_prev: true,
            can_next: true,
            can_seek: true,
            ..Default::default()
        };
        let volume = VolumeState::default();
        let app =
            AppVolume { id: "a".into(), name: "a".into(), percent: 50, muted: false, icon: None };
        let apps = vec![app; 9];
        for layout in [Layout::Compact, Layout::Large] {
            for view in views(&media, volume, &apps) {
                let (w, h) = view.size(layout);
                let all = view.targets(layout);
                for (i, (_, a)) in all.iter().enumerate() {
                    assert!(a.w > 0.0 && a.x >= 0.0 && a.y >= 0.0);
                    assert!(a.x + a.w <= w && a.y + a.h <= h);
                    for (_, b) in &all[i + 1..] {
                        let apart = a.x + a.w <= b.x
                            || b.x + b.w <= a.x
                            || a.y + a.h <= b.y
                            || b.y + b.h <= a.y;
                        assert!(apart, "{a:?} {b:?}");
                    }
                }
            }
        }
    }

    /// Not a check, a way to look: `LOOK=<folder> cargo test --lib pictures -- --ignored`
    #[test]
    #[ignore]
    fn pictures() {
        let folder = std::env::var("LOOK").unwrap();
        let fonts = Fonts::new().unwrap();
        let app = |name: &str, percent, muted| AppVolume {
            id: name.into(),
            name: name.into(),
            percent,
            muted,
            icon: None,
        };
        let apps = [
            app("Navegador", 40, false),
            app("Um jogo com um nome muito comprido", 80, false),
            app("Conversa", 100, true),
            app("Editor", 0, false),
            app("Player", 65, false),
            app("Outro", 30, false),
            app("Sons do sistema", 55, false),
        ];
        let duration = Duration::from_secs(225);
        let timeline = Timeline { position: duration / 3, duration, read_at: Instant::now() };
        let media = MediaState {
            timeline: Some(timeline),
            title: "Nome da música".into(),
            artist: "Artista".into(),
            can_prev: true,
            can_next: true,
            ..Default::default()
        };
        let volume = VolumeState { percent: 62, muted: false };
        let over = Some(Target::AppVolume(1));
        for (id, layout) in [("dark", Layout::Compact), ("light", Layout::Large)] {
            let settings =
                crate::settings::Settings { theme: id.into(), layout, ..Default::default() };
            let mut theme = Theme::from_settings(&settings, id == "dark", [0, 103, 192]);
            theme.background[3] = 255;
            let some = Some(Mixer { apps: &apps, first: 0 });
            let none = Some(Mixer { apps: &[], first: 0 });
            let views = [
                View::Volume { volume, over: Some(Target::Expand), mixer: None },
                View::Volume { volume, over, mixer: some },
                View::Volume { volume, over: None, mixer: none },
                View::Media { media: &media, volume: Some(volume), over, seek: None, mixer: some },
            ];
            for (n, view) in views.iter().enumerate() {
                let path = format!("{folder}/{id}-{n}.png");
                crate::canvas::tests::png(&path, view.size(layout), |dc| {
                    Painter { dc, fonts: &fonts, theme: &theme }.paint(Lang::Pt, view, None)
                });
            }
        }
    }
}
