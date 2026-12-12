//! Picture maths for the screen, all on RGBA pixels so it runs (and is tested) without a GPU.

use crate::pixels::Rgba;

/// The centre square of `image`, averaged down to `side` x `side`. Never larger than the source.
pub fn downscale(image: &Rgba, side: u32) -> Rgba {
    let square = image.width.min(image.height);
    let side = side.min(square).max(1);
    let (left, top) = ((image.width - square) / 2, (image.height - square) / 2);
    let mut data = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let (x0, x1) = (
                x * square / side,
                ((x + 1) * square / side).max(x * square / side + 1),
            );
            let (y0, y1) = (
                y * square / side,
                ((y + 1) * square / side).max(y * square / side + 1),
            );
            let mut sum = [0_u32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let at = (((top + sy) * image.width + left + sx) * 4) as usize;
                    for (total, value) in sum.iter_mut().zip(&image.data[at..at + 4]) {
                        *total += u32::from(*value);
                    }
                }
            }
            let count = (x1 - x0) * (y1 - y0);
            data.extend(sum.map(|total| (total / count) as u8));
        }
    }
    Rgba {
        width: side,
        height: side,
        data,
    }
}

/// Makes the four corners transparent along a circle of `radius` pixels, antialiased.
pub fn round_corners(image: &mut Rgba, radius: f32) {
    let (w, h) = (image.width as f32, image.height as f32);
    for y in 0..image.height {
        for x in 0..image.width {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let cx = px.clamp(radius, w - radius);
            let cy = py.clamp(radius, h - radius);
            let distance = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
            let coverage = (radius - distance + 0.5).clamp(0.0, 1.0);
            if coverage < 1.0 {
                let at = ((y * image.width + x) * 4 + 3) as usize;
                image.data[at] = (f32::from(image.data[at]) * coverage).round() as u8;
            }
        }
    }
}

/// The drawn sleeve: a diagonal gradient from `from` (top left) to `to` (bottom right).
pub fn sleeve(side: u32, from: [u8; 3], to: [u8; 3]) -> Rgba {
    let last = (side.max(2) - 1) as f32;
    let mut data = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let t = (x + y) as f32 / (2.0 * last);
            for i in 0..3 {
                data.push(
                    (f32::from(from[i]) + (f32::from(to[i]) - f32::from(from[i])) * t).round()
                        as u8,
                );
            }
            data.push(255);
        }
    }
    Rgba {
        width: side,
        height: side,
        data,
    }
}

/// The empty screens' room: night with a violet-deep glow at (30 %, 35 %) and an indigo one at
/// (72 %, 70 %), both reaching 45 % of the size (the design's radial gradients, opaque).
pub fn brand_room(width: u32, height: u32) -> Rgba {
    const NIGHT: [f32; 3] = [6.0, 13.0, 39.0];
    const VIOLET: [f32; 3] = [53.0, 0.0, 86.0];
    const INDIGO: [f32; 3] = [65.0, 95.0, 206.0];
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let (u, v) = (
                (x as f32 + 0.5) / width as f32,
                (y as f32 + 0.5) / height as f32,
            );
            // Strength of a glow: 1 at its centre, 0 at 45 % away (measured in widths).
            let glow = |cx: f32, cy: f32| {
                let d = ((u - cx) * (u - cx) + (v - cy) * (v - cy) * 0.5625).sqrt();
                (1.0 - d / 0.45).clamp(0.0, 1.0)
            };
            let (a, b) = (glow(0.30, 0.35), glow(0.72, 0.70) * 0.6);
            let mut pixel = [0_u8; 4];
            for c in 0..3 {
                let base = NIGHT[c] * (1.0 - a) + VIOLET[c] * a;
                let noise = dither(x, y);
                pixel[c] = (base * (1.0 - b) + INDIGO[c] * b + noise)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
            pixel[3] = 255;
            data.extend(pixel);
        }
    }
    Rgba {
        width,
        height,
        data,
    }
}

