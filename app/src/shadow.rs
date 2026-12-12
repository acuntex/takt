//! The soft shadow behind the cover, as a number: the room shader computes it per pixel, in the
//! same float pass as the picture, so the one dither covers it (a separate blended layer would
//! round `room * (1 - a)` to 8 bits without any noise, and show rings around the cover).

use crate::draw::{Block, Rect, HEIGHT, WIDTH};

/// The shadow's box on the 1920 x 1080 screen: left, top, width, height in pixels.
pub const BOX: [f32; 4] = [80.0, 150.0, 740.0, 740.0];
/// How dark the shadow is in its middle.
pub const DEPTH: f32 = 0.75;

#[cfg(test)]
/// The shadow's alpha at (u, v) inside its box, both 0 to 1: `DEPTH` in the middle, rising over
/// the outer quarter of each side with a smoothstep, nothing at the edge. (The room shader holds
/// the same formula.)
pub fn alpha(u: f32, v: f32) -> f32 {
    let edge = |t: f32| {
        let t = (t * 4.0).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    DEPTH * edge(u.min(1.0 - u)) * edge(v.min(1.0 - v))
}

/// The shadow's box in uv of the whole screen (left, top, width, height) and its opacity factor
/// where the idle look has moved the cover's block: the shadow goes with the cover.
pub fn placed(block: Option<Block>) -> ([f32; 4], f32) {
    let [x, y, w, h] = BOX;
    let rect = Rect { x, y, w, h };
    let (rect, alpha) = match block {
        Some(block) => (block.apply(rect), block.alpha),
        None => (rect, 1.0),
    };
    (
        [
            rect.x / WIDTH as f32,
            rect.y / HEIGHT as f32,
            rect.w / WIDTH as f32,
            rect.h / HEIGHT as f32,
        ],
        alpha,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shadow_is_nothing_at_the_edge_and_full_from_a_quarter_in() {
        assert_eq!(alpha(0.0, 0.5), 0.0);
        assert_eq!(alpha(0.5, 1.0), 0.0);
        assert!((alpha(0.25, 0.5) - DEPTH).abs() < 1e-6);
        assert!((alpha(0.5, 0.5) - DEPTH).abs() < 1e-6);
        assert!((alpha(0.75, 0.75) - DEPTH).abs() < 1e-6);
    }

    #[test]
    fn the_shadow_rises_smoothly_and_the_same_from_every_side() {
        let mut last = 0.0;
        for step in 0..=250 {
            let a = alpha(step as f32 / 1000.0, 0.5);
            assert!(a >= last, "step {step}");
            assert!(a - last < 0.01, "step {step} jumps by {}", a - last);
            last = a;
        }
        assert!((alpha(0.1, 0.5) - alpha(0.9, 0.5)).abs() < 1e-6);
        assert!((alpha(0.5, 0.1) - alpha(0.5, 0.9)).abs() < 1e-6);
        // The halfway of the rise is half the depth.
        assert!((alpha(0.125, 0.5) - DEPTH / 2.0).abs() < 1e-6);
    }

    #[test]
    fn the_box_sits_around_the_cover() {
        let [x, y, w, h] = BOX;
        assert_eq!((x, y, w, h), (150.0 - 70.0, 190.0 - 40.0, 740.0, 740.0));
        let (uv, alpha) = placed(None);
        assert!((uv[0] - x / 1920.0).abs() < 1e-6 && (uv[3] - h / 1080.0).abs() < 1e-6);
        // Every component is a fraction of the screen: the width by 1920, the height by 1080.
        assert!((uv[1] - y / 1080.0).abs() < 1e-6, "{}", uv[1]);
        assert!((uv[2] - w / 1920.0).abs() < 1e-6, "{}", uv[2]);
        assert_eq!(alpha, 1.0);
    }

    #[test]
    fn the_shadow_goes_with_the_cover_when_the_idle_look_moves_it() {
        let block = Block {
            scale: 0.5,
            dx: 300.0,
            dy: -100.0,
            alpha: 0.4,
        };
        let (uv, alpha) = placed(Some(block));
        let rest = placed(None).0;
        assert!((uv[2] - rest[2] * 0.5).abs() < 1e-6, "half as wide");
        assert!((uv[3] - rest[3] * 0.5).abs() < 1e-6);
        // The box's centre moves like the cover's: about the screen's centre, then by the drift.
        let centre = |b: [f32; 4]| ((b[0] + b[2] / 2.0) * 1920.0, (b[1] + b[3] / 2.0) * 1080.0);
        let (rx, ry) = centre(rest);
        let (x, y) = centre(uv);
        assert!(
            (x - (960.0 + (rx - 960.0) * 0.5 + 300.0)).abs() < 0.01,
            "{x}"
        );
        assert!(
            (y - (540.0 + (ry - 540.0) * 0.5 - 100.0)).abs() < 0.01,
            "{y}"
        );
        assert_eq!(alpha, 0.4);
    }
}
