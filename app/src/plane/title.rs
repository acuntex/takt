//! The title: Anton in upper case, in a column right of the figure, its last baseline on the
//! plane. It takes the largest size at which it fits in three lines without breaking a word; at
//! the smallest a word may break and the rest is cut with an ellipsis.

use super::layout::Layout;
use crate::music::Facts;
use crate::wrap;

/// The sizes tried, largest first.
pub const SIZES: [i32; 7] = [140, 132, 120, 108, 96, 84, 72];
/// The column: its width and its left edge at rest.
pub const COLUMN: i32 = 560;
pub const X: f32 = 1264.0;
/// At most this many lines.
pub const LINES: usize = 3;
/// Anton's cap height per size (H spans 317 to 1177 at 1000 px), and the gap between two lines
/// per size: one line's pitch is both.
pub const CAP_HEIGHT: f32 = 0.860;
pub const LEADING: f32 = 0.17;

/// The tick on a beat: its share at the weakest beat (the strongest ticks fully) and its decay in
/// seconds.
pub const TICK_BASE: f32 = 0.4;
pub const TICK_DECAY: f32 = 0.12;

/// How far the title has gone towards its tick colour, 0 to 1: the newest beat's tick while the
/// next beat is known (`locked`), times the beat reaction's `gain`.
pub fn tick(facts: &Facts, locked: bool, gain: f32) -> f32 {
    match facts.beats[0] {
        Some(beat) if locked => {
            let strength = beat.strength.clamp(0.0, 1.0);
            (TICK_BASE + (1.0 - TICK_BASE) * strength) * (-beat.age / TICK_DECAY).exp() * gain
        }
        _ => 0.0,
    }
}

/// The size and the lines of a title.
#[derive(Debug, Clone, PartialEq)]
pub struct Fitted {
    pub size: i32,
    pub lines: Vec<String>,
}

/// `title` in upper case, fitted to the column; `width` measures a string at a size.
pub fn fit(title: &str, width: &dyn Fn(i32, &str) -> i32) -> Fitted {
    let text = title.to_uppercase();
    let wrapped = |size: i32| wrap::wrap_lines(&text, COLUMN, &|s| width(size, s));
    // Above the smallest size no word may be broken: a word wider than the column takes a smaller
    // size instead.
    for &size in &SIZES[..SIZES.len() - 1] {
        if text.split_whitespace().any(|w| width(size, w) > COLUMN) {
            continue;
        }
        let lines = wrapped(size);
        if lines.len() <= LINES {
            return Fitted { size, lines };
        }
    }
    let size = SIZES[SIZES.len() - 1];
    let mut lines = wrapped(size);
    if lines.len() > LINES {
        let rest = lines.split_off(LINES - 1).join(" ");
        lines.push(wrap::ellipsize(&rest, COLUMN, &|s| width(size, s)));
    }
    Fitted { size, lines }
}

/// From one baseline to the next.
pub fn pitch(size: i32) -> f32 {
    size as f32 * (CAP_HEIGHT + LEADING)
}

