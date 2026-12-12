//! What the daemon's onsets are worth to the screen: the confidence `c` that a stream of them
//! is music with a pulse and not a few stray hits, and the exclusive blend with Music Assistant's
//! beats. Pure functions of the onset times; no tempo, no phase and no bar come out of it.

use std::collections::VecDeque;
use std::time::Instant;

/// Onsets weaker than this are ignored altogether.
pub const MIN_STRENGTH: f32 = 0.3;
/// The density window, and how many inter-onset intervals the regularity looks at.
const DENSITY_S: f32 = 4.0;
const INTERVALS: usize = 8;
/// The follower of `c`: seconds up and down.
const UP_S: f32 = 1.0;
const DOWN_S: f32 = 2.0;
/// A frame that comes late moves the follower by at most this long.
const MAX_DT: f32 = 0.1;

fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The confidence that the onsets are a pulse: dense enough (about 0.5 to 1.5 a second) and
/// regular enough. Ambient or sparse music stays near 0.
#[derive(Debug)]
pub struct Confidence {
    times: VecDeque<Instant>,
    c: f32,
    stepped: Option<Instant>,
}

impl Confidence {
    pub fn new() -> Self {
        Self {
            times: VecDeque::new(),
            c: 0.0,
            stepped: None,
        }
    }

    /// An onset that counts (strong enough) was heard at `at`.
    pub fn note(&mut self, at: Instant) {
        self.times.push_back(at);
        // One in, one out: it never holds more than 64.
        if self.times.len() > 64 {
            self.times.pop_front();
        }
    }

    /// Nothing carries over (a stream ended, a clear).
    pub fn clear(&mut self) {
        self.times.clear();
        self.c = 0.0;
        self.stepped = None;
    }

    /// The target confidence at `now`, before the follower.
    fn target(&self, now: Instant) -> f32 {
        let recent = self
            .times
            .iter()
            .filter(|&&t| now.saturating_duration_since(t).as_secs_f32() <= DENSITY_S)
            .count() as f32;
        let density = smoothstep(0.5, 1.5, recent / DENSITY_S);
        let regular = {
            let last: Vec<Instant> = self
                .times
                .iter()
                .rev()
                .take(INTERVALS + 1)
                .copied()
                .collect();
            let gaps: Vec<f32> = last
                .windows(2)
                .map(|w| w[0].saturating_duration_since(w[1]).as_secs_f32())
                .collect();
            if gaps.len() < 3 {
                0.0
            } else {
                let mean = gaps.iter().sum::<f32>() / gaps.len() as f32;
                let var = gaps.iter().map(|g| (g - mean).powi(2)).sum::<f32>() / gaps.len() as f32;
                let cv = if mean > 0.0 { var.sqrt() / mean } else { 1.0 };
                1.0 - smoothstep(0.25, 0.6, cv)
            }
        };
        density * (0.4 + 0.6 * regular)
    }

    /// The confidence at `now`: the target, followed with 1 s up and 2 s down.
    pub fn step(&mut self, now: Instant) -> f32 {
        let dt = self.stepped.map_or(0.0, |at| {
            now.saturating_duration_since(at).as_secs_f32().min(MAX_DT)
        });
        self.stepped = Some(now);
        let target = self.target(now);
        let tau = if target > self.c { UP_S } else { DOWN_S };
        self.c += (target - self.c) * (1.0 - (-dt / tau).exp());
        self.c
    }
}

