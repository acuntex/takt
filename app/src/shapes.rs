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
    /// The TV volume chip: a speaker with sound waves, and the same crossed out.
    Speaker,
    SpeakerMuted,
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

/// A white picture with no coverage at all.
fn blank(width: u32, height: u32) -> Rgba {
    let data = [255, 255, 255, 0].repeat((width * height) as usize);
    Rgba {
        width,
        height,
        data,
    }
}

/// The halo of a hit: a 4 px outline just outside a rounded square of `side` pixels (corner
/// `radius`), and a soft glow around that (8 px spread, 60 px blur), in a picture `margin` pixels
/// wider on every side. Nothing inside the square, where the cover lies.
pub fn halo(side: u32, margin: u32, radius: f32) -> Rgba {
    let size = side + 2 * margin;
    let half = side as f32 / 2.0;
    let mut image = blank(size, size);
    for y in 0..size {
        for x in 0..size {
            let (px, py) = (
                x as f32 + 0.5 - size as f32 / 2.0,
                y as f32 + 0.5 - size as f32 / 2.0,
            );
            let (qx, qy) = (px.abs() - (half - radius), py.abs() - (half - radius));
            let outside =
                (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - radius;
            let alpha = halo_alpha(outside);
            image.data[((y * size + x) * 4) as usize + 3] = (alpha * 255.0).round() as u8;
        }
    }
    image
}

/// The treble's sheen: a soft white band across a rounded square of `side` pixels, slanted at
/// 115 degrees (the mockup's gradient: nothing before 35 % of the way, 0.55 at 50 %, nothing from
/// 65 %), with the corners cut by `radius`.
pub fn sheen(side: u32, radius: f32) -> Rgba {
    let (sin, cos) = (115.0_f32.to_radians().sin(), 115.0_f32.to_radians().cos());
    let size = side as f32;
    let length = size * (sin.abs() + cos.abs());
    let mut image = blank(side, side);
    for y in 0..side {
        for x in 0..side {
            let (px, py) = (x as f32 + 0.5 - size / 2.0, y as f32 + 0.5 - size / 2.0);
            let along = 0.5 + (px * sin - py * cos) / length;
            let band = (1.0 - (along - 0.5).abs() / 0.15).clamp(0.0, 1.0) * 0.55;
            let (qx, qy) = (
                px.abs() - (size / 2.0 - radius),
                py.abs() - (size / 2.0 - radius),
            );
            let corner = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() - radius;
            let cut = (0.5 - corner).clamp(0.0, 1.0);
            image.data[((y * side + x) * 4) as usize + 3] = (band * cut * 255.0).round() as u8;
        }
    }
    image
}

/// The halo's alpha `distance` pixels outside the square: a 4 px outline, and a logistic
/// stand-in for the blur's falloff around it (half way at the 8 px spread, 30 px sigma).
fn halo_alpha(distance: f32) -> f32 {
    if distance <= 0.0 {
        return 0.0;
    }
    let outline = (4.5 - distance).clamp(0.0, 1.0);
    let glow = 1.0 - 1.0 / (1.0 + (-1.702 * (distance - 8.0) / 30.0).exp());
    outline.max(glow)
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

/// A chevron `width` x `height` with a `stroke` px line and round ends, pointing left or right.
pub fn chevron(width: u32, height: u32, stroke: f32, left: bool) -> Rgba {
    let r = stroke / 2.0;
    let (w, h) = (width as f32, height as f32);
    let (tip, back) = if left { (r, w - r) } else { (w - r, r) };
    let points = [(back, r), (tip, h / 2.0), (back, h - r)];
    render_banded(width, height, r, |x, y| distance_to(&points, x, y))
}

/// The Takt symbol's stroke (the logo's path, 9 units wide with round caps and joins) in a square
/// of `side` pixels standing for the logo's 100 x 100 units. The neon dot is a `disc` on top.
pub fn symbol(side: u32) -> Rgba {
    let points = symbol_points();
    let unit = side as f32 / 100.0;
    let radius = SYMBOL_RADIUS * unit;
    // The stroke's distance field, in pixels: only pixels near the edge need the 4x4 sampling.
    let distance = |x: f32, y: f32| distance_to(&points, x / unit, y / unit) * unit;
    render_banded(side, side, radius, distance)
}

/// Half the stroke's width, in the logo's units.
const SYMBOL_RADIUS: f32 = 4.5;

/// The logo's path as a polyline in a 100 x 100 square.
pub(crate) fn symbol_points() -> Vec<(f32, f32)> {
    const PATH: [[(f32, f32); 4]; 3] = [
        [(50.0, 82.0), (50.0, 93.0), (27.0, 79.0), (15.0, 64.0)],
        [(15.0, 64.0), (34.0, 49.0), (66.0, 49.0), (85.0, 64.0)],
        [(85.0, 64.0), (93.0, 45.0), (62.0, 23.0), (50.0, 10.0)],
    ];
    const STEPS: usize = 24;
    let mut points = vec![(50.0_f32, 10.0_f32), (50.0, 82.0)];
    for [p0, p1, p2, p3] in PATH {
        for i in 1..=STEPS {
            let t = i as f32 / STEPS as f32;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            points.push((
                a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0,
                a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1,
            ));
        }
    }
    points
}

/// The distance from (x, y) to the nearest segment of the polyline.
fn distance_to(points: &[(f32, f32)], x: f32, y: f32) -> f32 {
    points
        .windows(2)
        .map(|pair| {
            let ((ax, ay), (bx, by)) = (pair[0], pair[1]);
            let (dx, dy) = (bx - ax, by - ay);
            let len2 = dx * dx + dy * dy;
            let t = if len2 == 0.0 {
                0.0
            } else {
                (((x - ax) * dx + (y - ay) * dy) / len2).clamp(0.0, 1.0)
            };
            let (px, py) = (ax + t * dx - x, ay + t * dy - y);
            (px * px + py * py).sqrt()
        })
        .fold(f32::MAX, f32::min)
}

/// Like `render` for a shape that is inside where `distance(x, y) <= radius`: a pixel whose centre
/// is more than a pixel's diagonal (0.71) inside or outside the edge is fully in or out and needs no
/// sampling, which is far less work for the symbol (1.7 s on the TV before this).
fn render_banded(width: u32, height: u32, radius: f32, distance: impl Fn(f32, f32) -> f32) -> Rgba {
    const BAND: f32 = 0.75;
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = distance(cx, cy);
            let alpha = if d > radius + BAND {
                0
            } else if d < radius - BAND {
                255
            } else {
                let mut hits = 0_u32;
                for sy in 0..4 {
                    for sx in 0..4 {
                        let (fx, fy) = (
                            x as f32 + (sx as f32 + 0.5) / 4.0,
                            y as f32 + (sy as f32 + 0.5) / 4.0,
                        );
                        hits += u32::from(distance(fx, fy) <= radius);
                    }
                }
                (hits * 255 / 16) as u8
            };
            data.extend([255, 255, 255, alpha]);
        }
    }
    Rgba {
        width,
        height,
        data,
    }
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
            Icon::Speaker | Icon::SpeakerMuted => {
                // The body and the cone open to the right; waves or a cross follow it.
                let body = (0.08..=0.28).contains(&u) && (0.38..=0.62).contains(&v);
                let cone = (0.28..=0.52).contains(&u) && (v - 0.5).abs() <= 0.12 + (u - 0.28) * 0.9;
                let (dx, dy) = (u - 0.52, v - 0.5);
                let ring = (dx * dx + dy * dy).sqrt();
                let wave = |r: f32| {
                    (r - 0.045..=r + 0.045).contains(&ring) && dx > 0.02 && dy.abs() <= dx * 1.4
                };
                let cross = {
                    let (cx, cy) = (u - 0.76, v - 0.5);
                    cx.abs() <= 0.16
                        && cy.abs() <= 0.16
                        && (cx - cy).abs().min((cx + cy).abs()) <= 0.045
                };
                body || cone
                    || if icon == Icon::Speaker {
                        wave(0.2) || wave(0.36)
                    } else {
                        cross
                    }
            }
        }
    })
}

