//! The start intro's timeline (motion guide 8.3), as numbers: where the figure's dot is at `ms`
//! after launch, how big it pops, which ghosts trail it and how far the hand-over has gone. The
//! screen that draws it and the hand-over targets build on these.
//!
//! The dot rises 1 -> 2 -> 3 -> 4 in a quick half-bar (the first 375 ms), then runs the bar
//! 4 -> 1 -> 2 -> 3 -> 4 -> 1 and lands on beat 1 at 1500 ms with the biggest pop.

// Nothing runs the intro yet: the screen that plays it comes with the next piece.
#![allow(dead_code)]

use crate::anim::Curve;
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
pub const LAND_PHASE: f32 = 8.0;
/// A pop on a beat, and the one on the landing.
const PEAK: f32 = 1.30;
const LAND_PEAK: f32 = 1.40;
/// How far back each ghost of the trail looks.
pub const TRAIL_MS: [f32; 5] = [16.0, 32.0, 48.0, 64.0, 80.0];

/// How long frame 0 stands still before the rise, so the rise is not lost while the OS is still
/// taking its splash away: the splash and frame 0 are the same picture.
pub const HOLD_MS: f32 = 150.0;
/// A key during the intro takes the dot to its next beat point in this long, and the intro ends.
pub const SKIP_MS: f32 = 250.0;

/// The intro's time `since_swap_ms` after the first swap: 0 during the hold.
pub fn clock(since_swap_ms: f32) -> f32 {
    (since_swap_ms - HOLD_MS).max(0.0)
}

/// A key pressed at `at` ms: from where the dot is, it runs to the next beat point over
/// [`SKIP_MS`] with an `OUT` curve, and the intro is over.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Skip {
    at: f32,
    from: f32,
    to: f32,
}

impl Skip {
    pub fn at(ms: f32) -> Self {
        let from = phase(ms);
        // The next whole beat point ahead; on one exactly, the one after.
        Self {
            at: ms,
            from,
            to: from.floor() + 1.0,
        }
    }

    /// How far the run has gone, 0 to 1, `OUT`.
    fn done(&self, ms: f32) -> f32 {
        let u = ((ms - self.at) / SKIP_MS).clamp(0.0, 1.0);
        1.0 - (1.0 - u).powi(3)
    }
}

/// The dot's phase at `ms`, after a key if there was one.
pub fn phase_with(ms: f32, skip: Option<Skip>) -> f32 {
    match skip {
        Some(skip) if ms >= skip.at => skip.from + (skip.to - skip.from) * skip.done(ms),
        _ => phase(ms),
    }
}

/// The dot's radius factor at `ms`: after a key the pop it had falls away with the run.
pub fn pop_with(ms: f32, skip: Option<Skip>) -> f32 {
    match skip {
        Some(skip) if ms >= skip.at => 1.0 + (dot_pop(skip.at) - 1.0) * (1.0 - skip.done(ms)),
        _ => dot_pop(ms),
    }
}

/// The ghosts of the trail at `ms`, after a key if there was one.
pub fn trail_with(ms: f32, skip: Option<Skip>) -> Vec<f32> {
    if ms < RISE_MS {
        return Vec::new();
    }
    TRAIL_MS
        .iter()
        .map(|back| phase_with(ms - back, skip))
        .collect()
}

/// Whether the intro has run its course: it landed, or the run after a key is done.
pub fn finished(ms: f32, skip: Option<Skip>) -> bool {
    ms >= LAND_MS || skip.is_some_and(|skip| ms >= skip.at + SKIP_MS)
}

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

/// How far the real screen has come in, 0 at the landing to 1 [`HAND_OVER_MS`] later: what the
/// flat splash colour laid over it lets through, so the screen is not cut in at the landing.
pub fn entry(ms_since_landing: f32) -> f32 {
    Curve::InOut.at((ms_since_landing / HAND_OVER_MS).clamp(0.0, 1.0))
}

/// The dot's radius factor `ms` after the landing: the intro's own pop goes on (so nothing jumps
/// where the intro stops drawing) and falls away as the figure arrives, to the size of the status
/// line's figure.
pub fn flight_pop(ms_since_landing: f32) -> f32 {
    1.0 + (dot_pop(LAND_MS + ms_since_landing) - 1.0) * (1.0 - flight(ms_since_landing))
}

/// The ghosts `ms` after the landing: they run into the dot, which is on beat 1 for good.
pub fn flight_trail(ms_since_landing: f32) -> Vec<f32> {
    trail(LAND_MS + ms_since_landing)
}

