//! Everything the flyout needs to know about its look, in one value.
use crate::settings::{Layout, Settings};
use windows::Win32::System::Registry::*;
use windows::core::{PCWSTR, w};

/// Colors are RGBA.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub background: [u8; 4],
    pub text: [u8; 4],
    pub text_dim: [u8; 4],
    pub track: [u8; 4],
    pub accent: [u8; 4],
    /// Tells Windows which acrylic to draw behind the background.
    pub dark: bool,
    pub backdrop: bool,
    pub radius: u8,
    pub size: u16,
    pub layout: Layout,
}

struct ThemeColors {
    id: &'static str,
    dark: bool,
    background: [u8; 3],
    text: [u8; 3],
    text_dim: [u8; 3],
    track: [u8; 3],
}

const LIGHT: ThemeColors = ThemeColors {
    id: "light",
    dark: false,
    background: [243, 243, 243],
    text: [26, 26, 26],
    text_dim: [92, 92, 92],
    track: [150, 150, 150],
};
const DARK: ThemeColors = ThemeColors {
    id: "dark",
    dark: true,
    background: [36, 36, 36],
    text: [255, 255, 255],
    text_dim: [200, 200, 200],
    track: [120, 120, 120],
};
const THEMES: &[ThemeColors] = &[LIGHT, DARK];

fn rgba([r, g, b]: [u8; 3], a: u8) -> [u8; 4] {
    [r, g, b, a]
}

impl Theme {
    pub fn from_settings(s: &Settings, windows_dark: bool, windows_accent: [u8; 3]) -> Theme {
        let system = if windows_dark { &DARK } else { &LIGHT };
        let c = THEMES.iter().find(|t| t.id == s.theme).unwrap_or(system);
        Theme {
            background: rgba(c.background, (s.opacity as u32 * 255 / 100) as u8),
            text: rgba(c.text, 255),
            text_dim: rgba(c.text_dim, 255),
            track: rgba(c.track, 255),
            accent: rgba(s.accent.unwrap_or(windows_accent), 255),
            dark: c.dark,
            backdrop: matches!(s.radius, 0 | 4 | 8),
            radius: s.radius,
            size: s.size,
            layout: s.layout,
        }
    }
}

fn registry(path: PCWSTR, name: PCWSTR, kind: REG_ROUTINE_FLAGS, out: &mut [u8]) -> bool {
    let mut len = out.len() as u32;
    let data = Some(out.as_mut_ptr() as *mut _);
    unsafe { RegGetValueW(HKEY_CURRENT_USER, path, name, kind, None, data, Some(&mut len)) }.is_ok()
}

/// The taskbar and flyouts follow the "system" color mode, not the "apps" one.
pub fn windows_dark() -> bool {
    let mut light = [0; 4];
    let path = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    registry(path, w!("SystemUsesLightTheme"), RRF_RT_REG_DWORD, &mut light) && light == [0; 4]
}

/// The shade Windows itself uses for sliders: lighter on dark, darker on light.
pub fn windows_accent(dark: bool) -> [u8; 3] {
    let mut palette = [0; 32]; // eight RGBA shades, lightest first
    let path = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Accent");
    if !registry(path, w!("AccentPalette"), RRF_RT_REG_BINARY, &mut palette) {
        return [0, 120, 212];
    }
    let shade = if dark { 1 } else { 4 } * 4;
    [palette[shade], palette[shade + 1], palette[shade + 2]]
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLUE: [u8; 3] = [0, 120, 212];

    fn luminance(c: [u8; 4]) -> f64 {
        let f = |v: u8| {
            let v = v as f64 / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2])
    }
    fn contrast(a: [u8; 4], b: [u8; 4]) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
    fn theme(id: &str, dark: bool) -> Theme {
        Theme::from_settings(&Settings { theme: id.into(), ..Settings::default() }, dark, BLUE)
    }

    #[test]
    fn system_and_unknown_themes_follow_windows() {
        assert_eq!(theme("system", true), theme("dark", false));
        assert_eq!(theme("system", false), theme("light", true));
        assert_eq!(theme("gone", true), theme("system", true));
        assert_ne!(theme("light", true), theme("dark", true));
    }

    #[test]
    fn chosen_accent_beats_windows() {
        assert_eq!(theme("dark", true).accent, [0, 120, 212, 255]);
        let s = Settings { accent: Some([1, 2, 3]), ..Settings::default() };
        assert_eq!(Theme::from_settings(&s, true, BLUE).accent, [1, 2, 3, 255]);
    }

    #[test]
    fn text_is_readable() {
        for id in ["light", "dark"] {
            let t = theme(id, true);
            assert!(contrast(t.text, t.background) >= 4.5, "{id} text");
            assert!(contrast(t.text_dim, t.background) >= 4.5, "{id} dim text");
        }
    }

    #[test]
    fn opacity_is_the_alpha_of_the_background() {
        let s = Settings { opacity: 100, ..Settings::default() };
        assert_eq!(Theme::from_settings(&s, true, BLUE).background[3], 255);
        let s = Settings { opacity: 40, ..Settings::default() };
        assert_eq!(Theme::from_settings(&s, true, BLUE).background[3], 102);
    }

    #[test]
    fn acrylic_only_with_corners_windows_can_draw() {
        for (radius, backdrop) in [(0, true), (4, true), (8, true), (12, false)] {
            let s = Settings { radius, ..Settings::default() };
            assert_eq!(Theme::from_settings(&s, true, BLUE).backdrop, backdrop, "{radius}");
        }
    }
}
