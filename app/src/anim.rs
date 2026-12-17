//! The one animation system: five named curves and one tween that retargets from where it is. Everything that moves reads the same clock (the
//! `Instant` sampled once per frame), and a tween is evaluated against absolute time, so a late frame
//! lands where it should.

use std::time::{Duration, Instant};

/// A CSS `cubic-bezier(x1, y1, x2, y2)` timing function.
#[derive(Clone, Copy)]
pub struct Bezier(f32, f32, f32, f32);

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

/// The five curves of the motion guide; nothing else is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Curve {
    /// Things appearing or settling.
    Out,
    /// Arrivals with a long soft tail.
    Expo,
    /// Things leaving: accelerating.
    CoverOut,
    /// Crossfades and dimming in place.
    InOut,
    /// Only the press look.
    Lin,
}

impl Curve {
    pub fn at(self, x: f32) -> f32 {
        const OUT: Bezier = Bezier::new(0.2, 0.8, 0.2, 1.0);
        const EXPO: Bezier = Bezier::new(0.16, 1.0, 0.3, 1.0);
        const COVER_OUT: Bezier = Bezier::new(0.4, 0.0, 1.0, 1.0);
        const IN_OUT: Bezier = Bezier::new(0.42, 0.0, 0.58, 1.0);
        match self {
            Curve::Out => OUT.at(x),
            Curve::Expo => EXPO.at(x),
            Curve::CoverOut => COVER_OUT.at(x),
            Curve::InOut => IN_OUT.at(x),
            Curve::Lin => x.clamp(0.0, 1.0),
        }
    }
}

/// A value on its way to a target. A new target never finishes the running tween early and never
/// snaps: the next one starts from the value now, and takes the full duration scaled by how much of
/// the property's whole range is left to cover (at least 0.4 of it), so a half-finished move that is
/// told to go back returns quickly but still softly.
#[derive(Debug, Clone, Copy)]
pub struct Tween {
    from: f32,
    to: f32,
    t0: Instant,
    dur: Duration,
    curve: Curve,
    /// The property's whole range, for the retarget rule.
    span: f32,
}

impl Tween {
    /// At rest at `value`; `span` is the distance of the property's full move (1 for an alpha).
    pub fn new(value: f32, span: f32, now: Instant) -> Self {
        Self {
            from: value,
            to: value,
            t0: now,
            dur: Duration::ZERO,
            curve: Curve::Out,
            span: span.abs().max(f32::EPSILON),
        }
    }

    pub fn value(&self, now: Instant) -> f32 {
        if self.dur.is_zero() {
            return self.to;
        }
        let x = now.saturating_duration_since(self.t0).as_secs_f32() / self.dur.as_secs_f32();
        self.from + (self.to - self.from) * self.curve.at(x)
    }

    /// Aims at `to`, taking `full_ms` for the whole range along `curve`. The same target as now
    /// changes nothing.
    pub fn set(&mut self, now: Instant, to: f32, full_ms: f32, curve: Curve) {
        if (to - self.to).abs() < f32::EPSILON {
            return;
        }
        let from = self.value(now);
        let share = ((to - from).abs() / self.span).clamp(0.4, 1.0);
        *self = Self {
            from,
            to,
            t0: now,
            dur: Duration::from_micros((full_ms * share * 1000.0).round() as u64),
            curve,
            span: self.span,
        };
    }
}

/// How far a layer is open, 0 closed to 1 open: one way in and one way out, each with its own time
/// and curve; a change half-way goes on from where it is.
#[derive(Debug, Clone, Copy)]
pub struct Presence {
    tween: Tween,
    into: (f32, Curve),
    out: (f32, Curve),
}

impl Presence {
    /// `into` and `out` are (ms, curve) of opening and closing. Starts closed.
    pub fn new(into: (f32, Curve), out: (f32, Curve), now: Instant) -> Self {
        Self {
            tween: Tween::new(0.0, 1.0, now),
            into,
            out,
        }
    }

    pub fn set(&mut self, open: bool, now: Instant) {
        let ((ms, curve), to) = if open {
            (self.into, 1.0)
        } else {
            (self.out, 0.0)
        };
        self.tween.set(now, to, ms, curve);
    }

