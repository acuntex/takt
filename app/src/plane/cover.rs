//! The cover: a square standing on the plane at the left. Without artwork a sleeve stands there:
//! a flat field with a wedge rising to the right (the initials come with the track change).

use super::layout::Layout;
use crate::batch::Batch;
use crate::draw::{tint, Rect};

pub const SIDE: f32 = 560.0;
/// The cover's left edge at rest.
pub const X: f32 = 96.0;
/// How far the sky's dots keep from the cover.
const CLEAR: f32 = 8.0;
/// The sleeve's wedge rises to this share of its height at the right.
pub const WEDGE: f32 = 0.65;
/// The sleeve's field and wedge, as brightness Y.
pub const SLEEVE_Y: f32 = 62.0;
pub const WEDGE_Y: f32 = 90.0;

/// Where the cover stands.
pub fn rect(layout: Layout) -> Rect {
    Rect {
        x: layout.x(X),
        y: layout.plane() - SIDE,
        w: SIDE,
        h: SIDE,
    }
}

/// Clears the sky's dots from around the cover, in the sky's colour.
pub fn cut_out(batch: &mut Batch, layout: Layout, sky: [u8; 3]) {
    batch.rect(rect(layout), CLEAR, tint(sky, 1.0));
}

/// The sleeve: its field and the wedge's corners.
pub fn sleeve(layout: Layout) -> (Rect, [(f32, f32); 3]) {
    let r = rect(layout);
    let (left, right, bottom) = (r.x, r.x + r.w, r.y + r.h);
    (
        r,
        [
            (left, bottom),
            (right, bottom),
            (right, bottom - WEDGE * r.h),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cover_stands_on_the_plane() {
        let layout = Layout { dx: 12.0, dy: -5.0 };
        let r = rect(layout);
        assert_eq!(r.y + r.h, layout.plane());
        assert_eq!(r.x, X + 12.0);
        assert_eq!((r.w, r.h), (SIDE, SIDE));
    }

    #[test]
    fn the_wedge_rises_to_the_right_within_the_sleeve() {
        let (field, [a, b, c]) = sleeve(Layout { dx: 0.0, dy: 0.0 });
        let inside = |(x, y): (f32, f32)| {
            x >= field.x && x <= field.x + field.w && y >= field.y && y <= field.y + field.h
        };
        assert!([a, b, c].into_iter().all(inside));
        // Flat at the bottom, high at the right.
        assert_eq!(a.1, b.1);
        assert!(c.1 < b.1 && c.0 == b.0);
        assert!(c.1 > field.y, "the wedge does not reach the top");
        assert_eq!(b.1 - c.1, WEDGE * SIDE);
    }

    #[test]
    fn the_cut_out_keeps_its_distance_around_the_cover() {
        use crate::batch::tests::{coverage, top};
        let layout = Layout { dx: -9.0, dy: 4.0 };
        let mut batch = Batch::default();
        cut_out(&mut batch, layout, [10, 20, 30]);
        let r = rect(layout);
        let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        for (by, share) in [(CLEAR - 1.0, 1.0), (CLEAR + 1.0, 0.0)] {
            let reach = SIDE / 2.0 + by;
            for at in [
                (x - reach, y),
                (x + reach, y),
                (x, y - reach),
                (x - reach, r.y),
                (r.x + r.w, y - reach),
            ] {
                assert_eq!(coverage(&batch, at), share, "{at:?} by {by}");
            }
        }
        assert_eq!(top(&batch, (x, y)), Some([10, 20, 30, 255]));
    }
}