/// Each line's baseline, top first; the last lies on the plane.
pub fn baselines(layout: Layout, fitted: &Fitted) -> impl Iterator<Item = f32> + '_ {
    let n = fitted.lines.len();
    let pitch = pitch(fitted.size);
    (0..n).map(move |j| layout.plane() - (n - 1 - j) as f32 * pitch)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fixed-width stand-in for a font: half the size per character.
    fn width(size: i32, text: &str) -> i32 {
        text.chars().count() as i32 * size / 2
    }

    #[test]
    fn a_short_title_keeps_the_largest_size() {
        let fitted = fit("Neon", &width);
        assert_eq!(fitted.size, SIZES[0]);
        assert_eq!(fitted.lines, ["NEON"]);
    }

    #[test]
    fn every_line_fits_its_column_at_every_size() {
        let words = "harbour lights over the quay at night ";
        for n in 1..=300 {
            let spaced: String = words.chars().cycle().take(n).collect();
            let solid: String = "x".repeat(n);
            for title in [spaced, solid] {
                let fitted = fit(&title, &width);
                assert!(SIZES.contains(&fitted.size));
                assert!(
                    (1..=LINES).contains(&fitted.lines.len()) || title.trim().is_empty(),
                    "{title:?}: {:?}",
                    fitted.lines
                );
                for line in &fitted.lines {
                    assert!(
                        width(fitted.size, line) <= COLUMN,
                        "{line:?} at {}",
                        fitted.size
                    );
                }
            }
        }
    }

    #[test]
    fn a_word_as_wide_as_the_column_fits() {
        // Eight letters at 140 are exactly the column.
        assert_eq!(fit("Abcdefgh", &width).size, 140);
    }

    #[test]
    fn a_line_is_its_cap_height_and_its_gap_apart() {
        assert!((pitch(100) - 103.0).abs() < 1e-3, "{}", pitch(100));
    }

    #[test]
    fn a_word_too_wide_for_the_column_takes_a_smaller_size() {
        // Ten letters are 700 px at 140 and 540 px at 108: one line at 108, not broken at 140.
        let fitted = fit("Wonderwall", &width);
        assert_eq!(
            (fitted.size, fitted.lines),
            (108, vec!["WONDERWALL".to_owned()])
        );
    }

    #[test]
    fn a_title_that_fits_at_a_larger_size_is_not_shrunk() {
        // Three lines at the largest size: it stays there.
        let fitted = fit("aaaaaaa bbbbbbb ccccccc", &width);
        assert_eq!((fitted.size, fitted.lines.len()), (SIZES[0], LINES));
    }

    #[test]
    fn a_title_too_long_for_the_smallest_size_ends_with_an_ellipsis() {
        let long = "word ".repeat(80);
        let fitted = fit(&long, &width);
        assert_eq!(fitted.size, *SIZES.last().unwrap());
        assert_eq!(fitted.lines.len(), LINES);
        assert!(fitted.lines[LINES - 1].ends_with('…'));
        let solid = fit(&"x".repeat(300), &width);
        assert!(solid.lines[LINES - 1].ends_with('…'));
    }

    #[test]
    fn the_title_is_upper_case() {
        assert_eq!(fit("Straße", &width).lines, ["STRASSE"]);
    }

    #[test]
    fn the_last_baseline_lies_on_the_plane_and_lines_keep_their_pitch() {
        let layout = Layout { dx: 0.0, dy: 9.0 };
        let fitted = fit("aaaaaaa bbbbbbb ccccccc", &width);
        let lines: Vec<f32> = baselines(layout, &fitted).collect();
        assert_eq!(lines.len(), fitted.lines.len());
        assert_eq!(*lines.last().unwrap(), layout.plane());
        for pair in lines.windows(2) {
            assert!((pair[1] - pair[0] - pitch(fitted.size)).abs() < 1e-3);
        }
        // The gap between lines is more than the letters' height: they never touch.
        assert!(pitch(SIZES[0]) > CAP_HEIGHT * SIZES[0] as f32);
    }

    mod tick {
        use super::super::*;
        use crate::music::{Beat, FPeak, Facts, Source};
        use crate::react::BANDS;

        fn heard(age: f32, strength: f32) -> Facts {
            Facts {
                source: Source::Server,
                confidence: 1.0,
                downbeats: true,
                beats: [
                    Some(Beat {
                        id: 3,
                        age,
                        strength,
                        downbeat: false,
                    }),
                    None,
                    None,
                ],
                next: None,
                onsets: [None; 3],
                levels: [0.0; BANDS],
                f_peak: FPeak {
                    hz: 0.0,
                    amplitude: 0.0,
                },
                loudness: 0.5,
                gate: true,
                energy: 0.5,
            }
        }

        fn near(a: f32, b: f32) -> bool {
            (a - b).abs() < 1e-5
        }

        #[test]
        fn the_title_ticks_on_a_beat() {
            assert!(near(tick(&heard(0.0, 1.0), true, 1.0), 1.0));
            assert!(near(tick(&heard(0.0, 0.0), true, 1.0), TICK_BASE));
            let later = tick(&heard(TICK_DECAY, 1.0), true, 1.0);
            assert!(near(later, (-1.0f32).exp()), "{later}");
            assert!(near(tick(&heard(0.0, 1.0), true, 0.5), 0.5));
        }

        #[test]
        fn no_tick_before_the_lock_with_off_or_without_a_beat() {
            assert_eq!(tick(&heard(0.0, 1.0), false, 1.0), 0.0);
            assert_eq!(tick(&heard(0.0, 1.0), true, 0.0), 0.0);
            let mut none = heard(0.0, 1.0);
            none.beats = [None; 3];
            assert_eq!(tick(&none, true, 1.0), 0.0);
        }
    }
}
