//! A causal beat tracker on the onset-strength curve the daemon already computes: the autocorrelation
//! of the last 6.8 s with a comb and a Rayleigh tempo prior gives the beat lag, a cumulative score
//! (a beat is likely where the onset is strong and where a strong point lies one lag back) is
//! projected forward to predict the next beat, and a gate says when the estimate may be believed.
//! Pure: one flux value per hop in, the stream sample of the next beat out; the caller dates it.

const HOP: u64 = 512;
const RATE: f32 = 48_000.0;
const HOP_S: f32 = HOP as f32 / RATE;
/// The odf kept: 640 hops (6.8 s). The autocorrelation needs 100 terms, so a lag above 540 reads
/// none; the comb's fourth multiple of a lag above 134 (under 43 BPM) is lost.
const W: usize = 640;
/// The tempo lags tried, in hops: 0.26 s to 1.5 s (234 to 40 BPM).
const LMIN: usize = 24;
const LMAX: usize = 141;
/// Autocorrelation lags computed: the comb reads four multiples of a lag, with a little jitter.
const ACF_FROM: usize = 18;
const ACF_TO: usize = 4 * LMAX + 3;
/// A lag with fewer terms than this left reads as 0 (too noisy to trust).
const MIN_TERMS: usize = 100;
/// The tempo prior's mode (0.45 s, 133 BPM) in hops.
const PRIOR_MODE: f32 = 0.45 / HOP_S;
/// The prior's exponent: it is flattened to its square root.
const PRIOR_POWER: f32 = 0.5;
/// How much of the score the continuity term may take away from a lag far from the held one, and
/// how wide (in ln of the lag) the held tempo's bonus is.
const HOLD_K: f32 = 0.5;
const HOLD_SIGMA: f32 = 0.10;
/// The output period is folded into 70 to 140 BPM, as `tempo::Estimate.period`.
const FOLD_MIN: f32 = 60.0 / 140.0;
const FOLD_MAX: f32 = 60.0 / 70.0;
/// `period` folded by factors of two into 60/140 to 60/70 s; none for a period that is not a
/// positive finite number (the loops below would never end).
fn fold(mut period: f32) -> Option<f32> {
    if !(period.is_finite() && period > 0.0) {
        return None;
    }
    while period < FOLD_MIN {
        period *= 2.0;
    }
    while period > FOLD_MAX {
        period /= 2.0;
    }
    Some(period)
}

/// The autocorrelation of `x` at `lag`, normalised by the count of terms; 0 where fewer than
/// `MIN_TERMS` terms remain.
fn autocorr_at(x: &[f32], lag: usize) -> f32 {
    let terms = x.len().saturating_sub(lag);
    if terms < MIN_TERMS {
        return 0.0;
    }
    let sum: f32 = x[..terms].iter().zip(&x[lag..]).map(|(a, b)| a * b).sum();
    sum / terms as f32
}

/// The score of each lag `LMIN..=LMAX` (index `lag - LMIN`) from the autocorrelation `r` (indexed
/// by lag, to `ACF_TO`). The comb adds, for each of the first four multiples `a` of a candidate,
/// the autocorrelation within `a - 1` of it (averaged), the Rayleigh prior favours 133 BPM, and
/// the previous lag, if any, gets a bonus.
fn lag_scores(r: &[f32], previous: Option<f32>) -> Vec<f32> {
    let at = |i: usize| r.get(i).copied().unwrap_or(0.0);
    (LMIN..=LMAX)
        .map(|l| {
            let comb: f32 = (1..=4usize)
                .map(|a| {
                    let sum: f32 = (a * l + 1 - a..=a * l + a - 1).map(at).sum();
                    sum / (2 * a - 1) as f32
                })
                .sum();
            let x = l as f32 / PRIOR_MODE;
            // The Rayleigh shape, scaled to a maximum of 1 at its mode.
            let prior = (x * (0.5 - 0.5 * x * x).exp()).powf(PRIOR_POWER);
            let held = previous.map_or(1.0, |p| {
                let z = (l as f32 / p).ln() / HOLD_SIGMA;
                1.0 - HOLD_K + HOLD_K * (-0.5 * z * z).exp()
            });
            comb * prior * held
        })
        .collect()
}

