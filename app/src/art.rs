//! Picture maths for the screen, all on RGBA pixels so it runs (and is tested) without a GPU.

use crate::colours::{GRADIENT_FROM, GRADIENT_TO, ROOM_INDIGO, ROOM_NIGHT, ROOM_VIOLET};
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

/// The empty screens' room: night with a violet-deep glow at (30 %, 35 %) and an indigo one at
/// (72 %, 70 %), both reaching 45 % of the size (the design's radial gradients, opaque).
pub fn brand_room(width: u32, height: u32) -> Rgba {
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
                let base = ROOM_NIGHT[c] * (1.0 - a) + ROOM_VIOLET[c] * a;
                let noise = dither(x, y);
                pixel[c] = (base * (1.0 - b) + ROOM_INDIGO[c] * b + noise)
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

/// One row of `steps` texels from #0b0d12 to #17161c, the test gradient of the TV check; the GPU
/// stretches it across the screen.
pub fn gradient_strip(steps: u32) -> Rgba {
    let mut data = Vec::new();
    for k in 0..steps {
        let t = k as f32 / (steps - 1) as f32;
        for c in 0..3 {
            data.push((GRADIENT_FROM[c] + (GRADIENT_TO[c] - GRADIENT_FROM[c]) * t).round() as u8);
        }
        data.push(255);
    }
    Rgba {
        width: steps,
        height: 1,
        data,
    }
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
    fn the_gradient_strip_runs_from_the_dark_start_to_the_dark_end() {
        let g = gradient_strip(12);
        assert_eq!((g.width, g.height), (12, 1));
        assert_eq!(pixel(&g, 0, 0), [11, 13, 18, 255]);
        assert_eq!(pixel(&g, 11, 0), [23, 22, 28, 255]);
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
