//! The Taktfigur's motion: where its dot is on the logo's path for a phase φ, and how it pops on
//! a beat (motion guide 8.1). Pure numbers: the widget that draws the stroke and the dot, and the
//! rules that drive φ, build on it.
//!
//! φ runs from 0 to 4 and wraps: φ = 0 is beat 1 (the bottom of the stem), 1 the left, 2 the
//! right, 3 the top. Segment k = floor(φ) runs from beat point k to k + 1; the last one, from the
//! top down the stem, closes the bar.

// The widget that draws the figure comes in the next piece.
#![cfg_attr(not(test), allow(dead_code))]

use crate::react::Reaction;
use crate::shapes::symbol_points;

/// What every Taktfigur shows of its dot at a moment: where it is, how big, the ghosts behind it
/// and the light's breath. All figures (status, idle, the splash's waiting and flying one) get
/// it from here, so they behave alike: the music's beats move them all the same way, and a
/// figure that has a motion of its own when no beat comes (the splash) names it as a fallback.
pub struct Dot {
    pub phase: f32,
    pub pop: f32,
    /// Phases of the ghost dots, newest first (empty: none).
    pub trail: Vec<f32>,
    /// The alpha of the light behind the dot, 0 to 0.3.
    pub breath: f32,
}

impl Dot {
    /// The dot of the beats: the reaction's phase and pop (rest: beat 1, size 1).
    pub fn beats(react: &Reaction) -> Self {
        Self {
            phase: react.conduct,
            pop: react.pop,
            trail: Vec::new(),
            breath: 0.3 * ((react.pop - 1.0) / 0.3).clamp(0.0, 1.0),
        }
    }

    /// The dot of the beats once one has come (`heard`: the caller latches it, so the dot never
    /// goes back to the fallback between two beats or after they stop); before that, `fallback`.
    pub fn follow(heard: bool, react: &Reaction, fallback: impl FnOnce() -> Self) -> Self {
        if heard {
            Self::beats(react)
        } else {
            fallback()
        }
    }

    /// Whether a beat has moved the figure: the dot has walked off beat 1, or it pops.
    pub fn heard(react: &Reaction) -> bool {
        react.conduct > 0.0 || react.pop > 1.001
    }
}

/// The polyline index of each beat point; the top is both the end (73) and the start (0).
const BEAT_AT: [usize; 4] = [1, 25, 49, 73];

pub struct Path {
    points: Vec<(f32, f32)>,
    /// The polyline index each segment starts and ends at (in order of travel).
    segments: [Vec<usize>; 4],
    /// Each segment's length in units, to place the dot by arc length.
    lengths: [f32; 4],
}

impl Path {
    pub fn new() -> Self {
        let points = symbol_points();
        let segments = [
            (BEAT_AT[0]..=BEAT_AT[1]).collect::<Vec<_>>(),
            (BEAT_AT[1]..=BEAT_AT[2]).collect(),
            (BEAT_AT[2]..=BEAT_AT[3]).collect(),
            // From the top down the stem: index 0 is the same point as 73.
            vec![0, 1],
        ];
        let lengths = [0, 1, 2, 3].map(|k| arc(&points, &segments[k]));
        Self {
            points,
            segments,
            lengths,
        }
    }

