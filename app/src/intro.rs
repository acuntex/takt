//! The start intro's timeline (motion guide 8.3), as numbers: where the figure's dot is at `ms`
//! after launch, how big it pops, which ghosts trail it and how far the hand-over has gone. The
//! screen that draws it and the hand-over targets build on these.
//!
//! The dot rises 1 -> 2 -> 3 -> 4 in a quick half-bar (the first 375 ms), then runs the bar
//! 4 -> 1 -> 2 -> 3 -> 4 -> 1 and lands on beat 1 at 1500 ms with the biggest pop.

// Nothing runs the intro yet: the screen that plays it comes with the next piece.
#![allow(dead_code)]

use crate::figure::pop;

/// The room's colour before any light: the screen of the OS splash and of the first frame.
pub const BACKGROUND: [u8; 3] = [8, 8, 12];
/// The figure's box on the 1920 x 1080 screen (left, top, side) while the intro plays.
pub const BOX: (f32, f32, f32) = (810.0, 360.0, 300.0);
/// The stroke's colour (the logo's light) and the dot's (the neon).
pub const STROKE: [u8; 3] = [253, 240, 185];
pub const DOT: [u8; 3] = [184, 53, 192];

/// The anticipation half-bar ends here, the dot being on beat 4 (phase 3).
const RISE_MS: f32 = 375.0;
/// The dot lands on beat 1 here, ending the bar.
pub const LAND_MS: f32 = 1500.0;
/// The hand-over to the current screen takes this long after landing.
pub const HAND_OVER_MS: f32 = 600.0;
/// The phase at which the dot lands: two bars from where it began.
const LAND_PHASE: f32 = 8.0;
/// A pop on a beat, and the one on the landing.
const PEAK: f32 = 1.30;
const LAND_PEAK: f32 = 1.40;
/// How far back each ghost of the trail looks.
const TRAIL_MS: [f32; 5] = [16.0, 32.0, 48.0, 64.0, 80.0];

/// The dot's phase (0 to 4 wraps) `ms` after launch: 0 until launch, 3 at 375 ms, 8 at 1500 ms.
pub fn phase(ms: f32) -> f32 {
    if ms <= 0.0 {
        0.0
    } else if ms < RISE_MS {
        3.0 * ms / RISE_MS
    } else if ms < LAND_MS {
        3.0 + (LAND_PHASE - 3.0) * (ms - RISE_MS) / (LAND_MS - RISE_MS)
    } else {
        LAND_PHASE
    }
}

/// When the dot reaches beat point number `k` (k = 1 to 8 counting from the first).
fn arrival_ms(k: u32) -> f32 {
    let k = k as f32;
    if k <= 3.0 {
        RISE_MS * k / 3.0
    } else {
        RISE_MS + (LAND_MS - RISE_MS) * (k - 3.0) / (LAND_PHASE - 3.0)
    }
}

/// The dot's radius factor: the biggest of the pops of the beats it has reached.
pub fn dot_pop(ms: f32) -> f32 {
    (1..=8u32)
        .map(|k| {
            let peak = if k == 8 { LAND_PEAK } else { PEAK };
            pop(ms - arrival_ms(k), peak)
        })
        .fold(1.0, f32::max)
}

/// The phases of the five ghosts, newest first; none before the trail has started (375 ms).
pub fn trail(ms: f32) -> Vec<f32> {
    if ms < RISE_MS {
        return Vec::new();
    }
    TRAIL_MS.iter().map(|back| phase(ms - back)).collect()
}

