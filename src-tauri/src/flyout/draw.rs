//! Direct2D drawing. Units are DIPs, before the monitor scale and the size setting.
use super::Show;
use crate::labels::label;
use crate::settings::Lang;
use crate::theme::Theme;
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

const PAD: f32 = 16.0;
const ROW: f32 = 48.0;

/// Size of the flyout for this content.
pub fn size_for(show: &Show) -> (f32, f32) {
    match show {
        Show::Volume(_) => (280.0, ROW),
        Show::Lock { .. } => (230.0, ROW),
    }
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
    pub body: IDWriteTextFormat,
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
                body: format(text, 14.0, DWRITE_TEXT_ALIGNMENT_LEADING)?,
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
            Ok(Gpu { dc, swap, comp, _target: target, size })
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
        show: &Show,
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
            self.dc.BeginDraw();
            let painted = Painter { dc: &self.dc, fonts, theme }.paint(size_for(show), lang, show);
            self.dc.EndDraw(None, None)?;
            self.dc.SetTarget(None);
            painted?;
            self.swap.Present(0, DXGI_PRESENT(0)).ok()?;
            self.comp.Commit()
        }
    }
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

    fn pill(&self, area: D2D_RECT_F, c: [u8; 4]) -> Result<()> {
        let r = (area.bottom - area.top) / 2.0;
        let shape = D2D1_ROUNDED_RECT { rect: area, radiusX: r, radiusY: r };
        unsafe { self.dc.FillRoundedRectangle(&shape, &self.brush(c)?) };
        Ok(())
    }

    fn paint(&self, (w, h): (f32, f32), lang: Lang, show: &Show) -> Result<()> {
        let t = self.theme;
        unsafe { self.dc.Clear(None) };
        let r = t.radius as f32;
        // With acrylic, Windows cuts the corners of the whole window; otherwise they are cut here.
        if t.backdrop {
            unsafe { self.dc.FillRectangle(&rect(0.0, 0.0, w, h), &self.brush(t.background)?) };
        } else {
            let shape = D2D1_ROUNDED_RECT { rect: rect(0.0, 0.0, w, h), radiusX: r, radiusY: r };
            unsafe { self.dc.FillRoundedRectangle(&shape, &self.brush(t.background)?) };
        }
        match show {
            Show::Volume(v) => {
                let icon = match v.percent {
                    _ if v.muted => "\u{E74F}",
                    0 => "\u{E992}",
                    1..=32 => "\u{E993}",
                    33..=65 => "\u{E994}",
                    _ => "\u{E995}",
                };
                self.text(icon, &self.fonts.icon, rect(PAD - 4.0, 0.0, 24.0, ROW), t.text)?;
                let (left, right, mid) = (PAD + 32.0, w - PAD - 40.0, ROW / 2.0);
                let filled = left + (right - left) * v.percent as f32 / 100.0;
                self.pill(rect(left, mid - 2.0, right - left, 4.0), t.track)?;
                if v.percent > 0 {
                    let c = if v.muted { t.text_dim } else { t.accent };
                    self.pill(rect(left, mid - 2.0, (filled - left).max(4.0), 4.0), c)?;
                }
                let number = rect(w - PAD - 32.0, 0.0, 32.0, ROW);
                self.text(&v.percent.to_string(), &self.fonts.number, number, t.text)?;
            }
            Show::Lock { caps, on } => {
                let key = match (caps, on) {
                    (true, true) => "caps_on",
                    (true, false) => "caps_off",
                    (false, true) => "num_on",
                    (false, false) => "num_off",
                };
                let icon = if *on { "\u{E72E}" } else { "\u{E785}" };
                let c = if *on { t.accent } else { t.text_dim };
                self.text(icon, &self.fonts.icon, rect(PAD - 4.0, 0.0, 24.0, ROW), c)?;
                let area = rect(PAD + 32.0, 0.0, w - 2.0 * PAD - 32.0, ROW);
                self.text(label(lang, key), &self.fonts.body, area, t.text)?;
            }
        }
        Ok(())
    }
}
