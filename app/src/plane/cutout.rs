//! The cut-out around the title: a picture of the letters drawn thicker, which clears the sky's
//! dots from around them. Made once per title, on the worker. Pure.

use crate::pixels::Rgba;

/// How far the dots keep from the letters.
pub const CLEAR: f32 = 8.0;
/// Gaps up to twice this wide between the cleared outlines are closed, so that no crumbs of dots
/// lie between letters and lines.
const CLOSE: f32 = 20.0;
/// A pixel belongs to a letter from this much of its white on.
const LETTER: u8 = 40;

/// A white picture and where its top left corner lies, from the title's left edge and the plane.
pub struct CutOut {
    pub image: Rgba,
    pub left: f32,
    pub top: f32,
}

/// The cut-out around `lines`: each line's picture, which begins at the title's left edge, and how
/// far its top lies below the plane. `None` if there are no letters.
pub fn around(lines: &[(&Rgba, f32)]) -> Option<CutOut> {
    let first = lines.iter().map(|l| l.1).reduce(f32::min)?;
    // The letters' pixels, counted from the title's left edge and the top of the highest line.
    let letters: Vec<(usize, usize)> = lines
        .iter()
        .flat_map(|&(image, top)| {
            let down = (top - first).round() as usize;
            let pixels = image.data.as_chunks::<4>().0.iter().enumerate();
            let w = image.width as usize;
            pixels
                .filter(|(_, pixel)| pixel[3] >= LETTER)
                .map(move |(i, _)| (i % w, i / w + down))
        })
        .collect();
    let left = letters.iter().map(|l| l.0).min()?;
    let right = letters.iter().map(|l| l.0).max()?;
    let top = letters.iter().map(|l| l.1).min()?;
    let bottom = letters.iter().map(|l| l.1).max()?;

    // Grown by both distances and shrunk by one again: what lies between two letters is gone then.
    // The field keeps one pixel around the grown letters that is outside them.
    let pad = (CLEAR + CLOSE) as usize + 1;
    let (w, h) = (right - left + 1 + 2 * pad, bottom - top + 1 + 2 * pad);
    let mut letter = vec![false; w * h];
    for (x, y) in letters {
        letter[(y - top + pad) * w + x - left + pad] = true;
    }
    let grown = distances(&letter, w, (CLEAR + CLOSE) as usize);
    let outside: Vec<bool> = grown.iter().map(|&d| d > CLEAR + CLOSE).collect();
    let inside = distances(&outside, w, CLOSE as usize + 1);

    // One pixel around the cleared outline stays empty, for a clean edge between two pixels.
    let border = CLEAR as usize + 1;
    let skip = pad - border;
    let mut data = Vec::new();
    for row in inside.chunks(w).skip(skip).take(h - 2 * skip) {
        for &far in &row[skip..w - skip] {
            let alpha = (far - CLOSE).clamp(0.0, 1.0);
            data.extend([255, 255, 255, (alpha * 255.0).round() as u8]);
        }
    }
    Some(CutOut {
        image: Rgba {
            width: (w - 2 * skip) as u32,
            height: (h - 2 * skip) as u32,
            data,
        },
        left: left as f32 - border as f32,
        top: first + top as f32 - border as f32,
    })
}