/// Where the parabola through three neighbouring scores peaks, relative to the middle one (hops).
/// Zero unless the middle one is a peak, and never more than half a hop: the lag picked by the two
/// thirds rule can sit on a slope or in a valley, where the parabola has no top to refine.
fn peak_offset(a: f32, b: f32, c: f32) -> f32 {
    let d = a - 2.0 * b + c;
    if b >= a && b >= c && d < -f32::EPSILON {
        (0.5 * (a - c) / d).clamp(-0.5, 0.5)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_autocorrelation_needs_100_terms_and_averages_them() {
        let x = vec![2.0f32; 200];
        assert_eq!(autocorr_at(&x, 100), 4.0, "100 terms remain");
        assert_eq!(autocorr_at(&x, 101), 0.0, "99 terms remain");
        let mut y = vec![0.0f32; 200];
        y[0] = 3.0;
        y[50] = 5.0;
        assert_eq!(autocorr_at(&y, 50), 15.0 / 150.0);
    }

    #[test]
    fn the_peak_offset_stays_within_half_a_hop_and_is_zero_off_a_peak() {
        // On a peak: the parabola's top, here a quarter hop towards the larger neighbour.
        assert!((peak_offset(1.0, 2.0, 1.5) - 0.1666667).abs() < 1e-5);
        // A lag picked on a slope or in a valley (the two thirds rule can do that) has no peak to
        // refine: a nearly flat valley once gave an offset of thousands of hops and a period of
        // zero or less, which hung the fold.
        assert_eq!(peak_offset(3.0, 1.0, 1.0000001), 0.0);
        assert_eq!(peak_offset(1.0, 2.0, 3.0), 0.0);
        assert_eq!(peak_offset(2.0, 2.0, 2.0), 0.0);
        for (a, b, c) in [(1.0, 1.2, 1.0), (0.0, 1e-9, 1.0), (1.0, 3.0, 0.0)] {
            assert!(peak_offset(a, b, c).abs() <= 0.5, "{a} {b} {c}");
        }
    }

    /// Runs `f` on a thread and fails when it has not finished within two seconds: a mutant that
    /// makes a loop endless is then caught by a test instead of by the mutation run's timeout.
    fn within_two_seconds<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(f()).ok());
        rx.recv_timeout(std::time::Duration::from_secs(2))
            .expect("it did not finish")
    }

    #[test]
    fn the_constants_are_what_the_tuning_says() {
        assert_eq!(HOP_S, 512.0 / 48_000.0);
        assert_eq!(ACF_TO, 567);
        assert_eq!(ACF_TO, 4 * LMAX + 3);
        assert_eq!(PRIOR_MODE, 0.45 * 48_000.0 / 512.0);
        assert_eq!(FOLD_MIN, 60.0 / 140.0);
        assert_eq!(FOLD_MAX, 60.0 / 70.0);
    }

    #[test]
    fn the_fold_keeps_its_edges_and_doubles_or_halves_the_rest() {
        assert_eq!(within_two_seconds(|| fold(FOLD_MIN)), Some(FOLD_MIN));
        assert_eq!(within_two_seconds(|| fold(FOLD_MAX)), Some(FOLD_MAX));
        assert_eq!(within_two_seconds(|| fold(0.1)), Some(0.8));
        assert_eq!(within_two_seconds(|| fold(2.0)), Some(0.5));
        assert_eq!(within_two_seconds(|| fold(4.0)), Some(0.5));
        for bad in [0.0, -0.3, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(within_two_seconds(move || fold(bad)), None, "{bad}");
        }
    }

    #[test]
    fn the_peak_offset_needs_a_curvature_of_more_than_epsilon() {
        assert_eq!(peak_offset(1.0, 1.0, 1.0 - f32::EPSILON), 0.0);
    }

    /// The score of one lag, written out the long way round.
    fn score_of(r: &[f32], l: usize, previous: Option<f32>) -> f32 {
        let mut comb = 0.0;
        for a in 1..=4usize {
            let (lo, hi) = (a * l - (a - 1), a * l + (a - 1));
            let sum: f32 = r[lo..=hi].iter().sum();
            comb += sum / (2 * a - 1) as f32;
        }
        let x = l as f32 / (0.45 / (512.0 / 48_000.0));
        let prior = (x * (0.5 - 0.5 * x * x).exp()).sqrt();
        let held = match previous {
            None => 1.0,
            Some(p) => {
                let z = (l as f32 / p).ln() / 0.10;
                0.5 + 0.5 * (-0.5 * z * z).exp()
            }
        };
        comb * prior * held
    }

    fn pseudo_random(len: usize) -> Vec<f32> {
        let mut state = 12_345u32;
        (0..len)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 8) as f32 / (1u32 << 24) as f32
            })
            .collect()
    }

    #[test]
    fn the_lag_scores_are_the_comb_times_the_prior_times_the_hold() {
        let r = pseudo_random(ACF_TO + 1);
        for previous in [None, Some(80.0f32), Some(33.5)] {
            let scores = lag_scores(&r, previous);
            assert_eq!(scores.len(), LMAX - LMIN + 1);
            for (k, s) in scores.iter().enumerate() {
                let want = score_of(&r, LMIN + k, previous);
                assert!(
                    (s - want).abs() <= 1e-4 * want.abs().max(1.0),
                    "lag {} previous {previous:?}: {s} against {want}",
                    LMIN + k
                );
            }
        }
    }

    #[test]
    fn a_short_autocorrelation_reads_zero_past_its_end() {
        let r = vec![1.0f32; 100];
        let scores = lag_scores(&r, None);
        assert_eq!(scores.len(), LMAX - LMIN + 1);
        assert!(scores.iter().all(|s| s.is_finite() && *s >= 0.0));
        assert!(scores[0] > 0.0 && scores[LMAX - LMIN] == 0.0);
    }
}
