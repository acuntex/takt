//! The track change as a timeline: easing curves and where each moving part is after so many
//! milliseconds. Pure functions; `scene` turns the poses into rectangles and tints.
//!
//! Numbers and curves are the mockup's `layers()`.

/// When a transition is over and only the new scene remains.
pub const DONE_MS: f32 = 1500.0;

/// A CSS `cubic-bezier(x1, y1, x2, y2)` timing function.
#[derive(Clone, Copy)]
pub struct Bezier(f32, f32, f32, f32);

pub const EASE_IN_OUT: Bezier = Bezier::new(0.42, 0.0, 0.58, 1.0);
pub const EXPO_OUT: Bezier = Bezier::new(0.16, 1.0, 0.3, 1.0);

impl Bezier {
    pub const fn new(x1: f32, y1: f32, x2: f32, y2: f32) -> Self {
        Self(x1, y1, x2, y2)
    }

    /// The eased value for progress `x` in 0 to 1.
    pub fn at(self, x: f32) -> f32 {
        if x <= 0.0 {
            return 0.0;
        }
        if x >= 1.0 {
            return 1.0;
        }
        let axis = |a: f32, b: f32, t: f32| {
            let u = 1.0 - t;
            3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
        };
        // Solve axis_x(t) = x by bisection; 24 halvings are far below a pixel.
        let (mut low, mut high) = (0.0_f32, 1.0_f32);
        for _ in 0..24 {
            let mid = (low + high) / 2.0;
            if axis(self.0, self.2, mid) < x {
                low = mid;
            } else {
                high = mid;
            }
        }
        axis(self.1, self.3, (low + high) / 2.0).clamp(0.0, 1.0)
    }
}

/// Offset in pixels, scale and opacity of a moving part, relative to its resting place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub dx: f32,
    pub dy: f32,
    pub scale: f32,
    pub alpha: f32,
}

/// How far a part with `delay` and `duration` has come after `ms`, 0 to 1.
fn done(ms: f32, delay: f32, duration: f32) -> f32 {
    ((ms - delay) / duration).clamp(0.0, 1.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Replace at once: the first screen, or the same one again.
    Cut,
    /// One empty screen to another: the column crossfades and the symbol stays.
    EmptySwap,
}

/// How the empty screen `new` replaces `old` (which empty screen each is).
pub fn kind(old: Option<u8>, new: u8) -> Kind {
    match old {
        Some(old) if old != new => Kind::EmptySwap,
        _ => Kind::Cut,
    }
}

/// One of the three dots of the connecting screen after `ms` on screen: opacity and scale. Each
/// loops every 1.2 s, rising from 0.25 and 0.8 to 1 and 1 at 40 % of the loop and back; the dots
/// start 0.2 s apart, and a dot that has not started rests.
pub fn dot_pulse(ms: f32, index: usize) -> (f32, f32) {
    let local = ms - 200.0 * index as f32;
    let phase = if local <= 0.0 {
        0.0
    } else {
        (local / 1200.0).fract()
    };
    let up = if phase < 0.4 {
        phase / 0.4
    } else {
        1.0 - (phase - 0.4) / 0.6
    };
    (0.25 + 0.75 * up, 0.8 + 0.2 * up)
}

/// How long a swap takes for the scene's own content: two empty screens 400 ms.
pub fn swap_ms(kind: Kind) -> Option<f32> {
    match kind {
        Kind::EmptySwap => Some(400.0),
        Kind::Cut => None,
    }
}

/// How far a swapped-in scene has come after `ms`.
pub fn swap_in(kind: Kind, ms: f32) -> f32 {
    swap_ms(kind).map_or(1.0, |dur| EASE_IN_OUT.at(done(ms, 0.0, dur)))
}

/// How visible a swapped-out scene is `ms` after it started to leave, from `from`.
pub fn swap_out(kind: Kind, from: f32, ms: f32) -> f32 {
    from * (1.0 - swap_in(kind, ms))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn two_kinds_of_empty_screen_swap() {
        assert_eq!(kind(Some(1), 2), Kind::EmptySwap);
        assert_eq!(kind(Some(2), 2), Kind::Cut, "the same screen again");
        assert_eq!(kind(None, 2), Kind::Cut, "the first screen");
    }

    #[test]
    fn two_empty_screens_swap_over_400_ms() {
        assert_eq!(swap_in(Kind::EmptySwap, 0.0), 0.0);
        assert!(close(swap_in(Kind::EmptySwap, 200.0), 0.5));
        assert_eq!(swap_in(Kind::EmptySwap, 400.0), 1.0);
        assert_eq!(swap_in(Kind::Cut, 0.0), 1.0, "not a swap: nothing to ease");
        assert!(close(swap_out(Kind::EmptySwap, 0.8, 200.0), 0.4));
        assert_eq!(swap_out(Kind::EmptySwap, 0.8, 400.0), 0.0);
    }

    #[test]
    fn a_bezier_runs_from_zero_to_one_and_stays_inside() {
        for curve in [
            Bezier::new(0.4, 0.0, 1.0, 1.0),
            Bezier::new(0.16, 1.0, 0.3, 1.0),
            Bezier::new(0.42, 0.0, 0.58, 1.0),
        ] {
            assert!(close(curve.at(0.0), 0.0) && close(curve.at(1.0), 1.0));
            let mut last = 0.0;
            for i in 0..=100 {
                let y = curve.at(i as f32 / 100.0);
                assert!((0.0..=1.0001).contains(&y) && y >= last - 1e-4, "{i}: {y}");
                last = y;
            }
        }
    }

    #[test]
    fn css_ease_in_out_is_half_at_the_middle() {
        assert!(close(EASE_IN_OUT.at(0.5), 0.5));
        assert!(EASE_IN_OUT.at(0.25) < 0.25 && EASE_IN_OUT.at(0.75) > 0.75);
    }

    #[test]
    fn a_dot_pulses_between_quarter_and_full_and_the_dots_are_staggered() {
        let (alpha, scale) = dot_pulse(0.0, 0);
        assert!((alpha - 0.25).abs() < 1e-4 && (scale - 0.8).abs() < 1e-4);
        let (alpha, scale) = dot_pulse(480.0, 0);
        assert!(
            (alpha - 1.0).abs() < 1e-4 && (scale - 1.0).abs() < 1e-4,
            "peak at 40 %"
        );
        let (alpha, _) = dot_pulse(1200.0, 0);
        assert!((alpha - 0.25).abs() < 1e-4, "the loop is 1.2 s");
        assert_eq!(dot_pulse(680.0, 1), dot_pulse(480.0, 0), "0.2 s apart");
        assert_eq!(dot_pulse(880.0, 2), dot_pulse(480.0, 0));
        assert_eq!(dot_pulse(100.0, 2).0, 0.25, "not started yet: at rest");
        // Half way up (a fifth of the loop) and half way down (seven tenths of it).
        for ms in [240.0, 840.0] {
            let (alpha, scale) = dot_pulse(ms, 0);
            assert!((alpha - 0.625).abs() < 1e-4, "{ms}: {alpha}");
            assert!((scale - 0.9).abs() < 1e-4, "{ms}: {scale}");
        }
    }
}