/// How much onsets count at the moment: what the beats leave over, times the confidence. Beats
/// win completely, so the two never add up to more than 1.
pub fn gain(beat_gain: f32, confidence: f32) -> f32 {
    (1.0 - beat_gain.clamp(0.0, 1.0)) * confidence.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn run(rate: f32, jitter: f32, secs: f32) -> f32 {
        let t0 = Instant::now();
        let mut c = Confidence::new();
        let mut value = 0.0;
        let mut t = 0.0f32;
        let mut next = 0.0f32;
        let mut k = 0u32;
        while t < secs {
            if t >= next {
                c.note(t0 + Duration::from_secs_f32(t));
                // A fixed pseudo-random wobble of the gap, +-jitter.
                k += 1;
                let wobble = ((k * 7919) % 100) as f32 / 50.0 - 1.0;
                next += (1.0 / rate) * (1.0 + jitter * wobble);
            }
            value = c.step(t0 + Duration::from_secs_f32(t));
            t += 0.033;
        }
        value
    }

    #[test]
    fn a_steady_pulse_earns_full_confidence_after_a_few_seconds() {
        assert!(run(2.0, 0.0, 12.0) > 0.95);
    }

    #[test]
    fn ambient_and_sparse_onsets_stay_calm() {
        assert!(run(0.4, 0.0, 30.0) < 0.2, "under 0.5 a second");
        assert!(run(0.2, 0.3, 30.0) < 0.05);
    }

    #[test]
    fn irregular_onsets_are_capped_by_regularity() {
        let dense_irregular = run(3.0, 0.9, 20.0);
        assert!(dense_irregular < 0.75, "{dense_irregular}");
        assert!(
            dense_irregular > 0.3,
            "density alone is worth 0.4: {dense_irregular}"
        );
    }

    #[test]
    fn confidence_rises_in_a_second_and_falls_in_two() {
        let t0 = Instant::now();
        let mut c = Confidence::new();
        // Five seconds of a steady pulse, then nothing.
        let mut t = 0.0f32;
        while t < 5.0 {
            if (t * 2.0).fract() < 0.033 * 2.0 {
                c.note(t0 + Duration::from_secs_f32(t));
            }
            c.step(t0 + Duration::from_secs_f32(t));
            t += 0.033;
        }
        let high = c.step(t0 + Duration::from_secs_f32(5.0));
        assert!(high > 0.9, "{high}");
        // The density window empties after 4 s; the follower then falls over about 2 s.
        let mut later = high;
        let mut t = 5.0f32;
        while t < 12.0 {
            t += 0.033;
            later = c.step(t0 + Duration::from_secs_f32(t));
        }
        assert!(later < 0.1, "{later}");
    }

    #[test]
    fn the_blend_is_exclusive_with_the_beats() {
        for beat in [0.0, 0.3, 0.7, 1.0] {
            for c in [0.0, 0.5, 1.0] {
                let g = gain(beat, c);
                assert!(g + beat <= 1.0 + 1e-6, "{beat} {c}");
                assert!(g >= 0.0);
            }
        }
        assert_eq!(gain(1.0, 1.0), 0.0, "beats win completely");
        assert_eq!(gain(0.0, 0.6), 0.6);
    }

    #[test]
    fn a_clear_forgets_everything() {
        let t0 = Instant::now();
        let mut c = Confidence::new();
        for k in 0..20 {
            c.note(t0 + Duration::from_millis(500 * k));
            c.step(t0 + Duration::from_millis(500 * k));
        }
        c.clear();
        assert_eq!(c.step(t0 + Duration::from_secs(11)), 0.0);
    }

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    /// A `Confidence` that has heard onsets at `ms` (from `t0`).
    fn heard(t0: Instant, ms: &[u64]) -> Confidence {
        let mut c = Confidence::new();
        for &m in ms {
            c.note(at(t0, m));
        }
        c
    }

    #[test]
    fn smoothstep_is_the_cubic_between_its_ends() {
        assert_eq!(smoothstep(0.0, 1.0, 0.0), 0.0);
        assert_eq!(smoothstep(0.0, 1.0, 1.0), 1.0);
        assert!((smoothstep(0.0, 10.0, 5.0) - 0.5).abs() < 1e-6);
        assert!((smoothstep(0.0, 1.0, 0.25) - 0.15625).abs() < 1e-6);
        assert_eq!(smoothstep(0.0, 1.0, 7.0), 1.0, "clamped");
    }

    #[test]
    fn it_remembers_at_most_64_onsets() {
        let t0 = Instant::now();
        let mut c = Confidence::new();
        for k in 0..200 {
            c.note(at(t0, k * 10));
            assert!(c.times.len() <= 64);
        }
        assert_eq!(c.times.len(), 64);
        assert_eq!(c.times.front().copied(), Some(at(t0, 136 * 10)));
    }

    #[test]
    fn the_regularity_needs_three_gaps_and_looks_at_the_last_eight() {
        let t0 = Instant::now();
        // Three onsets (two gaps) are too few to call regular: only the density's 0.4 share.
        let few = heard(t0, &[0, 500, 1_000]).target(at(t0, 1_000));
        assert!((few - 0.4 * 0.15625).abs() < 1e-4, "{few}");
        // Four (three gaps) are enough: density 4/4 s = 1 per s gives 0.5, fully regular.
        let four = heard(t0, &[0, 500, 1_000, 1_500]).target(at(t0, 1_500));
        assert!((four - 0.5).abs() < 1e-4, "{four}");
        // Nine onsets are the nine looked at: eight gaps. The oldest gap is 1.5 s and the other
        // seven 0.5 s; without the long one the pulse is perfect. A tenth, older onset would count
        // for nothing.
        let mut ms = vec![0u64];
        ms.extend((0..8).map(|k| 1_500 + 500 * k));
        let with_long_gap = heard(t0, &ms).target(at(t0, 5_000));
        let mut even = ms.clone();
        even[0] = 1_000;
        let without = heard(t0, &even).target(at(t0, 5_000));
        assert!((without - 1.0).abs() < 1e-4, "{without}");
        assert!(with_long_gap < 0.95, "{with_long_gap}");
        let mut older = vec![0u64];
        older.extend(even.iter().copied());
        older[0] = 300;
        older.sort_unstable();
        let tenth = heard(t0, &older).target(at(t0, 5_000));
        assert!(
            (tenth - 1.0).abs() < 1e-4,
            "an older onset is not looked at: {tenth}"
        );
    }

    #[test]
    fn an_uneven_pulse_scores_by_the_spread_of_its_gaps() {
        let t0 = Instant::now();
        // Gaps of 0.3 and 0.7 s alternate: mean 0.5, deviation 0.2, so 0.4 of the mean.
        let mut ms = vec![0u64];
        for k in 0..12 {
            let last = *ms.last().unwrap();
            ms.push(last + if k % 2 == 0 { 300 } else { 700 });
        }
        let now = *ms.last().unwrap();
        let target = heard(t0, &ms).target(at(t0, now));
        let regular = 1.0 - smoothstep(0.25, 0.6, 0.4);
        assert!((target - (0.4 + 0.6 * regular)).abs() < 5e-3, "{target}");
    }

    #[test]
    fn onsets_at_one_instant_are_not_regular_and_not_a_number() {
        let t0 = Instant::now();
        let target = heard(t0, &[0, 0, 0, 0, 0]).target(at(t0, 0));
        // Five in 4 s: density smoothstep(0.5, 1.5, 1.25) = 0.84375, a regularity of 0.
        assert!((target - 0.4 * 0.84375).abs() < 1e-4, "{target}");
    }

    #[test]
    fn the_follower_rises_in_a_second_and_falls_in_two() {
        let t0 = Instant::now();
        let ms: Vec<u64> = (0..40).map(|k| k * 250).collect();
        let mut rising = heard(t0, &ms);
        rising.stepped = Some(at(t0, 9_800));
        rising.c = 0.0;
        let c = rising.step(at(t0, 9_900));
        assert!((c - (1.0 - (-0.1f32).exp())).abs() < 1e-4, "{c}");
        let mut falling = Confidence::new();
        falling.stepped = Some(t0);
        falling.c = 1.0;
        let c = falling.step(at(t0, 100));
        assert!((c - (-0.05f32).exp()).abs() < 1e-4, "{c}");
    }
}
