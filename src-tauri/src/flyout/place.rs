//! Position math, in physical pixels.
use crate::settings::{Anchor, Place, Settings};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub l: i32,
    pub t: i32,
    pub r: i32,
    pub b: i32,
}

/// Like Windows: bottom center, just above the taskbar.
pub const DEFAULT: Place = Place { anchor: Anchor::BottomCenter, dx: 0, dy: -12 };

/// Column and row, each 0 to 2.
const ANCHORS: [(Anchor, i32, i32); 9] = [
    (Anchor::TopLeft, 0, 0),
    (Anchor::TopCenter, 1, 0),
    (Anchor::TopRight, 2, 0),
    (Anchor::MiddleLeft, 0, 1),
    (Anchor::Center, 1, 1),
    (Anchor::MiddleRight, 2, 1),
    (Anchor::BottomLeft, 0, 2),
    (Anchor::BottomCenter, 1, 2),
    (Anchor::BottomRight, 2, 2),
];

fn base(work: Rect, size: (i32, i32), (col, row): (i32, i32)) -> (i32, i32) {
    (work.l + (work.r - work.l - size.0) * col / 2, work.t + (work.b - work.t - size.1) * row / 2)
}

/// Top-left corner for a flyout of this size. Always inside the work area.
pub fn place(work: Rect, size: (i32, i32), p: &Place) -> (i32, i32) {
    let (_, col, row) = *ANCHORS.iter().find(|a| a.0 == p.anchor).expect("all nine are listed");
    let (x, y) = base(work, size, (col, row));
    (
        x.saturating_add(p.dx).min(work.r - size.0).max(work.l),
        y.saturating_add(p.dy).min(work.b - size.1).max(work.t),
    )
}

/// The scale, or less when a flyout of `size` DIPs would not fit in the work area.
pub fn fit(work: Rect, size: (f32, f32), scale: f32) -> f32 {
    scale.min((work.r - work.l) as f32 / size.0).min((work.b - work.t) as f32 / size.1)
}

pub fn monitor_place(s: &Settings, monitor: &str) -> Place {
    s.positions.get(monitor).copied().unwrap_or(DEFAULT)
}

/// The place that brings the flyout back to `pos`, from the nearest anchor.
pub fn to_place(work: Rect, size: (i32, i32), pos: (i32, i32)) -> Place {
    let places = ANCHORS.iter().map(|&(anchor, col, row)| {
        let (x, y) = base(work, size, (col, row));
        Place { anchor, dx: pos.0 - x, dy: pos.1 - y }
    });
    places.min_by_key(|p| p.dx.abs() + p.dy.abs()).expect("nine anchors")
}

#[cfg(test)]
mod tests {
    use super::*;
    use Anchor::*;

    const WORK: Rect = Rect { l: 0, t: 0, r: 1920, b: 1040 };
    const LEFT: Rect = Rect { l: -2560, t: -200, r: 0, b: 1200 };
    const SIZE: (i32, i32) = (300, 60);

    #[test]
    fn default_is_bottom_center_above_the_taskbar() {
        assert_eq!(place(WORK, SIZE, &DEFAULT), (810, 1040 - 60 - 12));
        assert_eq!(place(LEFT, SIZE, &DEFAULT), (-1430, 1200 - 60 - 12));
    }

    #[test]
    fn always_fully_inside_the_work_area() {
        for work in [WORK, LEFT] {
            for (dx, dy) in [(5000, 5000), (-5000, -5000)] {
                let (x, y) = place(work, SIZE, &Place { anchor: Center, dx, dy });
                assert!(x >= work.l && y >= work.t && x + SIZE.0 <= work.r && y + SIZE.1 <= work.b);
            }
        }
    }

    #[test]
    fn a_flyout_too_large_for_the_monitor_shrinks_until_it_fits() {
        let small = Rect { l: 100, t: 0, r: 1466, b: 720 };
        assert_eq!(fit(small, (300.0, 450.0), 2.0), 1.6);
        assert_eq!(fit(small, (1366.0, 80.0), 2.0), 1.0);
        assert_eq!(fit(WORK, (300.0, 450.0), 2.0), 2.0);
    }

    #[test]
    fn larger_than_the_work_area_keeps_its_top_left_visible() {
        assert_eq!(place(WORK, (3000, 2000), &DEFAULT), (0, 0));
    }

    #[test]
    fn dragging_keeps_the_nearest_anchor() {
        for (pos, anchor) in [
            ((10, 20), TopLeft),
            ((1600, 970), BottomRight),
            ((800, 500), Center),
            ((20, 500), MiddleLeft),
        ] {
            let p = to_place(WORK, SIZE, pos);
            assert_eq!(p.anchor, anchor);
            assert_eq!(place(WORK, SIZE, &p), pos);
        }
    }

    #[test]
    fn each_monitor_has_its_own_place() {
        let spot = Place { anchor: TopLeft, dx: 3, dy: 4 };
        let s = Settings { positions: [("left".to_string(), spot)].into(), ..Settings::default() };
        assert_eq!(monitor_place(&s, "left"), spot);
        assert_eq!(monitor_place(&s, "right"), DEFAULT);
    }
}