    /// The dot's position in the logo's 100 x 100 units at phase `phi`.
    pub fn at(&self, phi: f32) -> (f32, f32) {
        let phi = phi.rem_euclid(4.0);
        let k = (phi.floor() as usize).min(3);
        let along = ease(phi - k as f32) * self.lengths[k];
        let mut left = along;
        for pair in self.segments[k].windows(2) {
            let (a, b) = (self.points[pair[0]], self.points[pair[1]]);
            let len = distance(a, b);
            if left <= len || pair[1] == *self.segments[k].last().unwrap_or(&0) {
                let t = if len > 0.0 {
                    (left / len).min(1.0)
                } else {
                    0.0
                };
                return (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            }
            left -= len;
        }
        self.points[*self.segments[k].last().unwrap_or(&0)]
    }
}

fn distance(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt()
}

fn arc(points: &[(f32, f32)], indices: &[usize]) -> f32 {
    indices
        .windows(2)
        .map(|pair| distance(points[pair[0]], points[pair[1]]))
        .sum()
}

/// How far along a segment's arc the dot is at progress `u` (0 to 1): it speeds up into each beat
/// (the logo page's curve).
pub fn ease(u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    let smooth = u * u * (3.0 - 2.0 * u);
    0.35 * smooth + 0.65 * u.powf(2.2)
}

/// The dot's radius factor `ms` after it reached a beat point: up to `peak` over 35 ms, then back
/// with e^(-t / 250 ms). Before the beat (negative `ms`) it is 1.
pub fn pop(ms: f32, peak: f32) -> f32 {
    if ms <= 0.0 {
        1.0
    } else if ms < 35.0 {
        1.0 + (peak - 1.0) * ms / 35.0
    } else {
        1.0 + (peak - 1.0) * (-(ms - 35.0) / 250.0).exp()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: (f32, f32), b: (f32, f32), within: f32) -> bool {
        distance(a, b) <= within
    }

    #[test]
    fn the_dot_lands_on_the_four_beat_points() {
        let path = Path::new();
        assert!(near(path.at(0.0), (50.0, 82.0), 0.5), "{:?}", path.at(0.0));
        assert!(near(path.at(1.0), (15.0, 64.0), 0.5), "{:?}", path.at(1.0));
        assert!(near(path.at(2.0), (85.0, 64.0), 0.5), "{:?}", path.at(2.0));
        assert!(near(path.at(3.0), (50.0, 10.0), 0.5), "{:?}", path.at(3.0));
    }

    #[test]
    fn the_dot_never_jumps_across_the_wrap_or_anywhere_else() {
        let path = Path::new();
        assert!(near(path.at(3.999), path.at(0.0), 1.0));
        assert!(near(path.at(4.0), path.at(0.0), 0.01), "φ wraps");
        assert!(
            near(path.at(-0.001), path.at(3.999), 0.01),
            "and so does a negative one"
        );
        let mut last = path.at(0.0);
        for step in 1..=4000 {
            let here = path.at(step as f32 * 0.001);
            assert!(
                distance(last, here) < 1.5,
                "step {step}: {last:?} to {here:?}"
            );
            last = here;
        }
    }

    #[test]
    fn the_dot_runs_down_the_stem_in_the_last_segment() {
        let path = Path::new();
        let (x, y) = path.at(3.5);
        assert!((x - 50.0).abs() < 0.01, "the stem is straight: {x}");
        assert!(y > 10.0 && y < 82.0, "{y}");
    }

    #[test]
    fn the_ease_runs_from_0_to_1_and_only_forwards() {
        assert_eq!(ease(0.0), 0.0);
        assert!((ease(1.0) - 1.0).abs() < 1e-6);
        let mut last = 0.0;
        for step in 1..=1000 {
            let e = ease(step as f32 / 1000.0);
            assert!(e >= last, "step {step}");
            last = e;
        }
        assert!(ease(0.5) < 0.5, "it speeds up into the beat");
        // The logo page's curve: 0.35 smoothstep + 0.65 u^2.2, pinned at three points.
        for (u, want) in [(0.25, 0.085_475), (0.5, 0.316_464), (0.75, 0.640_494)] {
            assert!((ease(u) - want).abs() < 1e-4, "ease({u}) = {}", ease(u));
        }
    }

    #[test]
    fn the_pop_rises_in_35_ms_and_falls_back_slowly() {
        assert_eq!(pop(-10.0, 1.3), 1.0);
        assert!((pop(35.0, 1.3) - 1.3).abs() < 1e-6);
        assert!(pop(17.5, 1.3) > 1.0 && pop(17.5, 1.3) < 1.3);
        // The rise is linear: halfway through its 35 ms it is halfway up (peak - 1 = 0.3).
        assert!((pop(17.5, 1.3) - 1.15).abs() < 1e-6, "{}", pop(17.5, 1.3));
        assert!((pop(7.0, 1.5) - 1.1).abs() < 1e-6, "{}", pop(7.0, 1.5));
        assert!((pop(285.0, 1.3) - (1.0 + 0.3 * (-1.0_f32).exp())).abs() < 1e-5);
        assert!(pop(2_000.0, 1.3) < 1.001);
    }

    fn reaction(conduct: f32, pop: f32) -> Reaction {
        Reaction {
            conduct,
            pop,
            ..Reaction::REST
        }
    }

    #[test]
    fn the_light_behind_the_dot_breathes_with_its_pop() {
        for (pop, breath) in [(1.0, 0.0), (1.15, 0.15), (1.3, 0.3), (1.6, 0.3)] {
            let got = Dot::beats(&reaction(0.0, pop)).breath;
            assert!((got - breath).abs() < 1e-6, "{pop}: {got}");
        }
    }

    #[test]
    fn a_beat_is_heard_once_the_dot_walks_or_pops() {
        assert!(!Dot::heard(&reaction(0.0, 1.0)));
        assert!(!Dot::heard(&reaction(0.0, 1.001)));
        assert!(Dot::heard(&reaction(0.0, 1.01)));
        assert!(Dot::heard(&reaction(0.5, 1.0)));
    }
}
