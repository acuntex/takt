//! A causal beat tracker on the onset-strength curve the daemon already computes: the autocorrelation
//! of the last 6.8 s with a comb and a Rayleigh tempo prior gives the beat lag, a cumulative score
//! (a beat is likely where the onset is strong and where a strong point lies one lag back) is
//! projected forward to predict the next beat, and a gate says when the estimate may be believed.
//! Pure: one flux value per hop in, the stream sample of the next beat out; the caller dates it.

use std::collections::VecDeque;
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
/// A lag at two thirds of the best one wins when it scores at least this share of the best: the
/// best is then the half-bar of a 3-beat bar, not the beat.
const TWO_THIRDS: f32 = 0.72;
/// How much of the score the continuity term may take away from a lag far from the held one, and
/// how wide (in ln of the lag) the held tempo's bonus is.
const HOLD_K: f32 = 0.5;
const HOLD_SIGMA: f32 = 0.10;
/// The cumulative score: how much of it is the earlier score (the rest is the odf), and how sharply
/// the transition weight falls off as the gap departs from the lag (both from the papers).
const ALPHA: f32 = 0.9;
const TIGHTNESS: f32 = 5.0;
/// The scores kept: `2 * LMAX + 2` hops, as far back as the longest transition (2 lags) reaches.
const C_KEEP: usize = 2 * LMAX + 2;
/// The output period is folded into 70 to 140 BPM, as `tempo::Estimate.period`.
const FOLD_MIN: f32 = 60.0 / 140.0;
const FOLD_MAX: f32 = 60.0 / 70.0;
/// A beat that has passed: its hop, its number since the start and the largest odf within one hop.
#[derive(Clone, Copy)]
struct Beat {
    hop: i64,
    idx: u64,
    value: f32,
}

/// Keeps the newest `cap` entries of `buf`.
fn keep_last<T>(buf: &mut VecDeque<T>, cap: usize) {
    let extra = buf.len().saturating_sub(cap);
    buf.drain(..extra);
}

/// The weight of a beat `v` hops after another when the beat lag is `t`: 1 at `t`, falling with
/// the log of the ratio. Indexed by `v` (0 for the lags outside `[t / 2, 2 t]`).
fn transition(t: f32) -> Vec<f32> {
    let (vmin, vmax) = ((t / 2.0).round() as usize, (2.0 * t).floor() as usize);
    (0..=vmax)
        .map(|v| {
            if v < vmin.max(1) {
                return 0.0;
            }
            let z = TIGHTNESS * (v as f32 / t).ln();
            (-0.5 * z * z).exp()
        })
        .collect()
}

/// The cumulative score of the newest hop: its odf and the best weighted earlier score one lag
/// back (`c` holds the earlier scores, newest last).
fn cumulative(c: &VecDeque<f32>, odf: f32, w: &[f32]) -> f32 {
    let best = (1..w.len().min(c.len() + 1))
        .map(|v| w[v] * c[c.len() - v])
        .fold(0.0f32, f32::max);
    (1.0 - ALPHA) * odf + ALPHA * best
}

/// The gate's thresholds: the last `SPREAD_OF` tempo estimates within `SPREAD_MAX` of their median,
/// the spacing of the last `GATE_BEATS` passed beats within `JITTER_MAX_MS` (standard deviation)
/// and their onset at least `CONTRAST_MIN` times the window's mean.
const SPREAD_OF: usize = 6;
const SPREAD_MAX: f32 = 0.03;
const GATE_BEATS: usize = 8;
const JITTER_MAX_MS: f32 = 35.0;
const CONTRAST_MIN: f32 = 1.3;
/// A fourth test, added after the host runs: how far the best lag stands out from the median lag
/// score, `(best - median) / best`. Noise reads 0.65 to 0.69, music's median is 0.88 (tuned on the
/// train sub-set; without it noise locked 97 % of the time).
const RATIO_MIN: f32 = 0.72;
/// The ambiguity rule: how high a rival peak must score (share of the best), how near a metrical
/// relation it is exempt (ratio band), and the ratio the gate sees then.
const RIVAL_AT: f32 = 0.5;
const RELATED_BAND: f32 = 0.08;
const AMBIGUOUS_CAP: f32 = 0.3;
/// Tempo updates in a row that hold before it locks, and that fail before it unlocks.
const LOCK_UPDATES: usize = 4;
const UNLOCK_UPDATES: usize = 8;
/// The largest relative distance of the last `SPREAD_OF` periods from their median (infinite
/// while there are fewer).
fn spread_of(periods: &VecDeque<f32>) -> f32 {
    if periods.len() < SPREAD_OF {
        return f32::INFINITY;
    }
    let mut last: Vec<f32> = periods.iter().rev().take(SPREAD_OF).copied().collect();
    last.sort_by(f32::total_cmp);
    // Of an even count the upper middle one.
    let median = last[SPREAD_OF / 2];
    last.iter()
        .map(|p| (p / median - 1.0).abs())
        .fold(0.0, f32::max)
}

