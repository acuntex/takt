#![allow(dead_code)] // until the stage draws it (this branch, task 6)
//! The floor below the plane: the whole width always, and the played part lighter up to the
//! progress edge, which crosses the screen once per track.

use super::layout::Layout;
use crate::draw::{Rect, HEIGHT, WIDTH};

/// The whole floor and its played part.
pub fn rects(layout: Layout, progress: f32) -> (Rect, Rect) {
    let (w, h) = (WIDTH as f32, HEIGHT as f32);
    let top = layout.plane();
    let floor = Rect {
        x: 0.0,
        y: top,
        w,
        h: h - top,
    };
    let edge = layout.x(w * progress.clamp(0.0, 1.0)).clamp(0.0, w);
    (floor, Rect { w: edge, ..floor })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plane::layout::DRIFT;

    #[test]
    fn the_floor_covers_the_width_at_every_drift() {
        let (w, h) = (WIDTH as f32, HEIGHT as f32);
        for (dx, dy) in [(-DRIFT.0, -DRIFT.1), (0.0, 0.0), (DRIFT.0, DRIFT.1)] {
            let layout = Layout { dx, dy };
            for progress in [0.0, 0.5, 1.0] {
                let (floor, played) = rects(layout, progress);
                assert_eq!((floor.x, floor.w), (0.0, w));
                assert_eq!(floor.y, layout.plane());
                assert_eq!(floor.y + floor.h, h);
                assert_eq!((played.x, played.y, played.h), (floor.x, floor.y, floor.h));
                let edge = (w * progress + dx).clamp(0.0, w);
                assert_eq!(played.w, edge, "progress {progress} drift {dx}");
            }
        }
    }

    #[test]
    fn the_edge_moves_with_the_stage_and_never_leaves_the_screen() {
        let left = Layout {
            dx: -DRIFT.0,
            dy: 0.0,
        };
        let right = Layout {
            dx: DRIFT.0,
            dy: 0.0,
        };
        assert!(rects(left, 0.5).1.w < rects(right, 0.5).1.w);
        assert_eq!(rects(right, 1.0).1.w, WIDTH as f32);
        assert_eq!(rects(left, 0.0).1.w, 0.0);
        assert_eq!(rects(right, 2.0).1.w, WIDTH as f32);
    }
}
