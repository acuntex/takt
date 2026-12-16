//! The three flat inks of a cover for the sky's dots: what the picture is made of, dark to light,
//! at fixed brightnesses. Pure; the same picture always gives the same inks.

use crate::palette::{clamp_spread, luma, set_luma};

type Rgb = [u8; 3];

/// The inks' brightness, dark to light.
pub const INK_Y: [f32; 3] = [58.0, 80.0, 102.0];
/// Their largest spread per brightness.
const SPREAD: f32 = 1.3;
/// A colour counts for at most this many pixels when the first three are picked, so that a small
/// shape of a colour of its own still has a chance against a large field.
const WEIGHT: usize = 40;
/// How often the three are moved to the middle of what is nearest to them.
const ROUNDS: usize = 6;

/// The inks of one picture and the colours they stand for.
#[derive(Debug, Clone, PartialEq)]
pub struct Inks {
    pub colours: [Rgb; 3],
    centres: [[f32; 3]; 3],
}

impl Inks {
    /// The inks of the picture with the pixels `visible`, in any order: the most frequent colour,
    /// the two farthest from those before them (frequent ones first), then moved to the middle of
    /// what is nearest to them.
    pub fn of(visible: &[Rgb]) -> Self {
        // Sorted, so that neither ties nor sums depend on the pixels' order.
        let mut pixels = visible.to_vec();
        pixels.sort_unstable();
        let colours: Vec<([f32; 3], usize)> = pixels
            .chunk_by(|a, b| a == b)
            .map(|run| (run[0].map(f32::from), run.len()))
            .collect();
        let mut centres = [[0.0; 3]; 3];
        for k in 0..centres.len() {
            let picked = &centres[..k];
            centres[k] = first_most(&colours, |&(colour, count)| {
                let nearest = picked.iter().map(|&c| distance(c, colour));
                match nearest.reduce(f32::min) {
                    Some(far) => far * count.min(WEIGHT) as f32,
                    None => count as f32,
                }
            });
        }
        for _ in 0..ROUNDS {
            let mut sums = [([0.0_f32; 3], 0.0_f32); 3];
            for &(colour, count) in &colours {
                let (sum, n) = &mut sums[nearest(&centres, colour)];
                for (total, value) in sum.iter_mut().zip(colour) {
                    *total += value * count as f32;
                }
                *n += count as f32;
            }
            for (centre, (sum, n)) in centres.iter_mut().zip(sums) {
                if n > 0.0 {
                    *centre = sum.map(|total| total / n);
                }
            }
        }
        let byte = |centre: [f32; 3]| centre.map(|v| v as u8);
        centres.sort_by(|&a, &b| luma(byte(a)).total_cmp(&luma(byte(b))));
        Self {
            colours: std::array::from_fn(|tone| set(byte(centres[tone]), tone)),
            centres,
        }
    }

    /// Which of the inks stands for `colour`.
    pub fn nearest(&self, colour: Rgb) -> usize {
        nearest(&self.centres, colour.map(f32::from))
    }
}

/// `colour` as the ink number `tone`. Black has no brightness to raise and becomes a grey.
pub fn set(colour: Rgb, tone: usize) -> Rgb {
    let bright = set_luma(colour.map(|v| v.max(1)), INK_Y[tone]);
    clamp_spread(bright, 0.0, SPREAD)
}

/// The colour with the highest `score`, the first of equals; black for none.
fn first_most(
    colours: &[([f32; 3], usize)],
    score: impl Fn(&([f32; 3], usize)) -> f32,
) -> [f32; 3] {
    let mut best = ([0.0; 3], f32::NEG_INFINITY);
    for entry in colours {
        let score = score(entry);
        if score > best.1 {
            best = (entry.0, score);
        }
    }
    best.0
}

/// The index of the centre nearest to `colour`, the first of equals.
fn nearest(centres: &[[f32; 3]; 3], colour: [f32; 3]) -> usize {
    let far = centres.map(|c| distance(c, colour));
    (1..far.len()).fold(0, |best, k| if far[k] < far[best] { k } else { best })
}

