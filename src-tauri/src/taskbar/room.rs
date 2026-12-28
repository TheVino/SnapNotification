//! Where the widget goes: beside the Windows Widgets button (weather), or at the left end.
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, Variant::VARIANT},
        UI::{Accessibility::*, HiDpi::*, WindowsAndMessaging::*},
    },
    core::*,
};

/// What takes space in the taskbar, in pixels from its left end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    /// Left and right of the Windows Widgets button, if there is one.
    pub widgets: Option<(i32, i32)>,
    /// Left of the Start button.
    pub start: i32,
}

/// The left edge for a widget of this width, with `gap` free on both sides. None: no room.
pub fn spot(widgets: Option<(i32, i32)>, start: i32, width: i32, gap: i32) -> Option<i32> {
    let left = widgets.filter(|w| w.0 < start).map_or(0, |w| w.1) + gap;
    (left + width + gap <= start).then_some(left)
}

/// Asks Explorer through UI Automation. Only for a thread without windows: Explorer may need an
/// answer from ours first.
pub fn ask() -> Result<Room> {
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let tray = FindWindowW(w!("Shell_TrayWnd"), None)?;
        let layer = w!("Windows.UI.Composition.DesktopWindowContentBridge");
        let layer = FindWindowExW(Some(tray), None, layer, None)?;
        let ui: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let root = ui.ElementFromHandle(layer)?;
        let mut bar = RECT::default();
        GetWindowRect(tray, &mut bar)?;
        let find = |id: &str| -> Result<(i32, i32)> {
            let is = ui.CreatePropertyCondition(UIA_AutomationIdPropertyId, &VARIANT::from(id))?;
            let r = root.FindFirst(TreeScope_Descendants, &is)?.CurrentBoundingRectangle()?;
            Ok((r.left - bar.left, r.right - bar.left))
        };
        let widgets = match find("WidgetsButton") {
            Ok(button) => Some(button),
            // "Nothing found" is a success without an element.
            Err(e) if e.code().is_ok() => None,
            Err(e) => return Err(e),
        };
        Ok(Room { widgets, start: find("StartButton")?.0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beside_the_windows_button_or_at_the_left() {
        assert_eq!(spot(Some((6, 158)), 882, 300, 8), Some(166));
        assert_eq!(spot(None, 882, 300, 8), Some(8));
    }
    #[test]
    fn never_over_a_button() {
        assert_eq!(spot(Some((6, 158)), 466, 300, 8), None);
        assert_eq!(spot(Some((6, 158)), 474, 300, 8), Some(166)); // the gap on both sides, exactly
        assert_eq!(spot(None, 0, 300, 8), None); // icons at the left
    }
    #[test]
    fn a_windows_button_on_the_other_side_is_not_in_the_way() {
        assert_eq!(spot(Some((2000, 2150)), 882, 300, 8), Some(8));
    }

    /// Not a check, a way to look at the real taskbar.
    #[test]
    #[ignore]
    fn look_for_room() {
        println!("{:?}", ask().map_err(|e| e.message()));
    }
}
