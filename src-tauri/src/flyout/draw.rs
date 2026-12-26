//! Direct2D drawing. Units are DIPs, before the monitor scale and the size setting.
use super::layout::{self, Area, BUTTONS, PAD, ROW, Target};
use crate::audio::VolumeState;
use crate::keys::Action;
use crate::labels::label;
use crate::media::{Cover, MediaState, Timeline, clock};
use crate::settings::{Lang, Layout};
use crate::theme::Theme;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::*,
            Direct3D11::*,
            DirectComposition::*,
            DirectWrite::*,
            Dxgi::{Common::*, *},
        },
    },
    core::*,
};
use windows_numerics::Matrix3x2;

/// One picture of the flyout.
pub enum View<'a> {
    Volume {
        volume: VolumeState,
        over: Option<Target>,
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
    },
}

impl View<'_> {
    pub fn size(&self, layout: Layout) -> (f32, f32) {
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
        let (w, h) = self.size(layout);
        let volume_bar = (Target::Volume, layout::volume_bar(h - ROW, w));
        match self {
            View::Volume { .. } => vec![volume_bar],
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
                all.extend(volume.map(|_| volume_bar));
                all
            }
        }
    }
}

fn area(a: Area) -> D2D_RECT_F {
    rect(a.x, a.y, a.w, a.h)
}

fn rect(left: f32, top: f32, width: f32, height: f32) -> D2D_RECT_F {
    D2D_RECT_F { left, top, right: left + width, bottom: top + height }
}

fn color([r, g, b, a]: [u8; 4]) -> D2D1_COLOR_F {
    let f = |v: u8| v as f32 / 255.0;
    D2D1_COLOR_F { r: f(r), g: f(g), b: f(b), a: f(a) }
}

/// Text formats do not depend on the graphics device, so they outlive it.
pub struct Fonts {
    pub icon: IDWriteTextFormat,
    pub big_icon: IDWriteTextFormat,
    pub body: IDWriteTextFormat,
    pub small: IDWriteTextFormat,
    pub small_right: IDWriteTextFormat,
    pub number: IDWriteTextFormat,
}

impl Fonts {
    pub fn new() -> Result<Self> {
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut installed = None;
            factory.GetSystemFontCollection(&mut installed, false)?;
            let first_installed = |names: [PCWSTR; 2]| {
                let (mut index, mut exists) = (0, BOOL(0));
                if let Some(c) = &installed {
                    let _ = c.FindFamilyName(names[0], &mut index, &mut exists);
                }
                if exists.as_bool() { names[0] } else { names[1] }
            };
            let icons = first_installed([w!("Segoe Fluent Icons"), w!("Segoe MDL2 Assets")]);
            let text = first_installed([w!("Segoe UI Variable Text"), w!("Segoe UI")]);
            let format = |family, size, align| -> Result<IDWriteTextFormat> {
                let (weight, style) = (DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL);
                let stretch = DWRITE_FONT_STRETCH_NORMAL;
                let f =
                    factory.CreateTextFormat(family, None, weight, style, stretch, size, w!(""))?;
                f.SetTextAlignment(align)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let cut = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                };
                f.SetTrimming(&cut, &factory.CreateEllipsisTrimmingSign(&f)?)?;
                Ok(f)
            };
            Ok(Fonts {
                icon: format(icons, 16.0, DWRITE_TEXT_ALIGNMENT_CENTER)?,
                big_icon: format(icons, 28.0, DWRITE_TEXT_ALIGNMENT_CENTER)?,
                body: format(text, 14.0, DWRITE_TEXT_ALIGNMENT_LEADING)?,
                small: format(text, 12.0, DWRITE_TEXT_ALIGNMENT_LEADING)?,
                small_right: format(text, 12.0, DWRITE_TEXT_ALIGNMENT_TRAILING)?,
                number: format(text, 14.0, DWRITE_TEXT_ALIGNMENT_TRAILING)?,
            })
        }
    }
}

/// Everything tied to the graphics device. Rebuilt whole when the device is lost.
pub struct Gpu {
    dc: ID2D1DeviceContext,
    swap: IDXGISwapChain1,
    comp: IDCompositionDevice,
    _target: IDCompositionTarget,
    size: (u32, u32),
    cover: Option<(Arc<Cover>, ID2D1Bitmap1)>,
}

impl Gpu {
    pub fn new(hwnd: HWND, size: (u32, u32)) -> Result<Self> {
        unsafe {
            let make = |driver| -> Result<ID3D11Device> {
                let mut d3d = None;
                let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
                D3D11CreateDevice(
                    None,
                    driver,
                    HMODULE::default(),
                    flags,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut d3d),
                    None,
                    None,
                )?;
                d3d.ok_or_else(|| E_FAIL.into())
            };
            let dxgi: IDXGIDevice =
                make(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| make(D3D_DRIVER_TYPE_WARP))?.cast()?;
            let dc = D2D1CreateDevice(&dxgi, None)?
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE); // ClearType needs an opaque background
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: size.0,
                Height: size.1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let swap = factory.CreateSwapChainForComposition(&dxgi, &desc, None)?;
            let comp: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let target = comp.CreateTargetForHwnd(hwnd, true)?;
            let visual = comp.CreateVisual()?;
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;
            comp.Commit()?;
            Ok(Gpu { dc, swap, comp, _target: target, size, cover: None })
        }
    }

    /// `scale`: monitor scale times the size setting.
    pub fn draw(
        &mut self,
        size: (u32, u32),
        scale: f32,
        fonts: &Fonts,
        theme: &Theme,
        lang: Lang,
        view: &View,
    ) -> Result<()> {
        unsafe {
            if size != self.size {
                self.dc.SetTarget(None);
                self.swap.ResizeBuffers(
                    0,
                    size.0,
                    size.1,
                    DXGI_FORMAT_UNKNOWN,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )?;
                self.size = size;
            }
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0 * scale,
                dpiY: 96.0 * scale,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let surface: IDXGISurface = self.swap.GetBuffer(0)?;
            let target = self.dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
            self.dc.SetTarget(&target);
            self.dc.SetDpi(96.0 * scale, 96.0 * scale);
            let cover = match view {
                View::Media { media, .. } => media.cover.as_ref(),
                _ => None,
            };
            if let Some(c) = cover
                && !self.cover.as_ref().is_some_and(|(old, _)| Arc::ptr_eq(old, c))
            {
                self.cover = Some((c.clone(), upload(&self.dc, c)?));
            }
            let bitmap = cover.and(self.cover.as_ref()).map(|(_, b)| b);
            self.dc.BeginDraw();
            let painted = Painter { dc: &self.dc, fonts, theme }.paint(lang, view, bitmap);
            self.dc.EndDraw(None, None)?;
            self.dc.SetTarget(None);
            painted?;
            self.swap.Present(0, DXGI_PRESENT(0)).ok()?;
            self.comp.Commit()
        }
    }
}