    pub fn value(&self, now: Instant) -> f32 {
        self.tween.value(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn a_target_one_epsilon_away_is_still_a_new_target() {
        let base = Instant::now();
        let mut tween = Tween::new(0.0, 1.0, base);
        tween.set(base, f32::EPSILON, 1000.0, Curve::Lin);
        assert_eq!(tween.value(ms(base, 1000)), f32::EPSILON);
    }

    #[test]
    fn the_curves_start_at_0_and_end_at_1() {
        for curve in [
            Curve::Out,
            Curve::Expo,
            Curve::CoverOut,
            Curve::InOut,
            Curve::Lin,
        ] {
            assert_eq!(curve.at(0.0), 0.0);
            assert_eq!(curve.at(1.0), 1.0);
            assert!(curve.at(0.5) > 0.0 && curve.at(0.5) < 1.0);
        }
        assert!(Curve::Out.at(0.2) > Curve::Lin.at(0.2), "out is fast first");
        assert!(
            Curve::CoverOut.at(0.2) < Curve::Lin.at(0.2),
            "cover-out accelerates"
        );
        assert_eq!(Curve::Lin.at(0.25), 0.25);
    }

    #[test]
    fn a_tween_runs_from_its_start_value_to_its_target_on_absolute_time() {
        let t0 = Instant::now();
        let mut tween = Tween::new(0.0, 1.0, t0);
        assert_eq!(tween.value(t0), 0.0);
        tween.set(t0, 1.0, 400.0, Curve::Lin);
        assert!((tween.value(ms(t0, 100)) - 0.25).abs() < 1e-3);
        // A frame that arrives late lands where it should, not behind.
        assert!((tween.value(ms(t0, 300)) - 0.75).abs() < 1e-3);
        assert_eq!(tween.value(ms(t0, 400)), 1.0);
        assert_eq!(tween.value(ms(t0, 5_000)), 1.0);
    }

    #[test]
    fn a_new_target_starts_from_the_current_value_and_scales_the_duration() {
        let t0 = Instant::now();
        let mut tween = Tween::new(0.0, 1.0, t0);
        tween.set(t0, 1.0, 1000.0, Curve::Lin);
        // Told to go back at 0.5: it starts at 0.5, never snaps, and takes half the time.
        tween.set(ms(t0, 500), 0.0, 1000.0, Curve::Lin);
        assert!((tween.value(ms(t0, 500)) - 0.5).abs() < 1e-3, "no jump");
        assert!(
            (tween.value(ms(t0, 750)) - 0.25).abs() < 1e-3,
            "half of 1000 ms"
        );
        assert_eq!(tween.value(ms(t0, 1000)), 0.0);
        // Almost back: the duration never drops below 0.4 of the full one.
        let mut tween = Tween::new(0.0, 1.0, t0);
        tween.set(t0, 1.0, 1000.0, Curve::Lin);
        tween.set(ms(t0, 100), 0.0, 1000.0, Curve::Lin); // at 0.1, a tenth of the way left
        assert!(
            tween.value(ms(t0, 100 + 399)) > 0.0,
            "still 0.4 s, not 0.1 s"
        );
        assert_eq!(tween.value(ms(t0, 100 + 400)), 0.0);
    }

    #[test]
    fn a_move_forward_from_half_way_takes_half_the_time() {
        let t0 = Instant::now();
        let mut tween = Tween::new(0.0, 1.0, t0);
        tween.set(t0, 0.5, 1000.0, Curve::Lin);
        tween.set(ms(t0, 500), 1.0, 1000.0, Curve::Lin);
        assert!((tween.value(ms(t0, 500)) - 0.5).abs() < 1e-3);
        assert!(
            (tween.value(ms(t0, 750)) - 0.75).abs() < 1e-3,
            "half of 1000 ms"
        );
        assert_eq!(tween.value(ms(t0, 1000)), 1.0);
    }

    #[test]
    fn a_target_on_the_other_side_of_zero_is_a_new_target() {
        let t0 = Instant::now();
        let mut tween = Tween::new(0.5, 1.0, t0);
        tween.set(t0, -0.5, 1000.0, Curve::Lin);
        assert_eq!(tween.value(ms(t0, 1000)), -0.5);
        assert!(tween.value(ms(t0, 500)) < 0.5, "it is under way");
    }

    #[test]
    fn the_same_target_again_does_not_restart_the_move() {
        let t0 = Instant::now();
        let mut tween = Tween::new(0.0, 1.0, t0);
        tween.set(t0, 1.0, 1000.0, Curve::Lin);
        tween.set(ms(t0, 500), 1.0, 4000.0, Curve::Lin); // a slower ask for the same target
        assert!((tween.value(ms(t0, 500)) - 0.5).abs() < 1e-3);
        assert!((tween.value(ms(t0, 750)) - 0.75).abs() < 1e-3, "same pace");
        assert_eq!(tween.value(ms(t0, 1000)), 1.0, "not later");
    }

    #[test]
    fn the_range_scales_a_small_property_move() {
        // A translate of 230 px: a 115 px return is half the span, so half the time.
        let t0 = Instant::now();
        let mut tween = Tween::new(0.0, 230.0, t0);
        tween.set(t0, 230.0, 450.0, Curve::Lin);
        tween.set(ms(t0, 225), 0.0, 450.0, Curve::Lin);
        let at_start = tween.value(ms(t0, 225));
        assert!((at_start - 115.0).abs() < 0.5);
        assert_eq!(tween.value(ms(t0, 225 + 225)), 0.0);
    }

    /// Opens in 400 ms, closes in 250 ms: different times, so a swap of the two shows.
    fn presence(now: Instant) -> Presence {
        Presence::new((400.0, Curve::Out), (250.0, Curve::CoverOut), now)
    }

    #[test]
    fn a_presence_starts_closed() {
        let t0 = Instant::now();
        let p = presence(t0);
        assert_eq!(p.value(t0), 0.0);
        assert_eq!(p.value(ms(t0, 5_000)), 0.0);
    }

    #[test]
    fn it_opens_along_its_in_time_and_closes_along_its_out_time() {
        let t0 = Instant::now();
        let mut p = presence(t0);
        p.set(true, t0);
        let opening = p.value(ms(t0, 399));
        assert!(opening > 0.9 && opening < 1.0, "{opening}");
        assert_eq!(p.value(ms(t0, 400)), 1.0);
        p.set(false, ms(t0, 1000));
        let closing = p.value(ms(t0, 1000 + 249));
        assert!(closing > 0.0 && closing < 0.1, "{closing}");
        assert_eq!(p.value(ms(t0, 1000 + 250)), 0.0);
        // The curves: Out is fast first, CoverOut slow first.
        p.set(true, ms(t0, 2000));
        assert!(p.value(ms(t0, 2000 + 80)) > 0.2, "opening along Out");
        p.set(false, ms(t0, 3000));
        assert!(p.value(ms(t0, 3000 + 50)) > 0.9, "closing along CoverOut");
    }

    #[test]
    fn the_same_state_again_changes_nothing() {
        let t0 = Instant::now();
        let mut p = presence(t0);
        p.set(true, t0);
        p.set(true, ms(t0, 200));
        assert_eq!(p.value(ms(t0, 400)), 1.0, "not restarted at 200 ms");
        p.set(false, ms(t0, 1000));
        p.set(false, ms(t0, 1100));
        assert_eq!(p.value(ms(t0, 1250)), 0.0, "not restarted at 1100 ms");
    }

    #[test]
    fn closing_half_way_starts_from_where_it_is() {
        let t0 = Instant::now();
        let mut p = presence(t0);
        p.set(true, t0);
        let there = p.value(ms(t0, 100));
        assert!(there > 0.0 && there < 1.0, "{there}");
        p.set(false, ms(t0, 100));
        assert_eq!(p.value(ms(t0, 100)), there, "no jump");
        assert!(p.value(ms(t0, 150)) < there, "on its way out");
        assert_eq!(p.value(ms(t0, 100 + 250)), 0.0);
    }

    fn close_to(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn a_bezier_runs_from_zero_to_one_and_stays_inside() {
        for curve in [
            Bezier::new(0.4, 0.0, 1.0, 1.0),
            Bezier::new(0.16, 1.0, 0.3, 1.0),
            Bezier::new(0.42, 0.0, 0.58, 1.0),
        ] {
            assert!(close_to(curve.at(0.0), 0.0) && close_to(curve.at(1.0), 1.0));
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
        let ease = Bezier::new(0.42, 0.0, 0.58, 1.0);
        assert!(close_to(ease.at(0.5), 0.5));
        assert!(ease.at(0.25) < 0.25 && ease.at(0.75) > 0.75);
    }
}