/// The squared distance of two colours.
fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::{hue_gap, spread};

    const NAVY: Rgb = [20, 30, 60];
    const RED: Rgb = [180, 40, 30];
    const CREAM: Rgb = [240, 220, 170];

    fn picture(parts: &[(Rgb, usize)]) -> Vec<Rgb> {
        let fields = parts.iter().map(|&(c, n)| std::iter::repeat_n(c, n));
        fields.flatten().collect()
    }

    #[test]
    fn three_flat_colours_become_the_three_inks_dark_to_light() {
        let inks = Inks::of(&picture(&[(RED, 30), (CREAM, 50), (NAVY, 20)]));
        for (tone, colour) in [NAVY, RED, CREAM].into_iter().enumerate() {
            assert_eq!(inks.nearest(colour), tone, "{colour:?}");
            let gap = hue_gap(inks.colours[tone], colour);
            assert!(gap < 3.0, "{colour:?} turned by {gap} degrees");
        }
    }

    #[test]
    fn every_ink_has_its_brightness_and_a_capped_spread() {
        let pictures = [
            picture(&[(RED, 30), (CREAM, 50), (NAVY, 20)]),
            picture(&[([0, 0, 255], 9), ([255, 0, 0], 9), ([0, 255, 0], 9)]),
            picture(&[([0; 3], 50), ([90; 3], 20)]),
            picture(&[([0; 3], 10)]),
            picture(&[([255; 3], 10)]),
            picture(&[(RED, 10)]),
        ];
        for pixels in pictures {
            let inks = Inks::of(&pixels);
            for (colour, y) in inks.colours.into_iter().zip(INK_Y) {
                assert!((luma(colour) - y).abs() <= 1.0, "{colour:?} at {y}");
                assert!(spread(colour) <= SPREAD * y + 2.0, "{colour:?}");
            }
        }
    }

    #[test]
    fn black_becomes_a_grey() {
        for (tone, y) in INK_Y.into_iter().enumerate() {
            assert_eq!(set([0; 3], tone), [y as u8; 3]);
        }
    }

    #[test]
    fn the_order_of_the_pixels_does_not_matter() {
        // Every colour once: nothing but a rule of its own can settle which one is first.
        let mut pixels: Vec<Rgb> = (0..90_u8)
            .map(|i| [i.wrapping_mul(37), i.wrapping_mul(91), i.wrapping_mul(53)])
            .collect();
        let inks = Inks::of(&pixels);
        pixels.reverse();
        assert_eq!(Inks::of(&pixels), inks);
        pixels.rotate_left(31);
        assert_eq!(Inks::of(&pixels), inks);
    }

    #[test]
    fn a_speck_loses_to_a_shape_that_is_not_quite_as_far() {
        // White is a little farther from the black and grey fields than the red, but only a speck.
        let grey = [128; 3];
        let inks = Inks::of(&picture(&[
            ([0; 3], 500),
            (grey, 200),
            ([255, 255, 255], 2),
            (RED, 200),
        ]));
        let red = inks.nearest(RED);
        assert_ne!(red, inks.nearest([0; 3]));
        assert_ne!(red, inks.nearest(grey));
    }

    #[test]
    fn a_picture_of_one_colour_keeps_it_in_every_ink() {
        let inks = Inks::of(&[RED; 10]);
        assert_eq!(inks.colours, [0, 1, 2].map(|tone| set(RED, tone)));
        assert_eq!(inks.nearest(RED), 0);
    }

    #[test]
    fn of_equals_the_darker_colours_go_first() {
        // The corners of a square, once each: after two opposite ones the other two are equally far.
        let corner = |r, g| [r, g, 50];
        let (a, b, c, d) = (
            corner(0, 0),
            corner(0, 100),
            corner(100, 0),
            corner(100, 100),
        );
        let inks = Inks::of(&[d, c, b, a]);
        let own = [a, b, c, d].map(|colour| inks.nearest(colour));
        assert_eq!(own[0], own[2], "the last one joins the first");
        assert!(own[1] != own[0] && own[3] != own[0] && own[1] != own[3]);
    }

    #[test]
    fn the_inks_are_those_of_the_reference() {
        // Printed by the design's script for this picture, without its neon rule.
        let inks = Inks::of(&picture(&[
            (NAVY, 60),
            ([30, 44, 70], 20),
            (RED, 30),
            ([150, 60, 44], 10),
            (CREAM, 15),
            ([90, 120, 60], 5),
        ]));
        let expected: [Rgb; 3] = [[41, 59, 97], [156, 61, 51], [111, 102, 79]];
        for (ink, wanted) in inks.colours.into_iter().zip(expected) {
            for (a, b) in ink.into_iter().zip(wanted) {
                assert!(a.abs_diff(b) <= 1, "{ink:?} is not {wanted:?}");
            }
        }
    }

    #[test]
    fn no_pixels_still_give_inks() {
        let inks = Inks::of(&[]);
        assert_eq!(inks.nearest(RED), 0);
    }
}