fn upload(dc: &ID2D1DeviceContext, c: &Cover) -> Result<ID2D1Bitmap1> {
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        ..Default::default()
    };
    let size = D2D_SIZE_U { width: c.width, height: c.height };
    unsafe { dc.CreateBitmap(size, Some(c.pixels.as_ptr() as *const _), c.width * 4, &props) }
}

struct Painter<'a> {
    dc: &'a ID2D1DeviceContext,
    fonts: &'a Fonts,
    theme: &'a Theme,
}

impl Painter<'_> {
    fn brush(&self, c: [u8; 4]) -> Result<ID2D1SolidColorBrush> {
        unsafe { self.dc.CreateSolidColorBrush(&color(c), None) }
    }

    fn text(
        &self,
        s: &str,
        format: &IDWriteTextFormat,
        area: D2D_RECT_F,
        c: [u8; 4],
    ) -> Result<()> {
        let utf16: Vec<u16> = s.encode_utf16().collect();
        let (options, measure) = (D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        unsafe { self.dc.DrawText(&utf16, format, &area, &self.brush(c)?, options, measure) };
        Ok(())
    }

    fn round(&self, area: D2D_RECT_F, radius: f32, c: [u8; 4]) -> Result<()> {
        let shape = D2D1_ROUNDED_RECT { rect: area, radiusX: radius, radiusY: radius };
        unsafe { self.dc.FillRoundedRectangle(&shape, &self.brush(c)?) };
        Ok(())
    }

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
        match view {
            View::Volume { volume, over } => self.volume(volume, 0.0, w, *over),
            View::Lock { caps, on } => self.lock(lang, *caps, *on, w),
            View::Media { media, volume, over, seek } => {
                self.media(lang, media, cover, *over, *seek)?;
                volume.map_or(Ok(()), |v| self.volume(&v, h - ROW, w, *over))
            }
        }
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
        let number = rect(w - PAD - 32.0, top, 32.0, ROW);
        self.text(&v.percent.to_string(), &self.fonts.number, number, t.text)
    }

    /// `thick`: more under the mouse, to show that it can be clicked.
    fn bar(&self, a: Area, thick: f32, fraction: f32, c: [u8; 4]) -> Result<()> {
        let y = a.y + (a.h - thick) / 2.0;
        self.round(rect(a.x, y, a.w, thick), thick / 2.0, self.theme.track)?;
        if fraction <= 0.0 {
            return Ok(());
        }
        self.round(rect(a.x, y, (a.w * fraction).max(thick), thick), thick / 2.0, c)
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

    /// Fills the square, cutting what sticks out, with rounded corners.
    fn cover(&self, bitmap: &ID2D1Bitmap1, a: Area) -> Result<()> {
        unsafe {
            let size = bitmap.GetSize();
            let zoom = (a.w / size.width).max(a.h / size.height);
            let brush = self.dc.CreateBitmapBrush(bitmap, None, None)?;
            brush.SetInterpolationMode(D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
            brush.SetTransform(&Matrix3x2 {
                M11: zoom,
                M12: 0.0,
                M21: 0.0,
                M22: zoom,
                M31: a.x + (a.w - size.width * zoom) / 2.0,
                M32: a.y + (a.h - size.height * zoom) / 2.0,
            });
            let shape = D2D1_ROUNDED_RECT { rect: area(a), radiusX: 4.0, radiusY: 4.0 };
            self.dc.FillRoundedRectangle(&shape, &brush);
        }
        Ok(())
    }
}

/// The text color, barely visible: placeholders and hovered buttons.
fn faint([r, g, b, _]: [u8; 4]) -> [u8; 4] {
    [r, g, b, 24]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn targets(media: &MediaState, volume: Option<VolumeState>) -> Vec<Target> {
        let view = View::Media { media, volume, over: None, seek: None };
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
        assert_eq!(
            targets(&media, Some(Default::default())),
            [play, Target::Progress, Target::Volume]
        );
        media.timeline = None;
        media.can_next = true;
        assert_eq!(targets(&media, None), [play, Target::Button(Action::Next)]);
        assert!(View::Lock { caps: true, on: true }.targets(Layout::Compact).is_empty());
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
        for layout in [Layout::Compact, Layout::Large] {
            for view in [
                View::Volume { volume, over: None },
                View::Media { media: &media, volume: Some(volume), over: None, seek: None },
            ] {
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
}