/// How far the hand-over has gone, 0 at the landing to 1 600 ms later.
pub fn hand_over(ms: f32) -> f32 {
    ((ms - LAND_MS) / HAND_OVER_MS).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::figure::Path;

    #[test]
    fn the_phase_runs_from_beat_one_through_the_half_bar_to_the_landing() {
        assert_eq!(phase(-5.0), 0.0);
        assert_eq!(phase(0.0), 0.0);
        assert!(
            (phase(375.0) - 3.0).abs() < 1e-6,
            "beat 4 after the half-bar"
        );
        assert!((phase(125.0) - 1.0).abs() < 1e-5, "beat 2 after 125 ms");
        assert!((phase(937.5) - 5.5).abs() < 1e-5, "halfway through the bar");
        assert_eq!(phase(1_500.0), 8.0);
        assert_eq!(phase(9_000.0), 8.0, "it stays landed");
    }

    #[test]
    fn the_phase_never_goes_back() {
        let mut last = 0.0;
        for ms in 0..=2_000 {
            let p = phase(ms as f32);
            assert!(p >= last, "{ms} ms");
            last = p;
        }
    }

    #[test]
    fn the_dot_lands_where_it_began() {
        let path = Path::new();
        let (a, b) = (path.at(phase(0.0)), path.at(phase(1_500.0)));
        assert!((a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01);
    }

    #[test]
    fn the_landing_pops_bigger_than_a_beat() {
        assert_eq!(dot_pop(-1.0), 1.0);
        assert!((dot_pop(arrival_ms(5) + 35.0) - 1.30).abs() < 1e-4);
        for ms in [125.0, 250.0, 375.0, 825.0, 1_275.0] {
            assert!((dot_pop(ms + 35.0) - 1.30).abs() < 1e-4, "{ms} ms");
        }
        assert!((dot_pop(1_500.0 + 35.0) - 1.40).abs() < 1e-4);
        assert!(dot_pop(1_500.0 + 2_000.0) < 1.001);
    }

    #[test]
    fn the_trail_starts_with_the_bar_and_follows_the_dot_back_in_time() {
        assert!(trail(300.0).is_empty());
        let ghosts = trail(800.0);
        assert_eq!(trail(375.0).len(), 5, "on from 375 ms");
        assert!(trail(374.9).is_empty());
        assert_eq!(ghosts.len(), 5);
        assert!((ghosts[0] - phase(784.0)).abs() < 1e-6);
        assert!(
            ghosts.windows(2).all(|w| w[0] > w[1]),
            "older ghosts are further back"
        );
    }

    #[test]
    fn the_hand_over_starts_at_the_landing_and_takes_600_ms() {
        assert_eq!(hand_over(1_499.0), 0.0);
        assert!((hand_over(1_800.0) - 0.5).abs() < 1e-6);
        assert_eq!(hand_over(2_100.0), 1.0);
        assert_eq!(hand_over(5_000.0), 1.0);
    }

    /// The OS splash is the app's own frame 0 (see `scripts/app-splash.py`): the flat room colour
    /// everywhere outside the figure's box, the stroke and the dot inside it.
    #[test]
    fn the_os_splash_is_the_first_frame_flat_outside_the_figure() {
        let bytes = include_bytes!("../../packaging/splash.png");
        let splash = crate::pixels::decode(bytes).expect("the splash decodes");
        assert_eq!((splash.width, splash.height), (1920, 1080));
        let (left, top, side) = BOX;
        let mut figure = 0;
        let (mut stroke_seen, mut dot_seen) = (false, false);
        for (i, pixel) in splash.data.chunks(4).enumerate() {
            let (x, y) = ((i % 1920) as f32, (i / 1920) as f32);
            let rgb = [pixel[0], pixel[1], pixel[2]];
            if x >= left && x < left + side && y >= top && y < top + side {
                figure += usize::from(rgb != BACKGROUND);
                stroke_seen |= rgb == STROKE;
                dot_seen |= rgb == DOT;
            } else {
                assert_eq!(rgb, BACKGROUND, "pixel ({x}, {y}) is flat");
            }
        }
        assert!(figure > 5_000, "the figure is there: {figure} pixels");
        assert!(stroke_seen && dot_seen, "both colours at full strength");
    }
}