/// The last `GATE_BEATS` passed beats, oldest first (none while there are fewer).
fn last_beats(beats: &VecDeque<Beat>) -> Option<impl Iterator<Item = &Beat>> {
    (beats.len() >= GATE_BEATS).then(|| beats.iter().skip(beats.len() - GATE_BEATS))
}

/// The standard deviation, in ms, of the spacing of the last `GATE_BEATS` passed beats (infinite
/// while there are fewer beats). The tempo is the lag's business, so only the spread counts.
fn jitter_ms_of(beats: &VecDeque<Beat>) -> f32 {
    let Some(last) = last_beats(beats) else {
        return f32::INFINITY;
    };
    let hops: Vec<i64> = last.map(|b| b.hop).collect();
    let errors: Vec<f32> = hops.windows(2).map(|w| (w[1] - w[0]) as f32).collect();
    let n = errors.len() as f32;
    let mean = errors.iter().sum::<f32>() / n;
    let variance = errors
        .iter()
        .map(|e| {
            let d = e - mean;
            d * d
        })
        .sum::<f32>()
        / n;
    variance.sqrt() * HOP_S * 1000.0
}

/// The mean onset strength at the last `GATE_BEATS` passed beats over the mean of the window
/// (0 while there are fewer beats or the window is silent).
fn contrast_of(beats: &VecDeque<Beat>, mean: f32) -> f32 {
    let Some(last) = last_beats(beats) else {
        return 0.0;
    };
    if mean <= f32::EPSILON {
        return 0.0;
    }
    last.map(|b| b.value).sum::<f32>() / GATE_BEATS as f32 / mean
}

/// Whether one tempo update passes all tests.
fn holds(spread: f32, jitter_ms: f32, contrast: f32, ratio: f32) -> bool {
    spread <= SPREAD_MAX
        && jitter_ms <= JITTER_MAX_MS
        && contrast >= CONTRAST_MIN
        && ratio >= RATIO_MIN
}

/// The lock: it needs `LOCK_UPDATES` holding updates in a row, and goes after `UNLOCK_UPDATES`
/// failing ones in a row.
#[derive(Default)]
struct Lock {
    holding: usize,
    failing: usize,
    locked: bool,
}

impl Lock {
    fn step(&mut self, holds: bool) {
        if holds {
            self.holding += 1;
            self.failing = 0;
            if self.holding >= LOCK_UPDATES {
                self.locked = true;
            }
        } else {
            self.failing += 1;
            self.holding = 0;
            if self.failing >= UNLOCK_UPDATES {
                self.locked = false;
            }
        }
    }
}

/// How far the gate's three measures are from failing, 0 to 1: the product of three easings.
fn confidence_of(spread: f32, jitter_ms: f32, contrast: f32) -> f32 {
    smoothstep(0.03, 0.01, spread)
        * smoothstep(50.0, 20.0, jitter_ms)
        * smoothstep(1.1, 1.6, contrast)
}

