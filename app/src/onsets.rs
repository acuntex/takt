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
        while self.times.len() > 64 {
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
}
