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
                pixel[c] = (base * (1.0 - b) + INDIGO[c] * b).round() as u8;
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

/// Black with the alpha of the mockup's vignette: clear in the middle, 0.25 at 55 % of the way to
/// the edge, 0.7 at the edge, around a centre at 40 % / 45 %.
pub fn vignette(width: u32, height: u32) -> Rgba {
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let dx = ((x as f32 + 0.5) / width as f32 - 0.4) / 0.8;
            let dy = ((y as f32 + 0.5) / height as f32 - 0.45) / 0.75;
            let r = (dx * dx + dy * dy).sqrt().min(1.0);
            let alpha = if r < 0.55 {
                0.25 * r / 0.55
            } else {
                0.25 + 0.45 * (r - 0.55) / 0.45
            };
            data.extend([0, 0, 0, (alpha * 255.0).round() as u8]);
        }
    }
    Rgba {
        width,
        height,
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
        let v = vignette(96, 54);
        assert!(pixel(&v, 38, 24)[3] < 8);
        assert!(pixel(&v, 95, 53)[3] > 150);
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