fn smoothstep(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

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

/// `x > limit` and `x < limit` for the distances of lag ratios, which never equal their limit (a
/// quotient of two small integers is not the f32 nearest to 0.1, 0.12 or 0.08): the mutants that
/// turn them into `>=` and `<=` cannot change a result and are meant to be exempted by these names (the maintainer's decision).
fn beyond(x: f32, limit: f32) -> bool {
    x > limit
}

fn inside(x: f32, limit: f32) -> bool {
    x < limit
}

/// The beat lag with how clearly it stands out.
struct Pick {
    /// Hops, fractional.
    lag: f32,
    /// (best - median) / best of the lag scores.
    ratio: f32,
    /// The best score over the best at a lag more than 12 % away from it (infinite when that is 0).
    dominance: f32,
}

/// The beat lag from the autocorrelation `r`, or none when no lag scores above zero.
fn pick_lag(r: &[f32], previous: Option<f32>) -> Option<Pick> {
    pick_from_scores(&lag_scores(r, previous))
}

/// The same from the lag scores themselves (index `lag - LMIN`).
fn pick_from_scores(scores: &[f32]) -> Option<Pick> {
    let (best, top) = scores
        .iter()
        .copied()
        .enumerate()
        .fold((0, 0.0f32), |b, (k, s)| if s > b.1 { (k, s) } else { b });
    if top <= 0.0 {
        return None;
    }
    // A bar of three beats makes its half-bar (1.5 beats) the best lag: when a lag near two thirds
    // of the best scores almost as well, that one is the beat.
    let (best, top) = {
        let c = ((best + LMIN) as f32 * 2.0 / 3.0).round() as i64 - LMIN as i64;
        // The best lag is at most `LMAX`, so `c + 1` is far inside the scores.
        let near = (c > 0)
            .then(|| {
                (c - 1..=c + 1)
                    .map(|i| (i as usize, scores[i as usize]))
                    .fold((0, 0.0f32), |b, x| if x.1 > b.1 { x } else { b })
            })
            .filter(|n| n.1 >= TWO_THIRDS * top);
        near.unwrap_or((best, top))
    };
    let mut sorted = scores.to_vec();
    sorted.sort_by(f32::total_cmp);
    let mut ratio = (top - sorted[sorted.len() / 2]) / top;
    // The old estimator's ambiguity rule (tempo.rs, RIVAL and AMBIGUOUS_CAP): a second local peak of
    // the lag scores that is not the best lag's neighbour or a metrical relation of it (2, 3/2, 3 or
    // 4/3 times) and scores at least `RIVAL_AT` of the best makes the period ambiguous, and the ratio
    // test of the gate fails. Without it a beatless pad locks half of the time.
    let best_lag = (best + LMIN) as f32;
    let ambiguous = scores.iter().enumerate().any(|(k, &score)| {
        let lag = (k + LMIN) as f32;
        let peak =
            (k == 0 || score > scores[k - 1]) && (k + 1 == scores.len() || score >= scores[k + 1]);
        let far = beyond((lag / best_lag - 1.0).abs(), 0.1);
        let r = lag.max(best_lag) / lag.min(best_lag);
        let related = [2.0f32, 1.5, 3.0, 4.0 / 3.0]
            .iter()
            .any(|m| inside((r - m).abs(), RELATED_BAND));
        peak && far && !related && score >= RIVAL_AT * top
    });
    if ambiguous {
        ratio = ratio.min(AMBIGUOUS_CAP);
    }
    let rival = scores
        .iter()
        .enumerate()
        .filter(|(k, _)| beyond(((k + LMIN) as f32 / (best + LMIN) as f32 - 1.0).abs(), 0.12))
        .map(|(_, &s)| s)
        .fold(0.0f32, f32::max);
    // Infinite when nothing else scores.
    let dominance = top / rival;
    // Parabolic interpolation of the peak to a fractional lag.
    let lag = (best + LMIN) as f32;
    let lag = if best == 0 || best + 1 == scores.len() {
        lag
    } else {
        lag + peak_offset(scores[best - 1], scores[best], scores[best + 1])
    };
    Some(Pick {
        lag,
        ratio,
        dominance,
    })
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

    /// An autocorrelation that is zero except at `lag`.
    fn r_at(lag: usize) -> Vec<f32> {
        let mut r = vec![0.0f32; ACF_TO + 1];
        r[lag] = 1.0;
        r
    }

    #[test]
    fn the_lag_range_is_24_to_141_hops() {
        // Nothing but a peak at the shortest lag: it is found. The longest cannot win against its
        // own half (the comb counts it there too), but it is a candidate.
        assert_eq!(pick_lag(&r_at(24), None).map(|p| p.lag.round()), Some(24.0));
        let scores = lag_scores(&r_at(141), None);
        assert_eq!(scores.len(), LMAX - LMIN + 1);
        assert!(scores[LMAX - LMIN] > 0.0, "the lag 141 is scored");
        assert!(scores[0] == 0.0 && scores[LMAX - LMIN - 1] == 0.0);
        // One short of the shortest is no candidate (its multiples do not reach it either).
        assert!(pick_lag(&r_at(23), None).is_none());
        // One past the longest is not a candidate; its third is (the half scores best, and the two
        // thirds rule then moves to the lag at a third of the peak, 142 / 3).
        let lag = pick_lag(&r_at(142), None).unwrap().lag;
        assert!((lag - 142.0 / 3.0).abs() < 1.0, "{lag}");
        assert!(pick_lag(&vec![0.0; ACF_TO + 1], None).is_none());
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

    #[test]
    fn a_held_tempo_is_preferred_but_a_clearly_better_one_still_wins() {
        // Two equal peaks at 60 and 75 hops (comb leaves them equal): the one near the previous
        // estimate wins.
        let mut r = r_at(60);
        r[75] = 1.0;
        let near_60 = pick_lag(&r, Some(60.0)).unwrap().lag;
        let near_75 = pick_lag(&r, Some(75.0)).unwrap().lag;
        assert!((near_60 - 60.0).abs() < 1.0, "{near_60}");
        assert!((near_75 - 75.0).abs() < 1.0, "{near_75}");
        // A far stronger peak elsewhere beats the held one.
        let mut r = r_at(60);
        r[75] = 3.0;
        let lag = pick_lag(&r, Some(60.0)).unwrap().lag;
        assert!((lag - 75.0).abs() < 1.0, "{lag}");
    }

    #[test]
    fn the_transition_weight_is_1_at_the_lag_and_zero_outside_half_to_twice() {
        let w = transition(60.0);
        assert_eq!(w.len(), 121);
        assert_eq!(w[60], 1.0);
        assert!(w[59] < 1.0 && w[59] > 0.9 && w[61] < 1.0);
        assert_eq!(w[29], 0.0, "one under half");
        assert!(w[30] > 0.0, "half");
        assert!(w[120] > 0.0, "twice");
        // 59.6: half is 29.8 (rounds to 30), twice is 119.2 (the whole hops under it).
        let w = transition(59.6);
        assert_eq!((w[29], w.len()), (0.0, 120));
        assert!(w[30] > 0.0 && w[119] > 0.0);
    }

    #[test]
    fn the_cumulative_score_adds_the_best_weighted_earlier_score_at_a_lag_back() {
        let w = transition(60.0);
        let at_age = |v: usize, value: f32| {
            let mut c = VecDeque::from(vec![0.0f32; 130]);
            let last = c.len();
            c[last - v] = value;
            cumulative(&c, 10.0, &w)
        };
        // 0.1 of the odf, 0.9 of the earlier score at v hops back (the newest earlier is v = 1).
        assert!((at_age(60, 100.0) - (1.0 + 90.0)).abs() < 1e-3);
        assert!((at_age(66, 100.0) - (1.0 + 90.0 * w[66])).abs() < 1e-3);
        assert!((at_age(30, 100.0) - (1.0 + 90.0 * w[30])).abs() < 1e-3);
        assert!((at_age(120, 100.0) - (1.0 + 90.0 * w[120])).abs() < 1e-3);
        assert!((at_age(29, 100.0) - 1.0).abs() < 1e-6, "under half");
        assert!((at_age(121, 100.0) - 1.0).abs() < 1e-6, "over twice");
        // A short history reads only what exists.
        let short = VecDeque::from(vec![5.0f32; 40]);
        assert!((cumulative(&short, 0.0, &w) - 0.9 * 5.0 * w[40]).abs() < 1e-4);
    }

    #[test]
    fn the_gate_tests_hold_at_their_thresholds_and_fail_beyond() {
        let past = |x: f32| f32::from_bits(x.to_bits() + 1);
        let before = |x: f32| f32::from_bits(x.to_bits() - 1);
        let r = RATIO_MIN;
        assert!(holds(SPREAD_MAX, JITTER_MAX_MS, CONTRAST_MIN, r));
        assert!(!holds(past(SPREAD_MAX), JITTER_MAX_MS, CONTRAST_MIN, r));
        assert!(!holds(SPREAD_MAX, past(JITTER_MAX_MS), CONTRAST_MIN, r));
        assert!(!holds(SPREAD_MAX, JITTER_MAX_MS, before(CONTRAST_MIN), r));
        assert!(!holds(SPREAD_MAX, JITTER_MAX_MS, CONTRAST_MIN, before(r)));
        assert!(!holds(f32::INFINITY, 0.0, 9.0, 1.0), "no spread yet");
        assert!(!holds(0.0, f32::INFINITY, 9.0, 1.0), "no jitter yet");
        assert!(!holds(0.0, 0.0, 0.0, 1.0), "no contrast");
        assert_eq!(RATIO_MIN, 0.72);
        assert_eq!(SPREAD_MAX, 0.03);
        assert_eq!(JITTER_MAX_MS, 35.0);
        assert_eq!(CONTRAST_MIN, 1.3);
    }

    #[test]
    fn it_locks_after_four_holding_updates_and_unlocks_after_eight_failing() {
        let mut lock = Lock::default();
        for _ in 0..3 {
            lock.step(true);
            assert!(!lock.locked);
        }
        lock.step(false);
        for _ in 0..3 {
            lock.step(true);
            assert!(!lock.locked, "the run starts again after a failure");
        }
        lock.step(true);
        assert!(lock.locked, "the fourth in a row");
        for _ in 0..7 {
            lock.step(false);
            assert!(lock.locked);
        }
        lock.step(true);
        for _ in 0..7 {
            lock.step(false);
            assert!(lock.locked, "a holding update restarts the count");
        }
        lock.step(false);
        assert!(!lock.locked, "the eighth in a row");
        for _ in 0..3 {
            lock.step(true);
        }
        assert!(!lock.locked, "and it needs four again");
        lock.step(true);
        assert!(lock.locked);
    }

    fn beats_at(hops: &[i64], value: f32) -> VecDeque<Beat> {
        hops.iter()
            .enumerate()
            .map(|(i, &hop)| Beat {
                hop,
                idx: i as u64,
                value,
            })
            .collect()
    }

    #[test]
    fn the_spread_is_the_widest_distance_from_the_median_of_six() {
        let periods = |v: &[f32]| VecDeque::from(v.to_vec());
        assert!(
            spread_of(&periods(&[0.5; 5])).is_infinite(),
            "five are too few"
        );
        assert_eq!(spread_of(&periods(&[0.5; 6])), 0.0);
        let s = spread_of(&periods(&[0.5, 0.5, 0.5, 0.5, 0.5, 0.53]));
        assert!((s - 0.06).abs() < 1e-5, "{s}");
        // Only the last six count.
        let s = spread_of(&periods(&[0.9, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5]));
        assert_eq!(s, 0.0);
        // The median, not the mean: one far value does not move the centre.
        let s = spread_of(&periods(&[0.5, 0.5, 0.5, 0.5, 0.5, 0.6]));
        assert!((s - 0.2).abs() < 1e-5, "{s}");
    }

    #[test]
    fn the_jitter_is_the_deviation_of_the_beat_spacing_against_the_lag_in_ms() {
        assert!(jitter_ms_of(&beats_at(&[0, 50, 100, 150, 200, 250, 300], 1.0)).is_infinite());
        let steady = beats_at(&[0, 50, 100, 150, 200, 250, 300, 350], 1.0);
        assert!(jitter_ms_of(&steady) < 1e-3);
        // A steady spacing of 52 hops is not jitter (the lag is the tempo's business).
        let off = beats_at(&[0, 52, 104, 156, 208, 260, 312, 364], 1.0);
        assert!(jitter_ms_of(&off) < 1e-3);
        // Spacings alternating 45 and 55 hops: deviation 5 hops = 53.3 ms.
        let alt = beats_at(&[0, 45, 100, 145, 200, 245, 300, 345], 1.0);
        let j = jitter_ms_of(&alt);
        assert!((j - 5.0 * HOP_S * 1000.0).abs() < 1.5, "{j}");
        // Only the last eight beats count.
        let long = beats_at(&[0, 20, 100, 150, 200, 250, 300, 350, 400, 450], 1.0);
        assert!(jitter_ms_of(&long) < 1e-3);
    }

    #[test]
    fn the_contrast_is_the_beats_mean_onset_over_the_windows_mean() {
        let mut beats = beats_at(&[0, 50, 100, 150, 200, 250, 300, 350], 3.0);
        assert!((contrast_of(&beats, 1.5) - 2.0).abs() < 1e-6);
        beats[0].value = 11.0;
        assert!((contrast_of(&beats, 1.5) - 4.0 / 1.5).abs() < 1e-5);
        assert_eq!(contrast_of(&beats, 0.0), 0.0, "a silent window");
        let few = beats_at(&[0, 50], 3.0);
        assert_eq!(contrast_of(&few, 1.0), 0.0);
    }

    #[test]
    fn the_confidence_curves_ease_between_their_edges() {
        assert_eq!(smoothstep(0.03, 0.01, 0.03), 0.0);
        assert_eq!(smoothstep(0.03, 0.01, 0.01), 1.0);
        assert!((smoothstep(0.03, 0.01, 0.02) - 0.5).abs() < 1e-4);
        assert_eq!(smoothstep(50.0, 20.0, f32::INFINITY), 0.0);
        assert_eq!(smoothstep(1.1, 1.6, 0.0), 0.0);
        assert_eq!(smoothstep(1.1, 1.6, 9.0), 1.0);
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

    /// Lag scores of zero with the given `(lag, score)` points set.
    fn scores_with(points: &[(usize, f32)]) -> Vec<f32> {
        let mut scores = vec![0.0f32; LMAX - LMIN + 1];
        for &(lag, s) in points {
            scores[lag - LMIN] = s;
        }
        scores
    }

    #[test]
    fn no_score_above_zero_gives_no_pick() {
        assert!(pick_from_scores(&scores_with(&[])).is_none());
        assert!(pick_from_scores(&scores_with(&[(60, 1e-9)])).is_some());
    }

    #[test]
    fn a_lone_peak_is_the_lag_with_full_ratio_and_endless_dominance() {
        let pick = pick_from_scores(&scores_with(&[(60, 1.0)])).unwrap();
        assert_eq!(pick.lag, 60.0);
        assert_eq!(pick.ratio, 1.0);
        assert_eq!(pick.dominance, f32::INFINITY);
    }

    #[test]
    fn the_lag_is_refined_by_the_parabola_through_its_neighbours() {
        let pick = pick_from_scores(&scores_with(&[(59, 0.5), (60, 1.0), (61, 0.75)])).unwrap();
        assert!((pick.lag - (60.0 + 0.5 * (0.5 - 0.75) / (0.5 - 2.0 + 0.75))).abs() < 1e-5);
    }

    #[test]
    fn a_best_lag_at_either_end_of_the_range_is_taken_as_it_is() {
        let low = pick_from_scores(&scores_with(&[(LMIN, 1.0), (LMIN + 1, 0.9)])).unwrap();
        assert_eq!(low.lag, LMIN as f32);
        let high = pick_from_scores(&scores_with(&[(LMAX, 1.0), (LMAX - 1, 0.9)])).unwrap();
        assert_eq!(high.lag, LMAX as f32);
    }

    #[test]
    fn a_lag_two_thirds_of_the_best_wins_from_72_percent_of_its_score() {
        let at = |s: f32| {
            pick_from_scores(&scores_with(&[(90, 1.0), (60, s)]))
                .unwrap()
                .lag
        };
        assert_eq!(at(0.72), 60.0);
        assert_eq!(at(0.73), 60.0);
        assert_eq!(at(0.719), 90.0);
        // The strongest of the three lags around two thirds is the one taken.
        let pick =
            pick_from_scores(&scores_with(&[(90, 1.0), (59, 0.8), (60, 0.75), (61, 0.9)])).unwrap();
        assert_eq!(pick.lag.round(), 61.0);
    }

    #[test]
    fn two_thirds_of_a_best_at_the_lowest_lag_is_out_of_range_and_ignored() {
        let pick = pick_from_scores(&scores_with(&[(36, 1.0), (LMIN, 0.9)])).unwrap();
        assert_eq!(pick.lag, 36.0);
    }

    #[test]
    fn the_ratio_is_the_best_over_the_median_of_the_scores() {
        let mut points: Vec<(usize, f32)> = (LMIN..=LMAX).map(|l| (l, 0.001 * l as f32)).collect();
        points[60 - LMIN].1 = 1.0;
        let scores = scores_with(&points);
        let mut sorted = scores.clone();
        sorted.sort_by(f32::total_cmp);
        let want = (1.0 - sorted[59]) / 1.0;
        let pick = pick_from_scores(&scores).unwrap();
        assert!(
            (pick.ratio - want).abs() < 1e-6,
            "{} against {want}",
            pick.ratio
        );
        assert!(sorted[59] > 0.0 && sorted[58] != sorted[59] && sorted[60] != sorted[59]);
    }

    /// The ratio of a pick whose best lag is 60 and which has one more point.
    fn ratio_with_rival(lag: usize, score: f32) -> f32 {
        pick_from_scores(&scores_with(&[(60, 1.0), (lag, score)]))
            .unwrap()
            .ratio
    }

    #[test]
    fn a_second_peak_of_half_the_best_makes_the_pick_ambiguous() {
        assert_eq!(ratio_with_rival(100, 0.5), AMBIGUOUS_CAP);
        assert_eq!(ratio_with_rival(100, 0.49), 1.0);
        // At either end of the range, where a peak has only one neighbour.
        assert_eq!(ratio_with_rival(LMIN, 0.6), AMBIGUOUS_CAP);
        assert_eq!(ratio_with_rival(LMAX, 0.6), AMBIGUOUS_CAP);
    }

    #[test]
    fn a_rival_near_the_best_or_a_metrical_relation_of_it_is_no_ambiguity() {
        // Within 10 % of the best lag.
        assert_eq!(ratio_with_rival(65, 0.9), 1.0);
        assert_eq!(ratio_with_rival(67, 0.9), AMBIGUOUS_CAP);
        // 2, 3/2, 3 and 4/3 times, within a ratio band of 0.08, above and below.
        assert_eq!(ratio_with_rival(120, 0.9), 1.0);
        assert_eq!(ratio_with_rival(30, 0.9), 1.0);
        assert_eq!(ratio_with_rival(94, 0.9), 1.0);
        assert_eq!(ratio_with_rival(95, 0.9), AMBIGUOUS_CAP);
        assert_eq!(ratio_with_rival(80, 0.9), 1.0);
        assert_eq!(ratio_with_rival(84, 0.9), 1.0);
        assert_eq!(ratio_with_rival(85, 0.9), AMBIGUOUS_CAP);
        assert_eq!(ratio_with_rival(40, 0.9), 1.0);
        assert_eq!(ratio_with_rival(180 / 2, 0.9), 1.0);
    }

    #[test]
    fn the_dominance_is_the_best_over_the_best_more_than_12_percent_away() {
        let dominance = |lag: usize, s: f32| {
            pick_from_scores(&scores_with(&[(60, 1.0), (lag, s)]))
                .unwrap()
                .dominance
        };
        assert_eq!(dominance(100, 0.5), 2.0);
        assert_eq!(dominance(67, 0.9), f32::INFINITY);
        assert!((dominance(68, 0.9) - 1.0 / 0.9).abs() < 1e-6);
        assert!((dominance(52, 0.8) - 1.25).abs() < 1e-6);
        assert_eq!(dominance(53, 0.8), f32::INFINITY);
    }

    #[test]
    fn of_equal_best_scores_the_lower_lag_is_taken() {
        let pick = pick_from_scores(&scores_with(&[(60, 1.0), (100, 1.0)])).unwrap();
        assert_eq!(pick.lag, 60.0);
    }

    #[test]
    fn the_two_thirds_lag_may_be_one_below_or_above_and_the_first_of_equals_wins() {
        let below = pick_from_scores(&scores_with(&[(90, 1.0), (59, 0.8)])).unwrap();
        assert_eq!(below.lag, 59.0);
        let tie = pick_from_scores(&scores_with(&[(90, 1.0), (59, 0.8), (61, 0.8)])).unwrap();
        assert_eq!(tie.lag, 59.0);
    }

    #[test]
    fn only_a_peak_that_stands_above_both_sides_counts_as_a_rival() {
        // A plateau that starts at a metrical relation: its later points are no peaks.
        assert_eq!(
            pick_from_scores(&scores_with(&[(60, 1.0), (94, 0.9), (95, 0.9)]))
                .unwrap()
                .ratio,
            1.0
        );
        // A slope down from a metrical relation: no peak either.
        assert_eq!(
            pick_from_scores(&scores_with(&[(60, 1.0), (84, 0.9), (85, 0.8)]))
                .unwrap()
                .ratio,
            1.0
        );
        // A slope up to the best lag from far below it.
        let slope: Vec<(usize, f32)> = std::iter::once((60, 1.0))
            .chain((52..60).map(|l| (l, 0.5 + 0.05 * (l - 52) as f32)))
            .collect();
        assert_eq!(pick_from_scores(&scores_with(&slope)).unwrap().ratio, 1.0);
    }

    #[test]
    fn a_rival_is_measured_against_the_best_score_not_against_one() {
        let ratio = |rival: f32| {
            pick_from_scores(&scores_with(&[(60, 2.0), (100, rival)]))
                .unwrap()
                .ratio
        };
        assert_eq!(ratio(1.0), AMBIGUOUS_CAP);
        assert_eq!(ratio(0.9), 1.0);
    }

    #[test]
    fn no_pair_of_lags_sits_exactly_on_a_ratio_limit() {
        // The proof that `beyond` and `inside` never see their limit: every pair of lags in range.
        for lag in LMIN..=LMAX {
            for best in LMIN..=LMAX {
                let (lag, best) = (lag as f32, best as f32);
                let d = (lag / best - 1.0).abs();
                assert!(d != 0.1 && d != 0.12, "{lag} {best}");
                let r = lag.max(best) / lag.min(best);
                for m in [2.0f32, 1.5, 3.0, 4.0 / 3.0] {
                    assert!((r - m).abs() != RELATED_BAND, "{lag} {best} {m}");
                }
            }
        }
    }

    #[test]
    fn the_spread_is_measured_against_the_median_period() {
        let periods: VecDeque<f32> = [0.55, 0.54, 0.53, 0.52, 0.51, 0.50].into_iter().collect();
        assert!((spread_of(&periods) - (1.0 - 0.50 / 0.53)).abs() < 1e-5);
    }

    #[test]
    fn the_score_buffer_keeps_two_longest_lags_and_two_hops() {
        assert_eq!(C_KEEP, 284);
    }

    #[test]
    fn keep_last_drops_the_oldest_entries_only() {
        let mut v: VecDeque<u32> = (0..10).collect();
        keep_last(&mut v, 4);
        assert_eq!(v, VecDeque::from([6, 7, 8, 9]));
        keep_last(&mut v, 4);
        keep_last(&mut v, 9);
        assert_eq!(v, VecDeque::from([6, 7, 8, 9]));
    }

    #[test]
    fn the_confidence_is_the_product_of_its_three_easings() {
        assert!((confidence_of(0.02, 35.0, 1.35) - 0.125).abs() < 1e-4);
        assert_eq!(confidence_of(0.03, 20.0, 1.6), 0.0);
        assert_eq!(confidence_of(0.01, 20.0, 1.6), 1.0);
    }
}