/// The alpha of the black vignette at a point of the screen (`u`, `v` from 0 to 1, from the top
/// left): 0.7 times the distance from the centre of the ellipse to the power 1.8. The mockup's
/// curve was two straight pieces with a bend at 55 % and a hard stop at the rim, and each bend
/// shows as a ring; this one has none. The room shader computes the same per pixel
/// (`draw::ROOM`); this is the reference the tests read.
#[cfg(test)]
fn vignette_alpha(u: f32, v: f32) -> f32 {
    let dx = (u - 0.4) / 0.8;
    let dy = (v - 0.45) / 0.75;
    0.7 * (dx * dx + dy * dy).sqrt().max(0.0001).powf(1.8)
}

/// A fixed noise from -0.5 to 0.5 for the pixel (x, y): added before a value is rounded to 8 bits,
/// it turns a slow gradient's wide flat steps into a fine mix of the two neighbouring levels.
/// The room shader adds the same kind of noise after sampling; both are needed, since a picture
/// that is already rounded holds its steps.
fn dither(x: u32, y: u32) -> f32 {
    let t = (x as f32 * 0.067_110_56 + y as f32 * 0.005_837_15).fract();
    (52.982_92 * t).fract() - 0.5
}

/// `small` stretched to `width` x `height` with a cubic B-spline instead of the GPU's bilinear
/// one (it also softens the picture a little, which a blurred room welcomes). A blurred 24 px picture spread over the whole screen then has no slope change
/// every 80 px, which the eye reads as rings.
#[cfg(test)]
fn smooth_upscale(small: &Rgba, width: u32, height: u32) -> Rgba {
    let floats: Vec<f32> = small.data.iter().map(|&v| f32::from(v)).collect();
    upscale_floats(&floats, small.width, small.height, width, height)
}

/// The room picture: the centre square of `image` averaged down to 24 x 24 and spread over
/// `width` x `height`, the averages kept as floats all the way. Rounding them to bytes first
/// would plant an error of half a level at every one of the 24 x 24 points, and the smooth
/// upscale would carry it across 80 px as a faint ripple.
pub fn room_picture(image: &Rgba, width: u32, height: u32) -> Rgba {
    let square = image.width.min(image.height);
    let side = 24.min(square).max(1);
    let (left, top) = ((image.width - square) / 2, (image.height - square) / 2);
    let mut small = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let (x0, x1) = (
                x * square / side,
                ((x + 1) * square / side).max(x * square / side + 1),
            );
            let (y0, y1) = (
                y * square / side,
                ((y + 1) * square / side).max(y * square / side + 1),
            );
            let mut sum = [0_u32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let at = (((top + sy) * image.width + left + sx) * 4) as usize;
                    for (total, value) in sum.iter_mut().zip(&image.data[at..at + 4]) {
                        *total += u32::from(*value);
                    }
                }
            }
            let count = ((x1 - x0) * (y1 - y0)) as f32;
            small.extend(sum.map(|total| total as f32 / count));
        }
    }
    upscale_floats(&small, side, side, width, height)
}

fn upscale_floats(
    small: &[f32],
    small_width: u32,
    small_height: u32,
    width: u32,
    height: u32,
) -> Rgba {
    // Four taps and weights for output position `o` of `size` outputs over `count` samples.
    let taps = |o: u32, size: u32, count: u32| {
        let s = (o as f32 + 0.5) * count as f32 / size as f32 - 0.5;
        let (f, t) = (s.floor(), s - s.floor());
        let (t2, t3) = (t * t, t * t * t);
        // Cubic B-spline: smooth in the slope and the curvature, so no knot shows.
        let w = [
            (1.0 - t) * (1.0 - t) * (1.0 - t) / 6.0,
            (3.0 * t3 - 6.0 * t2 + 4.0) / 6.0,
            (-3.0 * t3 + 3.0 * t2 + 3.0 * t + 1.0) / 6.0,
            t3 / 6.0,
        ];
        let at = |k: i64| (f as i64 + k - 1).clamp(0, i64::from(count) - 1) as usize;
        [0, 1, 2, 3].map(|k| (at(k), w[k as usize]))
    };
    // Horizontal pass over the few source rows, then a vertical one: 4 + 4 taps instead of 16.
    let (sw, sh) = (small_width as usize, small_height as usize);
    let mut wide = vec![0.0_f32; width as usize * sh * 4];
    for x in 0..width {
        let xs = taps(x, width, small_width);
        for y in 0..sh {
            for c in 0..4 {
                wide[(y * width as usize + x as usize) * 4 + c] = xs
                    .iter()
                    .map(|&(i, w)| w * small[(y * sw + i) * 4 + c])
                    .sum();
            }
        }
    }
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let ys = taps(y, height, small_height);
        for x in 0..width as usize {
            for c in 0..4 {
                let sum: f32 = ys
                    .iter()
                    .map(|&(j, w)| w * wide[(j * width as usize + x) * 4 + c])
                    .sum();
                let noise = if c < 3 { dither(x as u32, y) } else { 0.0 };
                data.push((sum + noise).round().clamp(0.0, 255.0) as u8);
            }
        }
    }
    Rgba {
        width,
        height,
        data,
    }
}