#[cfg(test)]
mod halo_tests {
    use super::*;

    #[test]
    fn the_halo_is_empty_inside_solid_just_outside_and_gone_far_out() {
        assert_eq!(halo_alpha(-5.0), 0.0);
        assert_eq!(halo_alpha(0.0), 0.0);
        assert_eq!(halo_alpha(2.0), 1.0, "the outline");
        assert!(
            halo_alpha(6.0) > 0.5 && halo_alpha(6.0) < 0.6,
            "the glow takes over"
        );
        assert!(
            (halo_alpha(8.0) - 0.5).abs() < 1e-5,
            "half way at the spread"
        );
        assert!(halo_alpha(90.0) < 0.03);
        let mut last = 1.0;
        for d in 5..100 {
            let a = halo_alpha(d as f32);
            assert!(a <= last + 1e-6, "it only fades outwards");
            last = a;
        }
    }

    #[test]
    fn the_sheen_is_a_slanted_band_through_the_middle_with_cut_corners() {
        let image = sheen(100, 10.0);
        let alpha = |x: u32, y: u32| image.data[((y * 100 + x) * 4) as usize + 3];
        assert!(
            alpha(50, 50) >= 130,
            "the band's middle is 0.55: {}",
            alpha(50, 50)
        );
        assert_eq!(alpha(2, 97), 0, "far from the band");
        assert_eq!(alpha(97, 2), 0);
        assert!(alpha(5, 50) < alpha(50, 50), "it fades towards its edges");
        assert!(alpha(50, 50) < 145);
        assert_eq!(alpha(0, 0), 0, "the corner is cut");
    }