/// How far every pixel of a field `w` wide is from the nearest one that is `on`, from centre to
/// centre; more than `reach` for all that are farther. The field is wider than `reach`.
fn distances(on: &[bool], w: usize, reach: usize) -> Vec<f32> {
    let beyond = reach as u32 + 1;
    // Along the columns, down and up again.
    let mut column = vec![beyond; on.len()];
    let near = |above: u32, on: bool| if on { 0 } else { (above + 1).min(beyond) };
    for i in 0..on.len() {
        let above = i.checked_sub(w).map_or(beyond, |a| column[a]);
        column[i] = near(above, on[i]);
    }
    for i in (0..on.len().saturating_sub(w)).rev() {
        column[i] = column[i].min(near(column[i + w], on[i]));
    }
    // Along the rows: the nearest of the columns within reach.
    let square: Vec<u32> = column.iter().map(|&d| d * d).collect();
    let mut nearest = square.clone();
    for (row, out) in square.chunks(w).zip(nearest.chunks_mut(w)) {
        for step in 1..=reach {
            let aside = (step * step) as u32;
            for (d, &other) in out.iter_mut().zip(&row[step..]) {
                *d = (*d).min(other + aside);
            }
            for (d, &other) in out[step..].iter_mut().zip(row) {
                *d = (*d).min(other + aside);
            }
        }
    }
    nearest.iter().map(|&d| (d as f32).sqrt()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line's picture with a block of white at each `(x, y, w, h)`.
    fn line(w: u32, h: u32, blocks: &[(u32, u32, u32, u32)]) -> Rgba {
        let mut data = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let on = blocks
                    .iter()
                    .any(|b| x >= b.0 && x < b.0 + b.2 && y >= b.1 && y < b.1 + b.3);
                data.extend([255, 255, 255, if on { 255 } else { 0 }]);
            }
        }
        Rgba {
            width: w,
            height: h,
            data,
        }
    }

    impl CutOut {
        /// The alpha of the pixel that covers the place `(x, y)`; 0 outside the picture.
        fn alpha(&self, x: f32, y: f32) -> u8 {
            let (px, py) = (x - self.left, y - self.top);
            let (w, h) = (self.image.width, self.image.height);
            if px < 0.0 || py < 0.0 || px >= w as f32 || py >= h as f32 {
                return 0;
            }
            self.image.data[((py as u32 * w + px as u32) * 4 + 3) as usize]
        }
    }

    /// One block from (30, 20) to (130, 120) in a line whose top lies 200 above the plane.
    fn block() -> CutOut {
        around(&[(&line(160, 140, &[(30, 20, 100, 100)]), -200.0)]).unwrap()
    }

    #[test]
    fn it_reaches_past_the_letters_by_its_distance() {
        let cut = block();
        let (near, far) = (CLEAR - 1.0, CLEAR + 1.5);
        for (full, by) in [(true, near), (false, far)] {
            let diagonal = by / 2.0_f32.sqrt();
            for (x, y) in [
                (30.0 - by, -130.0),
                (130.0 + by, -130.0),
                (80.0, -180.0 - by),
                (80.0, -80.0 + by),
                (30.0 - diagonal, -180.0 - diagonal),
                (130.0 + diagonal, -80.0 + diagonal),
            ] {
                let alpha = cut.alpha(x, y);
                assert_eq!(alpha, if full { 255 } else { 0 }, "({x}, {y}) by {by}");
            }
        }
    }

    #[test]
    fn its_edge_is_one_pixel_soft() {
        let cut = block();
        let soft = |x: f32| {
            let alpha = cut.alpha(x, -130.5);
            alpha > 0 && alpha < 255
        };
        let n = (0..30).filter(|&i| soft(i as f32 + 0.5)).count();
        assert!(n <= 1, "{n} soft pixels across the edge");
        // Along a round corner there are some.
        let corner = (0..30).flat_map(|x| (0..30).map(move |y| (x, y)));
        let corner = corner.filter(|&(x, y)| {
            let alpha = cut.alpha(x as f32 + 10.5, y as f32 - 199.5);
            alpha > 0 && alpha < 255
        });
        assert!(corner.count() > 3);
    }

    #[test]
    fn it_covers_every_letter() {
        let picture = line(100, 60, &[(0, 0, 4, 60), (96, 10, 4, 4), (40, 30, 20, 1)]);
        let cut = around(&[(&picture, -60.0)]).unwrap();
        for y in 0..60 {
            for x in 0..100 {
                if picture.data[(y * 100 + x) * 4 + 3] == 255 {
                    let there = cut.alpha(x as f32 + 0.5, y as f32 - 59.5);
                    assert_eq!(there, 255, "({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn gaps_between_letters_are_closed_and_wide_ones_are_not() {
        let gap = |wide: u32| {
            let blocks = [(0, 0, 60, 100), (60 + wide, 0, 60, 100)];
            let cut = around(&[(&line(120 + wide, 100, &blocks), -100.0)]).unwrap();
            cut.alpha(60.0 + wide as f32 / 2.0, -50.0)
        };
        let most = (2.0 * (CLEAR + CLOSE)) as u32;
        assert_eq!(gap(30), 255);
        assert_eq!(gap(most - 4), 255);
        assert_eq!(gap(most + 4), 0);
    }

    #[test]
    fn gaps_between_lines_are_closed() {
        let one = line(200, 50, &[(0, 0, 200, 50)]);
        let cut = around(&[(&one, -130.4), (&one, -50.0)]).unwrap();
        assert_eq!(cut.alpha(100.0, -65.0), 255);
        // Each line lies at its own height.
        assert_eq!(cut.alpha(100.0, -130.0), 255);
        assert_eq!(cut.alpha(100.0, -130.0 - CLEAR - 2.0), 0);
        assert_eq!(cut.alpha(100.0, CLEAR - 1.0), 255);
    }

    #[test]
    fn lines_whose_pictures_overlap_both_count() {
        let (upper, lower) = (
            line(90, 80, &[(0, 0, 20, 20)]),
            line(120, 80, &[(100, 60, 20, 20)]),
        );
        let cut = around(&[(&upper, -120.0), (&lower, -80.0)]).unwrap();
        assert_eq!(cut.alpha(10.0, -110.0), 255);
        assert_eq!(cut.alpha(110.0, -10.0), 255);
        assert_eq!(cut.alpha(10.0, -10.0), 0);
    }

    #[test]
    fn nothing_touches_the_picture_s_border_and_little_is_empty() {
        let cut = block();
        let (w, h) = (cut.image.width, cut.image.height);
        assert_eq!(cut.image.data.len(), (w * h * 4) as usize);
        for x in 0..w {
            for y in 0..h {
                let edge = x == 0 || y == 0 || x == w - 1 || y == h - 1;
                let pixel = &cut.image.data[((y * w + x) * 4) as usize..][..4];
                assert_eq!(pixel[..3], [255; 3], "white, or the edge would darken");
                assert!(!edge || pixel[3] == 0, "({x}, {y})");
            }
        }
        // The line's empty border is not carried along.
        assert!((w as f32) < 100.0 + 2.0 * CLEAR + 6.0, "{w} wide");
        assert!((h as f32) < 100.0 + 2.0 * CLEAR + 6.0, "{h} high");
    }

    #[test]
    fn faint_pixels_are_no_letters() {
        let mut faint = line(20, 20, &[(5, 5, 10, 10)]);
        for pixel in faint.data.as_chunks_mut::<4>().0 {
            pixel[3] = pixel[3].min(LETTER - 1);
        }
        assert!(around(&[(&faint, 0.0)]).is_none());
        for pixel in faint.data.as_chunks_mut::<4>().0 {
            pixel[3] = if pixel[3] > 0 { LETTER } else { 0 };
        }
        assert!(around(&[(&faint, 0.0)]).is_some());
    }

    #[test]
    fn no_letters_no_cut_out() {
        assert!(around(&[]).is_none());
        assert!(around(&[(&line(40, 40, &[]), -40.0)]).is_none());
    }
}