/// One row of `steps` texels from #0b0d12 to #17161c, the test gradient of the TV check; the GPU
/// stretches it across the screen.
pub fn gradient_strip(steps: u32) -> Rgba {
    const FROM: [f32; 3] = [11.0, 13.0, 18.0];
    const TO: [f32; 3] = [23.0, 22.0, 28.0];
    let mut data = Vec::new();
    for k in 0..steps {
        let t = k as f32 / (steps - 1) as f32;
        for c in 0..3 {
            data.push((FROM[c] + (TO[c] - FROM[c]) * t).round() as u8);
        }
        data.push(255);
    }
    Rgba {
        width: steps,
        height: 1,
        data,
    }
}

/// A soft black square for behind the cover: full 0.75 in the middle, fading to nothing at the edge.
pub fn shadow(side: u32) -> Rgba {
    let smooth = |u: f32| {
        let t = (u * 4.0).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let mut data = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let (u, v) = (
                (x as f32 + 0.5) / side as f32,
                (y as f32 + 0.5) / side as f32,
            );
            let alpha = 0.75 * smooth(u.min(1.0 - u)) * smooth(v.min(1.0 - v));
            data.extend([0, 0, 0, (alpha * 255.0).round() as u8]);
        }
    }
    Rgba {
        width: side,
        height: side,
        data,
    }
}

/// A right-pointing triangle filling the picture, edges antialiased by 4x4 sampling.
pub fn triangle(width: u32, height: u32, color: [u8; 3]) -> Rgba {
    let inside = |x: f32, y: f32| {
        let (u, v) = (x / width as f32, y / height as f32);
        u <= 1.0 && (v - 0.5).abs() <= 0.5 * (1.0 - u)
    };
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let mut hits = 0;
            for sy in 0..4 {
                for sx in 0..4 {
                    let (fx, fy) = (
                        x as f32 + (sx as f32 + 0.5) / 4.0,
                        y as f32 + (sy as f32 + 0.5) / 4.0,
                    );
                    hits += u32::from(inside(fx, fy));
                }
            }
            data.extend([color[0], color[1], color[2], (hits * 255 / 16) as u8]);
        }
    }
    Rgba {
        width,
        height,
        data,
    }
}

