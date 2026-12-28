//! What the widget looks like, in DIPs. Nothing is painted behind it: the taskbar shows through.
use super::sound::BANDS;
use crate::canvas::{Area, Fonts, Gpu, Painter, area, faint, rect};
use crate::labels::label;
use crate::media::MediaState;
use crate::settings::Lang;
use crate::theme::Theme;
use windows::{Win32::Graphics::Direct2D::*, core::*};

pub const HEIGHT: f32 = 48.0;
const WIDTH: f32 = 220.0;
const BARS: f32 = 80.0;
const COVER: Area = Area { x: 8.0, y: 8.0, w: 32.0, h: 32.0 };

pub struct Look<'a> {
    pub fonts: &'a Fonts,
    pub theme: &'a Theme,
    pub lang: Lang,
    pub hover: bool,
    /// None: the visualizer is off.
    pub levels: Option<[f32; BANDS]>,
}

pub fn width(sound: bool) -> f32 {
    if sound { WIDTH + BARS } else { WIDTH }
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
            self.round(
                rect(0.0, 4.0, width(look.levels.is_some()), HEIGHT - 8.0),
                4.0,
                faint(t.text),
            )?;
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
        self.text(&m.artist, &self.fonts.small, line(23.0), t.text_dim)?;
        for (i, level) in look.levels.iter().flatten().enumerate() {
            let h = 3.0 + level * 25.0;
            let x = WIDTH + 2.0 + i as f32 * 6.0;
            self.round(rect(x, (HEIGHT - h) / 2.0, 3.0, h), 1.5, t.accent)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    /// Not a check, a way to look: `LOOK=<folder> cargo test --lib pictures -- --ignored`
    #[test]
    #[ignore]
    fn pictures() {
        let folder = std::env::var("LOOK").unwrap();
        let fonts = Fonts::new().unwrap();
        let media = |title: &str, artist: &str| MediaState {
            title: title.into(),
            artist: artist.into(),
            ..Default::default()
        };
        let all = [
            media("Um título de música comprido demais para caber", "Artista"),
            media("Vídeo sem artista", ""),
            media("", ""),
        ];
        let theme = Theme::from_settings(&Settings::default(), true, [76, 194, 255]);
        for (n, m) in all.iter().enumerate() {
            let levels = (n != 1).then(|| std::array::from_fn(|i| i as f32 * n as f32 / 22.0));
            let (fonts, theme) = (&fonts, &theme);
            let look = Look { fonts, theme, lang: Lang::Pt, hover: n == 0, levels };
            let size = (width(levels.is_some()), HEIGHT);
            crate::canvas::tests::png(&format!("{folder}/widget-{n}.png"), size, |dc| {
                Painter { dc, fonts, theme }.widget(&look, m, None)
            });
        }
    }
}
