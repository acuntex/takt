//! The cover's sway as geometry: a rectangle turned about a pivot, as the four corners of a
//! triangle strip with their texture coordinates. The corners are padded by a pixel or two so the
//! shader can fade the rectangle's own edge over a pixel (a rotated hard edge would be jagged);
//! the texture coordinates run past 0 and 1 by the same share, and the shader clamps them.

// The renderer's tilted draw uses these once the scene passes a tilt.
use crate::draw::Rect;

/// How far the quad reaches past the rectangle, in pixels, for the edge to fade in.
pub const PAD: f32 = 2.0;

/// Position (x, y in pixels) and texture coordinate (u, v) of one corner.
pub type Corner = [f32; 4];

/// The corners (top left, top right, bottom left, bottom right) of `rect` grown by `pad`, turned
/// clockwise by `degrees` about `pivot`.
pub fn quad(rect: Rect, pivot: (f32, f32), degrees: f32, pad: f32) -> [Corner; 4] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let turn = |x: f32, y: f32| {
        let (dx, dy) = (x - pivot.0, y - pivot.1);
        (pivot.0 + dx * cos - dy * sin, pivot.1 + dx * sin + dy * cos)
    };
    let (u, v) = (pad / rect.w, pad / rect.h);
    let (x0, y0, x1, y1) = (
        rect.x - pad,
        rect.y - pad,
        rect.x + rect.w + pad,
        rect.y + rect.h + pad,
    );
    let corner = |x: f32, y: f32, tu: f32, tv: f32| {
        let (px, py) = turn(x, y);
        [px, py, tu, tv]
    };
    [
        corner(x0, y0, -u, -v),
        corner(x1, y0, 1.0 + u, -v),
        corner(x0, y1, -u, 1.0 + v),
        corner(x1, y1, 1.0 + u, 1.0 + v),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const COVER: Rect = Rect {
        x: 150.0,
        y: 190.0,
        w: 600.0,
        h: 600.0,
    };

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn without_a_turn_the_quad_is_the_rectangle_grown_by_the_pad() {
        let q = quad(COVER, (450.0, 790.0), 0.0, 2.0);
        assert!(near(q[0][0], 148.0) && near(q[0][1], 188.0));
        assert!(near(q[3][0], 752.0) && near(q[3][1], 792.0));
        assert!(near(q[0][2], -2.0 / 600.0) && near(q[3][3], 1.0 + 2.0 / 600.0));
    }

    #[test]
    fn the_pivot_stays_put_and_a_positive_turn_is_clockwise() {
        let pivot = (450.0, 790.0);
        let q = quad(COVER, pivot, 0.75, 0.0);
        // The bottom centre is the middle of the bottom edge: it does not move.
        let (bx, by) = ((q[2][0] + q[3][0]) / 2.0, (q[2][1] + q[3][1]) / 2.0);
        assert!(near(bx, 450.0) && near(by, 790.0), "{bx} {by}");
        // Clockwise on a y-down screen: the top edge goes right.
        assert!(q[0][0] > 150.0 && q[1][0] > 750.0, "{q:?}");
        // The top corners move by about 600 x sin(0.75 deg) = 7.9 px, the bottom ones by 3.9.
        assert!((q[0][0] - 150.0 - 7.85).abs() < 0.1, "{}", q[0][0]);
        assert!((q[2][0] - 150.0 - 0.0).abs() < 4.0);
    }

    #[test]
    fn a_quarter_turn_swaps_the_sides() {
        let q = quad(
            Rect {
                x: -1.0,
                y: -2.0,
                w: 2.0,
                h: 4.0,
            },
            (0.0, 0.0),
            90.0,
            0.0,
        );
        // The top left (-1, -2) goes to (2, -1) on a clockwise quarter turn.
        assert!(near(q[0][0], 2.0) && near(q[0][1], -1.0), "{:?}", q[0]);
        // Texture coordinates stay with their corners.
        assert_eq!((q[0][2], q[0][3]), (0.0, 0.0));
        assert_eq!((q[3][2], q[3][3]), (1.0, 1.0));
    }

    #[test]
    fn every_corner_carries_its_own_padded_position_and_texture_coordinate() {
        // A rectangle that is not square, padded by 1 px, turned a quarter about the origin.
        let rect = Rect {
            x: -2.0,
            y: -1.0,
            w: 4.0,
            h: 2.0,
        };
        let q = quad(rect, (0.0, 0.0), 90.0, 1.0);
        // The padded corners are (-3, -2), (3, -2), (-3, 2), (3, 2); a clockwise quarter turn on
        // a y-down screen sends (x, y) to (-y, x).
        let want = [
            [2.0, -3.0, -0.25, -0.5],
            [2.0, 3.0, 1.25, -0.5],
            [-2.0, -3.0, -0.25, 1.5],
            [-2.0, 3.0, 1.25, 1.5],
        ];
        for (corner, want) in q.iter().zip(want) {
            for (got, want) in corner.iter().zip(want) {
                assert!(near(*got, want), "{q:?}");
            }
        }
    }
}