/// The big figure's flight into the status-line figure takes this long after the landing.
pub const FLIGHT_MS: f32 = 700.0;

/// How far the flight has gone, 0 at the landing to 1 after 700 ms, on the `EXPO` curve.
pub fn flight(ms_since_landing: f32) -> f32 {
    Curve::Expo.at((ms_since_landing / FLIGHT_MS).clamp(0.0, 1.0))
}

/// The figure's box (left, top, side) on its way from the landing box to `target`.
pub fn flight_box(progress: f32, target: (f32, f32, f32)) -> (f32, f32, f32) {
    let mix = |from: f32, to: f32| from + (to - from) * progress;
    (
        mix(BOX.0, target.0),
        mix(BOX.1, target.1),
        mix(BOX.2, target.2),
    )
}

/// The stroke and the dot (RGBA, 0 to 1) on the way from the intro's colours to the status
/// line's: the stroke to the text colour at 0.35, the dot to the accent.
pub fn flight_colours(
    progress: f32,
    text: [u8; 3],
    acc: [u8; 3],
    end_alpha: f32,
) -> ([f32; 4], [f32; 4]) {
    let unit = |c: u8| f32::from(c) / 255.0;
    let mix = |from: [u8; 3], to: [u8; 3], alpha: f32| {
        let channel = |i: usize| unit(from[i]) + (unit(to[i]) - unit(from[i])) * progress;
        [channel(0), channel(1), channel(2), alpha]
    };
    (
        mix(STROKE, text, 1.0 + (end_alpha - 1.0) * progress),
        mix(DOT, acc, 1.0),
    )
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

    #[test]
    fn the_real_screen_comes_in_over_the_hand_over_and_not_in_one_frame() {
        assert_eq!(entry(0.0), 0.0);
        assert_eq!(entry(HAND_OVER_MS), 1.0);
        assert_eq!(entry(5_000.0), 1.0);
        let mut last = 0.0;
        for ms in 0..=600 {
            let e = entry(ms as f32);
            assert!(e >= last, "{ms} ms");
            last = e;
        }
        assert!(entry(30.0) < 0.05, "it starts softly, not with a step");
    }

    #[test]
    fn the_dot_goes_on_from_the_last_frame_of_the_intro_into_the_flight_and_settles() {
        // No jump where the intro stops drawing and the flight takes over.
        assert!((flight_pop(0.0) - dot_pop(LAND_MS)).abs() < 1e-6);
        assert_eq!(flight_trail(0.0), trail(LAND_MS));
        // The landing's pop is part of the flight, and is gone where the figure arrives.
        assert!(flight_pop(35.0) > 1.15, "the landing still pops");
        assert_eq!(flight_pop(FLIGHT_MS), 1.0);
        let mut last = f32::MAX;
        for ms in (100..=700).step_by(10) {
            let p = flight_pop(ms as f32);
            assert!(p <= last + 1e-6, "{ms} ms");
            last = p;
        }
        // The ghosts run into the dot once it has landed.
        assert!(flight_trail(100.0).iter().all(|&g| g == LAND_PHASE));
    }

    #[test]
    fn frame_0_holds_for_150_ms_after_the_first_swap() {
        assert_eq!(clock(0.0), 0.0);
        assert_eq!(clock(149.0), 0.0);
        assert!((clock(650.0) - 500.0).abs() < 1e-3);
    }

    #[test]
    fn a_key_runs_the_dot_to_its_next_beat_point_in_250_ms_without_a_jump() {
        let key = 600.0;
        let skip = Some(Skip::at(key));
        let before = phase_with(key - 0.01, skip);
        let at = phase_with(key, skip);
        assert!((before - at).abs() < 0.02, "no jump: {before} {at}");
        let from = phase(key);
        let end = phase_with(key + SKIP_MS, skip);
        assert!((end - (from.floor() + 1.0)).abs() < 1e-4, "the next point");
        assert_eq!(phase_with(key + 1_000.0, skip), end, "it stays there");
        let mut last = at;
        for step in 1..=25 {
            let now = phase_with(key + step as f32 * 10.0, skip);
            assert!(now >= last - 1e-6, "it only runs forwards");
            assert!(now - last < 0.6, "no leap: {last} to {now}");
            last = now;
        }
        assert_eq!(phase_with(300.0, skip), phase(300.0), "before the key");
    }

    #[test]
    fn a_key_on_a_beat_point_goes_on_to_the_next_one() {
        let skip = Some(Skip::at(0.0));
        assert!((phase_with(SKIP_MS, skip) - 1.0).abs() < 1e-4);
        let skip = Some(Skip::at(375.0));
        assert!((phase_with(375.0 + SKIP_MS, skip) - 4.0).abs() < 1e-4);
    }

    #[test]
    fn the_pop_falls_away_and_the_trail_follows_the_run() {
        let skip = Some(Skip::at(1_500.0 - 10.0));
        let popped = dot_pop(1_490.0);
        assert!(popped > 1.0);
        assert!((pop_with(1_490.0, skip) - popped).abs() < 1e-4);
        assert!((pop_with(1_490.0 + SKIP_MS, skip) - 1.0).abs() < 1e-4);
        assert_eq!(pop_with(100.0, None), dot_pop(100.0));
        let ghosts = trail_with(800.0, skip);
        assert_eq!(ghosts.len(), 5);
        assert_eq!(ghosts, trail(800.0), "before the key it is the plain trail");
        assert!(trail_with(300.0, skip).is_empty());
        assert!(trail_with(374.9, skip).is_empty());
        assert_eq!(
            trail_with(375.0, skip).len(),
            5,
            "the trail starts at 375 ms"
        );
        assert_eq!(trail_with(375.0, None).len(), 5);
        // Before the key the pop is the plain one, not the one the key froze: at 1310 ms the dot is
        // 35 ms past beat point 7 (the full 1.30) while at 1490 ms it has fallen well below that.
        assert!((pop_with(1_310.0, skip) - dot_pop(1_310.0)).abs() < 1e-6);
        assert!(dot_pop(1_310.0) - popped > 0.1, "the two pops differ");
        let after = trail_with(1_490.0 + 100.0, skip);
        assert!((after[0] - phase_with(1_490.0 + 84.0, skip)).abs() < 1e-5);
    }

    #[test]
    fn the_intro_ends_at_the_landing_or_250_ms_after_a_key() {
        assert!(!finished(1_499.0, None));
        assert!(finished(1_500.0, None));
        let skip = Some(Skip::at(400.0));
        assert!(!finished(649.0, skip));
        assert!(finished(650.0, skip));
        assert!(finished(400.0 + SKIP_MS, Some(Skip::at(400.0))));
        let late = Some(Skip::at(1_400.0));
        assert!(finished(1_500.0, late), "the landing ends it as well");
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

    #[test]
    fn the_flight_runs_over_700_ms_on_the_expo_curve() {
        assert_eq!(flight(-10.0), 0.0);
        assert_eq!(flight(0.0), 0.0);
        assert_eq!(flight(700.0), 1.0);
        assert_eq!(flight(5_000.0), 1.0);
        let early = flight(100.0);
        assert!(
            early > 100.0 / 700.0,
            "expo: most of the way early: {early}"
        );
        // Progress is the time over 700 ms: halfway through the time is Expo's value at 0.5, short of
        // the end (a product instead of the quotient would be at 1.0 from the first millisecond).
        assert_eq!(flight(350.0), Curve::Expo.at(0.5));
        assert!(flight(350.0) < 0.99, "{}", flight(350.0));
        assert_eq!(flight(100.0), Curve::Expo.at(100.0 / 700.0));
        let mut last = 0.0;
        for ms in 0..=700 {
            let p = flight(ms as f32);
            assert!(p >= last, "{ms} ms");
            last = p;
        }
    }

    #[test]
    fn the_flight_box_goes_from_the_landing_box_to_the_status_figure() {
        let target = (1200.0, 410.0, 32.0);
        assert_eq!(flight_box(0.0, target), BOX);
        assert_eq!(flight_box(1.0, target), target);
        let half = flight_box(0.5, target);
        assert_eq!(half, (1005.0, 385.0, 166.0));
    }

    #[test]
    fn the_flight_glides_the_stroke_to_the_text_at_035_and_the_dot_to_the_accent() {
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
        let text = [200, 100, 0];
        let acc = [0, 255, 51];
        let (stroke, dot) = flight_colours(0.0, text, acc, 0.35);
        assert!(near(
            stroke,
            [253.0 / 255.0, 240.0 / 255.0, 185.0 / 255.0, 1.0]
        ));
        assert!(near(dot, [184.0 / 255.0, 53.0 / 255.0, 192.0 / 255.0, 1.0]));
        let (stroke, dot) = flight_colours(1.0, text, acc, 0.35);
        assert!(near(stroke, [200.0 / 255.0, 100.0 / 255.0, 0.0, 0.35]));
        assert!(near(dot, [0.0, 1.0, 51.0 / 255.0, 1.0]));
        let (stroke, _) = flight_colours(0.5, text, acc, 0.35);
        assert!((stroke[3] - 0.675).abs() < 1e-6);
    }
}