/// Up to two capital letters: the first letter or digit of the first two words of `artist`.
pub fn initials(artist: &str) -> String {
    artist
        .split(|c: char| c.is_whitespace() || c == ',' || c == '&')
        .filter_map(|word| word.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .flat_map(char::to_uppercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: u32, height: u32, rgba: [u8; 4]) -> Rgba {
        Rgba {
            width,
            height,
            data: rgba.repeat((width * height) as usize),
        }
    }

    fn pixel(image: &Rgba, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * image.width + x) * 4) as usize;
        image.data[at..at + 4].try_into().unwrap()
    }

    #[test]
    fn downscale_averages_blocks() {
        let mut image = solid(4, 4, [0, 0, 0, 255]);
        for y in 0..2 {
            for x in 0..2 {
                let at = ((y * 4 + x) * 4) as usize;
                image.data[at..at + 4].copy_from_slice(&[200, 100, 0, 255]);
            }
        }
        let small = downscale(&image, 2);
        assert_eq!((small.width, small.height), (2, 2));
        assert_eq!(pixel(&small, 0, 0), [200, 100, 0, 255]);
        assert_eq!(pixel(&small, 1, 1), [0, 0, 0, 255]);
    }

    #[test]
    fn downscale_crops_to_a_square_and_never_upscales() {
        let wide = solid(8, 4, [9, 9, 9, 255]);
        assert_eq!(downscale(&wide, 2).width, 2);
        let tiny = solid(1, 1, [9, 9, 9, 255]);
        assert_eq!(downscale(&tiny, 24).width, 1);
    }

    #[test]
    fn rounded_corners_are_transparent_and_the_middle_is_not() {
        let mut image = solid(40, 40, [255, 255, 255, 255]);
        round_corners(&mut image, 10.0);
        assert_eq!(pixel(&image, 0, 0)[3], 0);
        assert_eq!(pixel(&image, 39, 39)[3], 0);
        assert_eq!(pixel(&image, 20, 20)[3], 255);
        assert_eq!(pixel(&image, 20, 0)[3], 255);
    }

    #[test]
    fn a_sleeve_runs_from_one_colour_to_the_other() {
        let s = sleeve(64, [200, 0, 0], [0, 0, 200]);
        assert_eq!(pixel(&s, 0, 0), [200, 0, 0, 255]);
        assert_eq!(pixel(&s, 63, 63), [0, 0, 200, 255]);
    }

    #[test]
    fn the_vignette_is_clear_inside_and_dark_at_the_corner() {
        assert!(vignette_alpha(0.4, 0.45) < 0.01);
        assert!(vignette_alpha(1.0, 1.0) > 0.6);
        assert!(vignette_alpha(0.9, 0.5) > vignette_alpha(0.7, 0.5));
    }

    #[test]
    fn the_vignette_has_no_bend_along_a_ray() {
        // The slope may change only slowly: no ring at any radius.
        let at = |r: f32| vignette_alpha(0.4 + 0.8 * r, 0.45);
        let h = 0.01;
        for k in 2..100 {
            let r = k as f32 * h;
            let bend = (at(r + h) - 2.0 * at(r) + at(r - h)).abs();
            assert!(bend < 0.0007, "r {r}: {bend}");
        }
    }

    #[test]
    fn a_smooth_upscale_keeps_the_size_the_corners_and_a_flat_colour() {
        let small = Rgba {
            width: 2,
            height: 2,
            data: vec![
                10, 20, 30, 255, 200, 20, 30, 255, //
                10, 20, 30, 255, 200, 20, 30, 255,
            ],
        };
        let big = smooth_upscale(&small, 40, 20);
        assert_eq!(
            (big.width, big.height, big.data.len()),
            (40, 20, 40 * 20 * 4)
        );
        assert!(pixel(&big, 0, 0)[0] <= 40);
        assert!(pixel(&big, 39, 10)[0] >= 170);
        let flat = Rgba {
            width: 3,
            height: 3,
            data: [7, 8, 9, 255].repeat(9),
        };
        let big = smooth_upscale(&flat, 30, 30);
        assert!(big.data.chunks(4).all(|p| p == [7, 8, 9, 255]));
    }

    #[test]
    fn a_step_of_one_level_between_samples_becomes_a_mix_not_a_hard_edge() {
        let small = Rgba {
            width: 24,
            height: 1,
            data: (0..24)
                .flat_map(|x| [if x < 12 { 10 } else { 11 }, 13, 18, 255])
                .collect(),
        };
        let big = smooth_upscale(&small, 480, 2);
        let row: Vec<u8> = (0..480).map(|x| pixel(&big, x, 0)[0]).collect();
        let changes = row.windows(2).filter(|w| w[0] != w[1]).count();
        assert!(changes > 6, "{changes}");
    }

    #[test]
    fn the_room_picture_keeps_fractions_of_a_level_that_a_rounded_average_loses() {
        // A 48 x 48 picture whose pixels alternate 10 and 11 averages to 10.5 everywhere: all
        // the room's texels are the same colour, and the dithered result must be a mix of the
        // two levels, not one rounded level.
        let data: Vec<u8> = (0..48 * 48)
            .flat_map(|i| [if i % 2 == 0 { 10 } else { 11 }, 20, 30, 255])
            .collect();
        let picture = Rgba {
            width: 48,
            height: 48,
            data,
        };
        let room = room_picture(&picture, 96, 54);
        let reds: Vec<u8> = room.data.chunks(4).map(|p| p[0]).collect();
        let tens = reds.iter().filter(|&&r| r == 10).count();
        let elevens = reds.iter().filter(|&&r| r == 11).count();
        assert!(tens > 1000 && elevens > 1000, "{tens} {elevens}");
    }

    #[test]
    fn a_smooth_upscale_has_no_steps_across_a_dark_ramp() {
        // 24 samples rising 12 levels in all: at 480 px every level must last about 40 px at most.
        let small = Rgba {
            width: 24,
            height: 1,
            data: (0..24)
                .flat_map(|x| [11 + (x / 2) as u8, 13, 18, 255])
                .collect(),
        };
        let big = smooth_upscale(&small, 480, 2);
        let row: Vec<u8> = (0..480).map(|x| pixel(&big, x, 0)[0]).collect();
        let longest = row
            .chunk_by(|a, b| a == b)
            .map(<[u8]>::len)
            .max()
            .unwrap_or(0);
        assert!(longest <= 45, "{longest}");
    }

    #[test]
    fn the_gradient_strip_runs_from_the_dark_start_to_the_dark_end() {
        let g = gradient_strip(12);
        assert_eq!((g.width, g.height), (12, 1));
        assert_eq!(pixel(&g, 0, 0), [11, 13, 18, 255]);
        assert_eq!(pixel(&g, 11, 0), [23, 22, 28, 255]);
    }

    #[test]
    fn the_shadow_is_densest_in_the_middle() {
        let s = shadow(32);
        assert!(pixel(&s, 16, 16)[3] > 150);
        assert_eq!(pixel(&s, 0, 0)[3], 0);
    }

    #[test]
    fn a_triangle_points_right() {
        let t = triangle(32, 32, [255, 0, 0]);
        assert_eq!(pixel(&t, 2, 16)[3], 255);
        assert_eq!(pixel(&t, 30, 1)[3], 0);
        assert_eq!(pixel(&t, 2, 16)[..3], [255, 0, 0]);
    }

    #[test]
    fn initials_of_two_words() {
        assert_eq!(initials("Mara Vell"), "MV");
        assert_eq!(initials("Okonkwo & The Tides"), "OT");
        assert_eq!(initials("juno"), "J");
    }

    #[test]
    fn initials_of_nothing_are_empty() {
        assert_eq!(initials(""), "");
        assert_eq!(initials("!!! ???"), "");
    }

    #[test]
    fn the_brand_room_is_night_with_a_violet_glow_left_and_an_indigo_one_right() {
        let room = brand_room(96, 54);
        let at = |fx: f32, fy: f32| {
            let (x, y) = ((fx * 96.0) as usize, (fy * 54.0) as usize);
            let i = (y * 96 + x) * 4;
            [
                room.data[i],
                room.data[i + 1],
                room.data[i + 2],
                room.data[i + 3],
            ]
        };
        let corner = at(0.99, 0.01);
        assert!(
            corner[2] < 60 && corner[3] == 255,
            "night in the corner: {corner:?}"
        );
        let violet = at(0.30, 0.35);
        assert!(
            violet[0] > corner[0] + 15,
            "red glow at (30 %, 35 %): {violet:?}"
        );
        let indigo = at(0.72, 0.70);
        assert!(
            indigo[2] > corner[2] + 40,
            "blue glow at (72 %, 70 %): {indigo:?}"
        );
    }
}
