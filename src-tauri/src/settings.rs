//! What the user can change, and its file. A missing or broken file never stops the app.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, fs, io, path::Path};
use windows::Win32::Globalization::GetUserDefaultUILanguage;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Lang {
    Pt,
    En,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Layout {
    Compact,
    Large,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Anchor {
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    Center,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

/// Where the flyout sits: an anchor of the work area plus an offset in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub anchor: Anchor,
    pub dx: i32,
    pub dy: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub lang: Lang,
    pub theme: String,
    /// None follows the Windows accent color.
    pub accent: Option<[u8; 3]>,
    pub layout: Layout,
    pub size: u16,
    pub opacity: u8,
    pub radius: u8,
    pub time_ms: u32,
    pub show_volume: bool,
    pub show_media: bool,
    pub show_locks: bool,
    /// When a track ends and the next one starts by itself.
    pub show_next: bool,
    pub unlocked: bool,
    pub taskbar_media: bool,
    /// Only with `taskbar_media`.
    pub taskbar_sound: bool,
    /// By monitor device path.
    pub positions: BTreeMap<String, Place>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            lang: Lang::En,
            theme: "system".into(),
            accent: None,
            layout: Layout::Compact,
            size: 100,
            opacity: 70,
            radius: 8,
            time_ms: 2500,
            show_volume: true,
            show_media: true,
            show_locks: true,
            show_next: false,
            unlocked: false,
            taskbar_media: false,
            taskbar_sound: false,
            positions: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// What the settings page sent. Positions are ours: they change by dragging, not on the page.
    pub fn replaced_by(&self, sent: Settings) -> Settings {
        Settings { positions: self.positions.clone(), ..sent.sanitized() }
    }

    pub fn sanitized(mut self) -> Self {
        self.size = self.size.clamp(75, 200);
        self.opacity = self.opacity.clamp(30, 100);
        self.radius = self.radius.min(24);
        self.time_ms = self.time_ms.clamp(500, 10_000);
        self
    }
}

/// Reads field by field, so one bad value does not reset the others.
pub fn parse(json: &str, system_lang: Lang) -> Settings {
    let mut good = Settings { lang: system_lang, ..Settings::default() };
    let Ok(Value::Object(fields)) = serde_json::from_str(json) else {
        return good;
    };
    for (key, value) in fields {
        let mut all = serde_json::to_value(&good).expect("settings are plain data");
        all[key] = value;
        if let Ok(next) = serde_json::from_value(all) {
            good = next;
        }
    }
    good.sanitized()
}

pub fn system_lang() -> Lang {
    const PORTUGUESE: u16 = 0x16;
    if unsafe { GetUserDefaultUILanguage() } & 0x3FF == PORTUGUESE { Lang::Pt } else { Lang::En }
}

pub fn load(path: &Path) -> Settings {
    parse(&fs::read_to_string(path).unwrap_or_default(), system_lang())
}

/// Writes beside the file and renames, so a crash cannot leave half a file.
pub fn save(path: &Path, s: &Settings) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, serde_json::to_string_pretty(s)?)?;
    fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(json: &str) -> Settings {
        parse(json, Lang::Pt)
    }
    fn defaults() -> Settings {
        Settings { lang: Lang::Pt, ..Settings::default() }
    }

    #[test]
    fn a_file_from_v1_keeps_its_values_and_gets_the_new_options_off() {
        let s = pt(r#"{"theme":"forest","size":130}"#);
        assert_eq!((s.theme.as_str(), s.size), ("forest", 130));
        assert_eq!((s.show_next, s.taskbar_media, s.taskbar_sound), (false, false, false));
    }
    #[test]
    fn empty_or_broken_file_gives_defaults() {
        assert_eq!(pt(""), defaults());
        assert_eq!(pt("{broken"), defaults());
        assert_eq!(pt("[1]"), defaults());
    }

    #[test]
    fn numbers_are_clamped() {
        let s = pt(r#"{"size":9999,"opacity":0,"radius":200,"time_ms":1}"#);
        assert_eq!((s.size, s.opacity, s.radius, s.time_ms), (200, 30, 24, 500));
    }

    #[test]
    fn one_bad_field_loses_only_itself() {
        let s = pt(r#"{"size":"big","layout":"large","show_media":false,"future":1}"#);
        assert_eq!(s, Settings { layout: Layout::Large, show_media: false, ..defaults() });
    }

    #[test]
    fn system_language_only_fills_a_missing_one() {
        assert_eq!(parse(r#"{"lang":"en"}"#, Lang::Pt).lang, Lang::En);
        assert_eq!(parse("{}", Lang::Pt).lang, Lang::Pt);
    }

    #[test]
    fn values_from_the_page_are_clamped_and_never_move_the_flyout() {
        let spot = Place { anchor: Anchor::TopLeft, dx: 1, dy: 2 };
        let current =
            Settings { positions: [("a".to_string(), spot)].into(), ..Settings::default() };
        let sent = Settings { size: 9999, opacity: 1, time_ms: 0, ..Settings::default() };
        let got = current.replaced_by(sent);
        assert_eq!((got.size, got.opacity, got.time_ms), (200, 30, 500));
        assert_eq!(got.positions, current.positions);
    }

    #[test]
    fn save_then_load() {
        let dir = std::env::temp_dir().join(format!("snap-settings-{}", std::process::id()));
        let path = dir.join("settings.json");
        let mut s =
            Settings { lang: Lang::En, accent: Some([1, 2, 3]), size: 120, ..Settings::default() };
        s.positions.insert("mon".into(), Place { anchor: Anchor::TopLeft, dx: 5, dy: -6 });
        save(&path, &s).unwrap();
        save(&path, &s).unwrap(); // over an existing file too
        assert_eq!(load(&path), s);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
