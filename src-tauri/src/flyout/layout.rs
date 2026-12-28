//! Where things are in the media flyout, in DIPs. Drawing and clicks share these areas.
pub use crate::canvas::Area;
use crate::keys::Action;
use crate::settings::Layout;
use std::time::Duration;

pub const PAD: f32 = 16.0;
pub const ROW: f32 = 48.0;

/// What the mouse can use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Button(Action),
    Volume,
    Progress,
    /// Opens and closes the list of programs.
    Expand,
    /// By place in the whole list, not among the visible rows.
    AppVolume(usize),
    AppMute(usize),
    /// Beside a list with more programs than fit.
    Scroll,
}

pub struct MediaLayout {
    pub size: (f32, f32),
    pub cover: Area,
    pub title: Area,
    pub artist: Area,
    /// Same order as BUTTONS.
    pub buttons: [Area; 3],
    pub progress: Option<Area>,
}

pub const BUTTONS: [Action; 3] = [Action::Prev, Action::PlayPause, Action::Next];

fn row(x: f32, y: f32, side: f32, gap: f32) -> [Area; 3] {
    [0.0, 1.0, 2.0].map(|n| Area { x: x + n * (side + gap), y, w: side, h: side })
}

/// `progress`: the player tells how long the track is.
pub fn media(layout: Layout, progress: bool) -> MediaLayout {
    let more = if progress { 24.0 } else { 0.0 };
    match layout {
        Layout::Compact => MediaLayout {
            size: (380.0, 80.0 + more),
            cover: Area { x: 12.0, y: 12.0, w: 56.0, h: 56.0 },
            title: Area { x: 80.0, y: 18.0, w: 172.0, h: 22.0 },
            artist: Area { x: 80.0, y: 40.0, w: 172.0, h: 20.0 },
            buttons: row(260.0, 24.0, 32.0, 6.0),
            progress: progress.then_some(Area { x: 12.0, y: 76.0, w: 356.0, h: 18.0 }),
        },
        Layout::Large => MediaLayout {
            size: (300.0, 390.0 + more),
            cover: Area { x: 12.0, y: 12.0, w: 276.0, h: 276.0 },
            title: Area { x: 16.0, y: 296.0, w: 268.0, h: 22.0 },
            artist: Area { x: 16.0, y: 318.0, w: 268.0, h: 20.0 },
            buttons: row(84.0, 344.0 + more, 36.0, 12.0),
            progress: progress.then_some(Area { x: 16.0, y: 344.0, w: 268.0, h: 18.0 }),
        },
    }
}

/// Where the volume bar takes clicks: as wide as the bar, but taller. `top`: of the volume row.
pub fn volume_bar(top: f32, width: f32) -> Area {
    Area { x: PAD + 32.0, y: top + ROW / 2.0 - 12.0, w: width - 2.0 * PAD - 100.0, h: 24.0 }
}

/// The arrow at the end of the volume row.
pub fn expand(top: f32, width: f32) -> Area {
    Area { x: width - PAD - 20.0, y: top + ROW / 2.0 - 12.0, w: 24.0, h: 24.0 }
}

pub const MIXER_ROWS: usize = 6;
pub const APP_ROW: f32 = 40.0;
/// Between the volume row and the first program, line included.
pub const MIXER_TOP: f32 = 5.0;

/// Height of the whole list. An empty one still says so.
pub fn mixer_height(count: usize) -> f32 {
    MIXER_TOP + count.clamp(1, MIXER_ROWS) as f32 * APP_ROW + 4.0
}

/// What can be clicked in the list. `top`: of the list; `first`: the first visible program.
pub fn mixer(top: f32, width: f32, count: usize, first: usize) -> Vec<(Target, Area)> {
    let h = MIXER_ROWS as f32 * APP_ROW;
    let mark = Area { x: width - PAD, y: top + MIXER_TOP, w: PAD, h };
    let rows = (first..count).take(MIXER_ROWS).enumerate();
    rows.flat_map(|(row, n)| {
        let y = top + MIXER_TOP + row as f32 * APP_ROW;
        let icon = Area { x: PAD - 6.0, y: y + 6.0, w: 28.0, h: 28.0 };
        let bar = Area { x: 144.0, y: y + 8.0, w: width - 144.0 - PAD - 40.0, h: 24.0 };
        [(Target::AppMute(n), icon), (Target::AppVolume(n), bar)]
    })
    .chain((count > MIXER_ROWS).then_some((Target::Scroll, mark)))
    .collect()
}

/// The first visible program after moving by `lines`. The last page is always full.
pub fn scroll(first: usize, count: usize, lines: i32) -> usize {
    first.saturating_add_signed(lines as isize).min(count.saturating_sub(MIXER_ROWS))
}

/// The first visible program when the pointer is this far down the scroll mark, from 0 to 1.
pub fn scroll_to(fraction: f32, count: usize) -> usize {
    let at = (fraction * count as f32) as usize;
    scroll(at.saturating_sub(MIXER_ROWS / 2), count, 0)
}

/// The bar between the two times.
pub fn progress_bar(progress: Area, duration: Duration) -> Area {
    // "1:02:03" needs more room than "1:23".
    let side = if duration.as_secs() >= 3600 { 52.0 } else { 36.0 };
    Area { x: progress.x + side, w: progress.w - 2.0 * side, ..progress }
}

