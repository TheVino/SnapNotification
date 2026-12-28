//! What the widget looks like, in DIPs. Nothing is painted behind it: the taskbar shows through.
use crate::canvas::{Area, Fonts, Gpu, Painter, area, faint, rect};
use crate::labels::label;
use crate::media::MediaState;
use crate::settings::Lang;
use crate::theme::Theme;
use windows::{Win32::Graphics::Direct2D::*, core::*};

pub const HEIGHT: f32 = 48.0;
pub const WIDTH: f32 = 220.0;
const COVER: Area = Area { x: 8.0, y: 8.0, w: 32.0, h: 32.0 };

pub struct Look<'a> {
    pub fonts: &'a Fonts,
    pub theme: &'a Theme,
    pub lang: Lang,
    pub hover: bool,
}

pub fn draw(
    gpu: &mut Gpu,
    size: (u32, u32),
    scale: f32,
    look: &Look,
    media: &MediaState,
) -> Result<()> {
    gpu.frame(size, scale, media.cover.as_ref(), |dc, cover| {
        Painter { dc, fonts: look.fonts, theme: look.theme }.widget(look, media, cover)
    })
}

impl Painter<'_> {
    fn widget(&self, look: &Look, m: &MediaState, cover: Option<&ID2D1Bitmap1>) -> Result<()> {
        let t = self.theme;
        unsafe { self.dc.Clear(None) };
        if look.hover {
            self.round(rect(0.0, 4.0, WIDTH, HEIGHT - 8.0), 4.0, faint(t.text))?;
        }
        match cover {
            Some(bitmap) => self.cover(bitmap, COVER)?,
            None => {
                self.round(area(COVER), 4.0, faint(t.text))?;
                self.text("\u{E8D6}", &self.fonts.icon, area(COVER), t.text_dim)?;
            }
        }
        let title = if m.title.trim().is_empty() { label(look.lang, "media") } else { &m.title };
        let line = |y| rect(48.0, y, 164.0, 18.0);
        // One line alone sits in the middle.
        let alone = m.artist.trim().is_empty();
        self.text(title, &self.fonts.small, line(if alone { 15.0 } else { 7.0 }), t.text)?;
        self.text(&m.artist, &self.fonts.small, line(23.0), t.text_dim)
    }
}
