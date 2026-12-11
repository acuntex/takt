//! Small white, anti-aliased pictures the renderer tints: the dock's panel, buttons and icons.
//!
//! Every shape is a coverage test sampled 4x4 per pixel, like `art::triangle`; the colour and the
//! alpha come from the draw call, so one texture serves every palette.

use crate::pixels::Rgba;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Play,
    Pause,
    Next,
    Prev,
}

/// Renders `inside(x, y)` over `width` x `height` pixels, with `x` and `y` in pixels.
fn render(width: u32, height: u32, inside: impl Fn(f32, f32) -> bool) -> Rgba {
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let mut hits = 0_u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let (fx, fy) = (
                        x as f32 + (sx as f32 + 0.5) / 4.0,
                        y as f32 + (sy as f32 + 0.5) / 4.0,
                    );
                    hits += u32::from(inside(fx, fy));
                }
            }
            data.extend([255, 255, 255, (hits * 255 / 16) as u8]);
        }
    }
    Rgba {
        width,
        height,
        data,
    }
}

/// A rectangle with rounded corners.
pub fn rounded(width: u32, height: u32, radius: f32) -> Rgba {
    let (w, h) = (width as f32, height as f32);
    let r = radius.min(w / 2.0).min(h / 2.0);
    render(width, height, |x, y| {
        let dx = (r - x).max(x - (w - r)).max(0.0);
        let dy = (r - y).max(y - (h - r)).max(0.0);
        dx * dx + dy * dy <= r * r
    })
}

/// A filled circle.
pub fn disc(diameter: u32) -> Rgba {
    ring(diameter, diameter as f32 / 2.0)
}

/// A circle outline `thickness` pixels wide; a thickness of the radius or more is a disc.
pub fn ring(diameter: u32, thickness: f32) -> Rgba {
    let r = diameter as f32 / 2.0;
    render(diameter, diameter, |x, y| {
        let d2 = (x - r) * (x - r) + (y - r) * (y - r);
        let inner = (r - thickness).max(0.0);
        d2 <= r * r && d2 >= inner * inner
    })
}

/// A transport icon filling a square of `side` pixels.
pub fn icon(icon: Icon, side: u32) -> Rgba {
    let s = side as f32;
    render(side, side, |x, y| {
        let (u, v) = (x / s, y / s);
        // A triangle from the flat edge `from` to the apex `to`, 0.7 high at its base.
        let triangle = |from: f32, to: f32| {
            let along = (u - from) / (to - from);
            (0.0..=1.0).contains(&along) && (v - 0.5).abs() <= 0.35 * (1.0 - along)
        };
        let bar = |left: f32, right: f32| u >= left && u <= right && (0.15..=0.85).contains(&v);
        match icon {
            Icon::Play => triangle(0.2, 0.85),
            Icon::Pause => bar(0.2, 0.42) || bar(0.58, 0.8),
            Icon::Next => triangle(0.12, 0.7) || bar(0.74, 0.88),
            Icon::Prev => triangle(0.88, 0.3) || bar(0.12, 0.26),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(image: &Rgba, x: u32, y: u32) -> u8 {
        image.data[((y * image.width + x) * 4 + 3) as usize]
    }

    #[test]
    fn a_disc_is_solid_inside_clear_outside_and_soft_at_the_edge() {
        let disc = disc(40);
        assert_eq!(alpha(&disc, 20, 20), 255);
        assert_eq!(alpha(&disc, 0, 0), 0);
        let soft = disc
            .data
            .chunks(4)
            .filter(|p| p[3] > 0 && p[3] < 255)
            .count();
        assert!(soft > 20, "{soft} soft pixels on the rim");
    }

    #[test]
    fn a_ring_has_a_hole() {
        let ring = ring(40, 4.0);
        assert_eq!(alpha(&ring, 20, 20), 0);
        assert_eq!(alpha(&ring, 20, 1), 255);
    }

    #[test]
    fn a_rounded_rectangle_has_clear_corners_and_a_solid_body() {
        let panel = rounded(100, 60, 20.0);
        assert_eq!(alpha(&panel, 0, 0), 0);
        assert_eq!(alpha(&panel, 99, 59), 0);
        assert_eq!(alpha(&panel, 50, 30), 255);
        assert_eq!(alpha(&panel, 50, 0), 255, "the straight edge is square");
    }

    #[test]
    fn the_shapes_are_white_so_the_draw_call_can_tint_them() {
        let pixel = &disc(10).data[(5 * 10 + 5) * 4..][..4];
        assert_eq!(pixel, [255, 255, 255, 255]);
    }

    #[test]
    fn previous_mirrors_next() {
        let (next, prev) = (icon(Icon::Next, 40), icon(Icon::Prev, 40));
        for y in 0..40 {
            for x in 0..40 {
                let a = i32::from(alpha(&next, x, y));
                let b = i32::from(alpha(&prev, 39 - x, y));
                assert!((a - b).abs() <= 40, "({x},{y}) {a} {b}");
            }
        }
    }

    #[test]
    fn pause_has_two_bars_with_a_gap_and_play_points_right() {
        let pause = icon(Icon::Pause, 40);
        assert_eq!(alpha(&pause, 12, 20), 255);
        assert_eq!(alpha(&pause, 20, 20), 0);
        assert_eq!(alpha(&pause, 28, 20), 255);
        let play = icon(Icon::Play, 40);
        assert_eq!(alpha(&play, 12, 20), 255);
        assert_eq!(
            alpha(&play, 12, 3),
            0,
            "narrow at the top near the apex side"
        );
        assert!(alpha(&play, 32, 20) > 0 && alpha(&play, 32, 8) == 0);
    }
}
