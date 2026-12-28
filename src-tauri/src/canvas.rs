//! Direct2D on a window: the device, the fonts and the basic shapes. Units are DIPs.
use crate::media::Cover;
use crate::theme::Theme;
use std::sync::Arc;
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Area {
    /// How far along the area `x` is, from 0 to 1. `x` in pixels from the left of the flyout.
    pub fn fraction(&self, x: i32, scale: f32) -> f32 {
        ((x as f32 / scale - self.x) / self.w).clamp(0.0, 1.0)
    }

    /// The same from the top down.
    pub fn fraction_down(&self, y: i32, scale: f32) -> f32 {
        ((y as f32 / scale - self.y) / self.h).clamp(0.0, 1.0)
    }
}

pub fn area(a: Area) -> D2D_RECT_F {
    rect(a.x, a.y, a.w, a.h)
}

pub fn rect(left: f32, top: f32, width: f32, height: f32) -> D2D_RECT_F {
    D2D_RECT_F { left, top, right: left + width, bottom: top + height }
}

fn color([r, g, b, a]: [u8; 4]) -> D2D1_COLOR_F {
    let f = |v: u8| v as f32 / 255.0;
    D2D1_COLOR_F { r: f(r), g: f(g), b: f(b), a: f(a) }
}

/// Text formats do not depend on the graphics device, so they outlive it.
pub struct Fonts {
    pub icon: IDWriteTextFormat,
    pub small_icon: IDWriteTextFormat,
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
                small_icon: format(icons, 10.0, DWRITE_TEXT_ALIGNMENT_CENTER)?,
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

    /// `scale`: pixels per DIP. `paint` draws in DIPs and gets the cover as a bitmap.
    pub fn frame(
        &mut self,
        size: (u32, u32),
        scale: f32,
        cover: Option<&Arc<Cover>>,
        paint: impl FnOnce(&ID2D1DeviceContext, Option<&ID2D1Bitmap1>) -> Result<()>,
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
            if let Some(c) = cover
                && !self.cover.as_ref().is_some_and(|(old, _)| Arc::ptr_eq(old, c))
            {
                self.cover = Some((c.clone(), upload(&self.dc, c)?));
            }
            let bitmap = cover.and(self.cover.as_ref()).map(|(_, b)| b);
            self.dc.BeginDraw();
            let painted = paint(&self.dc, bitmap);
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

/// The basic shapes. Each picture adds its own.
pub struct Painter<'a> {
    pub dc: &'a ID2D1DeviceContext,
    pub fonts: &'a Fonts,
    pub theme: &'a Theme,
}

impl Painter<'_> {
    fn brush(&self, c: [u8; 4]) -> Result<ID2D1SolidColorBrush> {
        unsafe { self.dc.CreateSolidColorBrush(&color(c), None) }
    }

    pub fn text(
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

    pub fn round(&self, area: D2D_RECT_F, radius: f32, c: [u8; 4]) -> Result<()> {
        let shape = D2D1_ROUNDED_RECT { rect: area, radiusX: radius, radiusY: radius };
        unsafe { self.dc.FillRoundedRectangle(&shape, &self.brush(c)?) };
        Ok(())
    }

    /// `thick`: more under the mouse, to show that it can be clicked.
    pub fn bar(&self, a: Area, thick: f32, fraction: f32, c: [u8; 4]) -> Result<()> {
        let y = a.y + (a.h - thick) / 2.0;
        self.round(rect(a.x, y, a.w, thick), thick / 2.0, self.theme.track)?;
        if fraction <= 0.0 {
            return Ok(());
        }
        self.round(rect(a.x, y, (a.w * fraction).max(thick), thick), thick / 2.0, c)
    }

    /// A small picture that is drawn too rarely to be kept on the graphics device.
    pub fn picture(&self, c: &Cover, a: Area, opacity: f32) -> Result<()> {
        let bitmap = upload(self.dc, c)?;
        let mode = D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC;
        unsafe { self.dc.DrawBitmap(&bitmap, Some(&area(a)), opacity, mode, None, None) };
        Ok(())
    }

    /// Fills the square, cutting what sticks out, with rounded corners.
    pub fn cover(&self, bitmap: &ID2D1Bitmap1, a: Area) -> Result<()> {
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
pub fn faint([r, g, b, _]: [u8; 4]) -> [u8; 4] {
    [r, g, b, 24]
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use windows::Win32::{Graphics::Imaging::*, System::Com::*};

    /// Draws into a PNG file, so that a picture can be looked at without a window.
    pub fn png(
        path: &str,
        size: (f32, f32),
        paint: impl FnOnce(&ID2D1DeviceContext) -> Result<()>,
    ) {
        const SCALE: f32 = 2.0;
        let (w, h) = ((size.0 * SCALE) as u32, (size.1 * SCALE) as u32);
        let draw = || -> Result<()> {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let wic: IWICImagingFactory =
                    CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
                let bitmap =
                    wic.CreateBitmap(w, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
                let factory: ID2D1Factory =
                    D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
                let target = factory.CreateWicBitmapRenderTarget(&bitmap, &Default::default())?;
                target.SetDpi(96.0 * SCALE, 96.0 * SCALE);
                target.BeginDraw();
                paint(&target.cast()?)?;
                target.EndDraw(None, None)?;
                let stream = wic.CreateStream()?;
                stream.InitializeFromFilename(&HSTRING::from(path), GENERIC_WRITE.0)?;
                let file = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
                file.Initialize(&stream, WICBitmapEncoderNoCache)?;
                let mut frame = None;
                file.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
                let frame = frame.unwrap();
                frame.Initialize(None)?;
                frame.WriteSource(&bitmap, std::ptr::null())?;
                frame.Commit()?;
                file.Commit()
            }
        };
        draw().unwrap();
    }
}