    #[test]
    fn the_halo_picture_has_the_cover_empty_and_the_rim_lit() {
        let image = halo(100, 40, 10.0);
        assert_eq!((image.width, image.height), (180, 180));
        let alpha = |x: u32, y: u32| image.data[((y * 180 + x) * 4) as usize + 3];
        assert_eq!(alpha(90, 90), 0, "the middle");
        assert_eq!(alpha(45, 90), 0, "just inside the left edge");
        assert!(alpha(38, 90) > 200, "just outside the left edge");
        assert!(alpha(0, 0) < 70, "the far corner");
    }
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
    fn the_speaker_has_a_body_and_waves_and_the_muted_one_a_cross_instead() {
        let (on, off) = (icon(Icon::Speaker, 40), icon(Icon::SpeakerMuted, 40));
        for image in [&on, &off] {
            assert_eq!(alpha(image, 6, 20), 255, "the body");
            assert_eq!(alpha(image, 2, 2), 0);
        }
        // On the outer wave, clear in the muted icon; the cross sits right of the cone instead.
        assert!(alpha(&on, 35, 20) > 200, "a wave");
        assert_eq!(alpha(&off, 35, 20), 0);
        assert!(alpha(&off, 30, 20) > 200, "the cross");
        let differing = (0..40 * 40)
            .filter(|i| on.data[i * 4 + 3].abs_diff(off.data[i * 4 + 3]) > 100)
            .count();
        assert!(differing > 60, "{differing}");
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

    #[test]
    fn the_banded_symbol_equals_sampling_every_pixel() {
        let side = 64;
        let points = symbol_points();
        let unit = side as f32 / 100.0;
        let slow = render(side, side, |x, y| {
            distance_to(&points, x / unit, y / unit) <= SYMBOL_RADIUS
        });
        assert_eq!(symbol(side).data, slow.data);
    }

    #[test]
    fn the_symbol_follows_the_stroke_of_the_logo() {
        let side = 200;
        let image = symbol(side);
        let at = |x: f32, y: f32| alpha(&image, (x * 2.0) as u32, (y * 2.0) as u32);
        // Points on the SVG path (100 units): the top, the stem, the lower tail, the left turn.
        for (x, y) in [(50.0, 10.0), (50.0, 40.0), (15.0, 64.0), (85.0, 64.0)] {
            assert!(at(x, y) > 200, "({x}, {y}) is on the stroke");
        }
        // Between the stem and the left turn, and the corners, are clear.
        for (x, y) in [(30.0, 30.0), (2.0, 2.0), (98.0, 98.0), (2.0, 98.0)] {
            assert_eq!(at(x, y), 0, "({x}, {y}) is clear");
        }
        // The stroke is 9 units wide with round caps: the top end reaches 4.5 above the path.
        assert!(at(50.0, 6.0) > 200);
        assert_eq!(at(50.0, 3.0), 0);
    }
}