/// `at` in pixels from the top left of the flyout.
pub fn hit(targets: &[(Target, Area)], scale: f32, at: (i32, i32)) -> Option<(Target, Area)> {
    let (x, y) = (at.0 as f32 / scale, at.1 as f32 / scale);
    let inside = |a: &Area| x >= a.x && x < a.x + a.w && y >= a.y && y < a.y + a.h;
    targets.iter().find(|(_, a)| inside(a)).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [(Layout, bool); 4] = [
        (Layout::Compact, false),
        (Layout::Compact, true),
        (Layout::Large, false),
        (Layout::Large, true),
    ];

    fn center(r: Area) -> (i32, i32) {
        ((r.x + r.w / 2.0).round() as i32, (r.y + r.h / 2.0).round() as i32)
    }

    fn buttons(m: &MediaLayout) -> Vec<(Target, Area)> {
        BUTTONS.map(Target::Button).into_iter().zip(m.buttons).collect()
    }

    #[test]
    fn a_place_on_a_bar_is_a_fraction_of_it() {
        let bar = Area { x: 50.0, y: 0.0, w: 200.0, h: 24.0 };
        assert_eq!(bar.fraction(210, 1.0), 0.8);
        assert_eq!(bar.fraction(420, 2.0), 0.8);
        assert_eq!(bar.fraction(50, 1.0), 0.0);
        // Dragging goes on outside the bar, and outside the window.
        assert_eq!(bar.fraction(-300, 1.0), 0.0);
        assert_eq!(bar.fraction(900, 1.0), 1.0);
    }

    #[test]
    fn six_rows_at_a_time_and_every_program_can_be_reached() {
        let shown = |first| {
            let all = mixer(48.0, 280.0, 9, first).into_iter();
            let bars = all.filter_map(|(t, _)| match t {
                Target::AppVolume(n) => Some(n),
                _ => None,
            });
            bars.collect::<Vec<_>>()
        };
        assert_eq!(shown(0), [0, 1, 2, 3, 4, 5]);
        assert_eq!(shown(3), [3, 4, 5, 6, 7, 8]);
        assert_eq!(scroll(0, 9, -3), 0);
        assert_eq!(scroll(2, 9, 5), 3); // the last page is full
        assert_eq!(scroll(3, 4, 0), 0); // programs closed meanwhile
    }

    #[test]
    fn a_long_list_moves_without_a_wheel() {
        let mark = |count| mixer(48.0, 280.0, count, 0).into_iter().find(|t| t.0 == Target::Scroll);
        assert!(mark(6).is_none());
        let area = mark(9).unwrap().1;
        assert_eq!((area.y, area.h), (48.0 + MIXER_TOP, 6.0 * APP_ROW));
        assert_eq!([0.0, 0.5, 1.0].map(|f| scroll_to(f, 9)), [0, 1, 3]);
        assert_eq!([0.0, 0.5, 1.0].map(|f| scroll_to(f, 20)), [0, 7, 14]);
        assert_eq!(scroll_to(1.0, 4), 0); // programs closed meanwhile
    }

    #[test]
    fn buttons_answer_at_their_center_at_every_size() {
        for (layout, progress) in ALL {
            let m = media(layout, progress);
            for scale in [0.75, 1.0, 2.0] {
                for (area, action) in m.buttons.iter().zip(BUTTONS) {
                    let (x, y) = center(*area);
                    let at = ((x as f32 * scale) as i32, (y as f32 * scale) as i32);
                    let found = hit(&buttons(&m), scale, at).map(|t| t.0);
                    let wanted = Some(Target::Button(action));
                    assert_eq!(found, wanted, "{layout:?} {progress} {scale}");
                }
            }
        }
    }

    #[test]
    fn everything_else_is_not_a_button() {
        for (layout, progress) in ALL {
            let m = media(layout, progress);
            assert_eq!(hit(&buttons(&m), 1.0, center(m.cover)), None);
            let gap = (m.buttons[0].x + m.buttons[0].w + m.buttons[1].x) / 2.0;
            assert_eq!(hit(&buttons(&m), 1.0, (gap as i32, center(m.buttons[0]).1)), None);
            assert_eq!(hit(&buttons(&m), 1.0, (-5, -5)), None);
        }
    }

    #[test]
    fn progress_has_its_place_only_when_known() {
        for layout in [Layout::Compact, Layout::Large] {
            assert!(media(layout, false).progress.is_none());
            assert!(media(layout, true).progress.is_some());
            assert!(media(layout, true).size.1 > media(layout, false).size.1);
        }
    }

    #[test]
    fn nothing_overlaps_or_leaves_the_flyout() {
        for (layout, progress) in ALL {
            let m = media(layout, progress);
            let mut all = vec![m.cover, m.title, m.artist];
            all.extend(m.buttons);
            all.extend(m.progress);
            for (i, a) in all.iter().enumerate() {
                assert!(a.x >= 0.0 && a.y >= 0.0 && a.x + a.w <= m.size.0 && a.y + a.h <= m.size.1);
                for b in &all[i + 1..] {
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
