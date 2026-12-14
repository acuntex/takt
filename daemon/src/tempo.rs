//! The tempo and phase of the music, from the spectral flux of the audio the daemon plays: a
//! continuous onset-strength curve (the flux minus its 0.5 s moving average), its autocorrelation
//! over the last 16 s with a comb and a tempo prior around 120 BPM, folded into 70 to 140 BPM, and a
//! phase from the curve itself. A gate (peak ratio, ambiguity, phase jitter) says when the estimate
//! may be believed. Pure: it takes one flux value per hop and says where the next beat is in the
//! stream; the caller dates it.

use std::collections::VecDeque;

/// Samples per hop of the flux (the onset detector's hop) and the rate of the stream.
const HOP: u64 = 512;
const RATE: f32 = 48_000.0;
const HOP_S: f32 = HOP as f32 / RATE;
/// The curve kept for the autocorrelation: 16 s of hops.
const HISTORY: usize = 1_500;
/// The moving average the flux is taken against: 0.5 s of hops.
const AVERAGE: usize = 47;
/// An estimate every 24 hops (0.256 s).
const STEP: usize = 24;
/// The curve must span this many hops (4.3 s) before anything is estimated.
const MIN_HOPS: usize = 400;
/// The lags tried, in hops: 0.3 s to 1.0 s (60 to 200 BPM).
const MIN_LAG: usize = 28;
const MAX_LAG: usize = 94;
/// The tempo prior: log-normal around 0.5 s (120 BPM), this wide in octaves.
const PRIOR_S: f32 = 0.5;
const PRIOR_WIDTH: f32 = 0.5;
/// The weight of the autocorrelation at twice the lag, so that the beat wins over its multiples.
const COMB: f32 = 0.5;
/// A second peak this close to the first (and not its octave) makes the period ambiguous.
const RIVAL: f32 = 0.85;
/// The most the peak ratio may be when the period is ambiguous.
const AMBIGUOUS_CAP: f32 = 0.3;
/// Phase estimates the jitter is taken over.
const JITTER_OF: usize = 16;
/// Updates a lock must hold (1 s) and an unlock must (2 s).
const LOCK_UPDATES: usize = 4;
const UNLOCK_UPDATES: usize = 8;

/// What the estimator knows after an update.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Estimate {
    /// The beat period folded into 70 to 140 BPM, seconds.
    pub period: f32,
    /// The stream sample of the next predicted beat after the newest hop.
    pub next_beat: u64,
    /// 0 to 1: how far the estimate may be believed.
    pub confidence: f32,
    /// The gate has held: the swing may follow this.
    pub locked: bool,
}

pub struct Tempo {
    /// The flux of the newest hops, for the moving average.
    recent: VecDeque<f32>,
    recent_sum: f32,
    /// The onset-strength curve: `(centre sample, value)`, newest last.
    curve: VecDeque<(u64, f32)>,
    /// Hops since the last estimate.
    since: usize,
    /// How far each estimate's next beat moved against the one before, in seconds (wrapped into
    /// plus or minus half a period): the phase jitter is their spread.
    jumps: VecDeque<f32>,
    /// The next beat of the last estimate, seconds.
    last_beat: Option<f64>,
    lock_run: usize,
    unlock_run: usize,
    locked: bool,
    /// Scratch for the autocorrelation, so that an update allocates nothing.
    values: Vec<f32>,
    acf: Vec<f32>,
}

impl Default for Tempo {
    fn default() -> Self {
        Self::new()
    }
}

fn smoothstep(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Tempo {
    pub fn new() -> Self {
        Self {
            recent: VecDeque::with_capacity(AVERAGE + 1),
            recent_sum: 0.0,
            curve: VecDeque::with_capacity(HISTORY + 1),
            since: 0,
            jumps: VecDeque::with_capacity(JITTER_OF + 1),
            last_beat: None,
            lock_run: 0,
            unlock_run: 0,
            locked: false,
            values: Vec::with_capacity(HISTORY),
            acf: vec![0.0; 2 * MAX_LAG + 1],
        }
    }

    /// Takes the flux of the next hop (its centre sample and the sum over the bands); returns an
    /// estimate every `STEP` hops once there is enough curve.
    pub fn push(&mut self, centre: u64, flux: f32) -> Option<Estimate> {
        self.recent.push_back(flux);
        self.recent_sum += flux;
        if self.recent.len() > AVERAGE {
            self.recent_sum -= self.recent.pop_front().unwrap_or(0.0);
        }
        let mean = self.recent_sum / self.recent.len() as f32;
        self.curve.push_back((centre, (flux - mean).max(0.0)));
        if self.curve.len() > HISTORY {
            self.curve.pop_front();
        }
        self.since += 1;
        if self.since < STEP || self.curve.len() < MIN_HOPS {
            return None;
        }
        self.since = 0;
        Some(self.estimate())
    }

    fn estimate(&mut self) -> Estimate {
        match self.analyse() {
            Some((period, ratio)) => self.finish(period, ratio),
            None => self.unlocked_estimate(),
        }
    }

    /// The period (folded into 70 to 140 BPM, seconds) and the peak ratio of the curve, or `None`
    /// when no lag has a positive score.
    fn analyse(&mut self) -> Option<(f32, f32)> {
        self.values.clear();
        self.values.extend(self.curve.iter().map(|c| c.1));
        let n = self.values.len();
        let x = &self.values;
        for lag in MIN_LAG..=2 * MAX_LAG {
            let mut acc = 0.0f32;
            for i in 0..n - lag {
                acc += x[i] * x[i + lag];
            }
            self.acf[lag] = acc / (n - lag) as f32;
        }
        let score = |lag: usize| {
            let octaves = (lag as f32 * HOP_S / PRIOR_S).log2() / PRIOR_WIDTH;
            (self.acf[lag] + COMB * self.acf[2 * lag]) * (-0.5 * octaves * octaves).exp()
        };
        let scores: Vec<f32> = (MIN_LAG..=MAX_LAG).map(score).collect();
        let (best, top) = best_of(&scores);
        if top <= 0.0 {
            return None;
        }
        let mut sorted = scores.clone();
        sorted.sort_by(f32::total_cmp);
        let median = sorted[sorted.len() / 2];
        let mut ratio = ((top - median) / top).clamp(0.0, 1.0);
        let rival = is_ambiguous(&scores, best);
        if rival {
            ratio = ratio.min(AMBIGUOUS_CAP);
        }
        let period = fold_into_range(interpolated_lag(&scores, best) * HOP_S);
        Some((period, ratio))
    }

    /// No usable period: nothing is locked and nothing believed.
    fn unlocked_estimate(&mut self) -> Estimate {
        self.lock_run = 0;
        self.unlock_run = 0;
        self.locked = false;
        self.jumps.clear();
        self.last_beat = None;
        Estimate {
            period: 0.5,
            next_beat: 0,
            confidence: 0.0,
            locked: false,
        }
    }

    /// The phase of the curve at `period`, the jitter of the last phases, the gate and the lock.
    fn finish(&mut self, period: f32, ratio: f32) -> Estimate {
        let p = f64::from(period);
        let (mut c, mut s, mut w) = (0.0f64, 0.0f64, 0.0f64);
        for &(at, v) in &self.curve {
            // Whole turns drop out of the cosine and sine.
            let angle = std::f64::consts::TAU * (at as f64 / f64::from(RATE)) / p;
            c += f64::from(v) * angle.cos();
            s += f64::from(v) * angle.sin();
            w += f64::from(v);
        }
        if w <= 0.0 {
            return self.unlocked_estimate();
        }
        let phase = (s.atan2(c) / std::f64::consts::TAU).rem_euclid(1.0);
        let now = centre_of(&self.curve) as f64 / f64::from(RATE);
        let ahead = (phase - now / p).rem_euclid(1.0);
        let next_beat = ((now + ahead * p) * f64::from(RATE)).round() as u64;
        let beat_s = next_beat as f64 / f64::from(RATE);
        if let Some(last) = self.last_beat {
            // How far the prediction moved, wrapped into plus or minus half a period.
            let moved = beat_s - last;
            let jump = moved - p * (moved / p).round();
            self.jumps.push_back(jump as f32);
            if self.jumps.len() > JITTER_OF {
                self.jumps.pop_front();
            }
        }
        self.last_beat = Some(beat_s);
        let jitter = self.jitter_ms();
        let confidence = smoothstep(0.5, 0.8, ratio) * (1.0 - smoothstep(30.0, 70.0, jitter));
        if self.locked {
            if ratio < 0.35 || jitter > 70.0 {
                self.unlock_run += 1;
                if self.unlock_run >= UNLOCK_UPDATES {
                    self.locked = false;
                    self.lock_run = 0;
                }
            } else {
                self.unlock_run = 0;
            }
        } else if ratio >= 0.5 && jitter <= 40.0 {
            self.lock_run += 1;
            if self.lock_run >= LOCK_UPDATES {
                self.locked = true;
                self.unlock_run = 0;
            }
        } else {
            self.lock_run = 0;
        }
        Estimate {
            period,
            next_beat,
            confidence,
            locked: self.locked,
        }
    }

    /// The spread of the last jumps of the predicted beat, in ms; infinite until there are eight.
    fn jitter_ms(&self) -> f32 {
        if self.jumps.len() < JITTER_OF / 2 {
            return f32::INFINITY;
        }
        let n = self.jumps.len() as f32;
        let mean = self.jumps.iter().sum::<f32>() / n;
        let var = self.jumps.iter().map(|j| (j - mean).powi(2)).sum::<f32>() / n;
        var.sqrt() * 1000.0
    }
}

/// The index and value of the highest score; of equal scores the first.
fn best_of(scores: &[f32]) -> (usize, f32) {
    scores
        .iter()
        .copied()
        .enumerate()
        .fold((0, 0.0f32), |b, (k, s)| if s > b.1 { (k, s) } else { b })
}

/// A rival peak almost as high as the best and not an octave away: the period is ambiguous.
fn is_ambiguous(scores: &[f32], best: usize) -> bool {
    let top = scores[best];
    scores.iter().enumerate().any(|(k, &s)| {
        let peak = (k == 0 || s > scores[k - 1]) && (k + 1 == scores.len() || s >= scores[k + 1]);
        // A tenth of the best lag or more away, counted in whole hops.
        let far = 10 * k.abs_diff(best) >= best + MIN_LAG;
        // Within 4 % of double or half the best lag.
        let (low, high) = (k.min(best) + MIN_LAG, k.max(best) + MIN_LAG);
        let octave = 25 * high.abs_diff(2 * low) <= 2 * low;
        peak && far && !octave && s >= RIVAL * top
    })
}

/// The lag of the best score in hops, moved by the parabola through it and its neighbours.
fn interpolated_lag(scores: &[f32], best: usize) -> f32 {
    let lag = (best + MIN_LAG) as f32;
    if best > 0 && best + 1 < scores.len() {
        let (a, b, c) = (scores[best - 1], scores[best], scores[best + 1]);
        let d = a - 2.0 * b + c;
        if d.abs() > f32::EPSILON {
            return lag + 0.5 * (a - c) / d;
        }
    }
    lag
}

/// `period` folded by factors of two into 70 to 140 BPM.
fn fold_into_range(mut period: f32) -> f32 {
    // A period of any real input needs at most one step; the bound keeps a nonsense value (zero,
    // negative) from looping.
    for _ in 0..4 {
        if period < 60.0 / 140.0 {
            period *= 2.0;
        } else if period > 60.0 / 70.0 {
            period /= 2.0;
        } else {
            break;
        }
    }
    period
}

fn centre_of(curve: &VecDeque<(u64, f32)>) -> u64 {
    curve.back().map_or(0, |c| c.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoothstep_eases_between_its_edges() {
        assert_eq!(smoothstep(2.0, 6.0, 1.0), 0.0);
        assert_eq!(smoothstep(2.0, 6.0, 9.0), 1.0);
        assert_eq!(smoothstep(2.0, 6.0, 4.0), 0.5);
        assert!((smoothstep(2.0, 6.0, 3.0) - 0.156_25).abs() < 1e-6);
        assert!((smoothstep(2.0, 6.0, 5.0) - 0.843_75).abs() < 1e-6);
        assert!((smoothstep(30.0, 70.0, 40.0) - 0.156_25).abs() < 1e-6);
    }

    /// A deterministic pseudo-random value in 0..1.
    fn noise(state: &mut u32) -> f32 {
        *state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (*state >> 8) as f32 / (1u32 << 24) as f32
    }

    /// Feeds hops of `secs` seconds where `flux(t)` gives the flux at stream time `t`; returns the
    /// estimates with the time (s) of the hop they came with.
    fn run(secs: f32, mut flux: impl FnMut(f32) -> f32) -> Vec<(f32, Estimate)> {
        let mut tempo = Tempo::new();
        let mut out = Vec::new();
        let hops = (secs * RATE / HOP as f32) as u64;
        for k in 0..hops {
            let centre = (k + 2) * HOP;
            let t = centre as f32 / RATE;
            if let Some(e) = tempo.push(centre, flux(t)) {
                out.push((t, e));
            }
        }
        out
    }

    /// A pulse train: a short decaying bump at every `period` seconds starting at `first`.
    fn bumps(t: f32, period: f32, first: f32, height: f32) -> f32 {
        let d = (t - first).rem_euclid(period);
        if t < first {
            0.0
        } else {
            height * (-d / 0.01).exp()
        }
    }

    /// The distance in ms from the predicted next beat to the nearest true beat.
    fn phase_error_ms(e: &Estimate, period: f32, first: f32) -> f32 {
        let next = e.next_beat as f32 / RATE;
        let d = (next - first).rem_euclid(period);
        let d = if d > period / 2.0 { d - period } else { d };
        d * 1000.0
    }

    /// The integration test binaries compile this file in through `onset.rs` too; the estimator's
    /// tests run once, in the crate's own unit-test binary, which keeps the whole suite fast.
    fn unit_binary() -> bool {
        module_path!().starts_with("takt::")
    }

    #[test]
    fn a_click_track_at_120_bpm_locks_within_10_s_with_the_right_tempo_and_phase() {
        if !unit_binary() {
            return;
        }
        let first = 0.31;
        let estimates = run(30.0, |t| bumps(t, 0.5, first, 40.0));
        let locked: Vec<_> = estimates.iter().filter(|(_, e)| e.locked).collect();
        assert!(!locked.is_empty(), "never locked");
        assert!(locked[0].0 <= 10.0, "locked at {} s", locked[0].0);
        let (_, last) = estimates.last().unwrap();
        assert!(last.locked && last.confidence > 0.8, "{last:?}");
        assert!((last.period - 0.5).abs() < 0.015, "period {}", last.period);
        assert!(phase_error_ms(last, 0.5, first).abs() < 30.0, "{last:?}");
    }

    #[test]
    fn a_drum_pattern_with_kick_snare_and_hats_locks_on_the_beat() {
        if !unit_binary() {
            return;
        }
        // Kick on 1 and 3 (strong), snare on 2 and 4, hats on the eighths, 100 BPM folded: 0.6 s.
        let beat = 0.6;
        let first = 0.2;
        let flux = |t: f32| {
            let kick = bumps(t, beat * 2.0, first, 40.0);
            let snare = bumps(t, beat * 2.0, first + beat, 25.0);
            let hat = bumps(t, beat / 2.0, first, 8.0);
            kick + snare + hat
        };
        let estimates = run(40.0, flux);
        let (_, last) = estimates.last().unwrap();
        assert!(last.locked, "{last:?}");
        assert!((last.period - beat).abs() / beat < 0.03, "{last:?}");
        assert!(phase_error_ms(last, beat, first).abs() < 60.0, "{last:?}");
    }

    #[test]
    fn noise_never_locks() {
        if !unit_binary() {
            return;
        }
        let mut state = 7;
        let estimates = run(60.0, |_| noise(&mut state) * 10.0);
        assert!(estimates.len() > 100);
        let locked = estimates.iter().filter(|(_, e)| e.locked).count();
        assert!(
            locked * 10 <= estimates.len(),
            "{locked} of {}",
            estimates.len()
        );
        assert!(estimates.iter().all(|(_, e)| e.confidence < 0.5));
    }

    #[test]
    fn silence_gives_no_lock_and_no_confidence() {
        if !unit_binary() {
            return;
        }
        let estimates = run(20.0, |_| 0.0);
        assert!(estimates.len() > 50);
        assert!(estimates
            .iter()
            .all(|(_, e)| !e.locked && e.confidence == 0.0));
    }

    #[test]
    fn two_competing_periods_in_a_four_to_three_ratio_are_not_trusted() {
        if !unit_binary() {
            return;
        }
        // 0.6 s and 0.45 s with equal autocorrelation (the denser train is a little weaker): the 100 BPM
        // against 134 BPM case of the corpus.
        let estimates = run(60.0, |t| {
            bumps(t, 0.6, 0.1, 30.0) + bumps(t, 0.45, 0.25, 26.0)
        });
        assert!(estimates.len() > 100);
        let locked = estimates.iter().filter(|(_, e)| e.locked).count();
        // Mostly unlocked: the two peaks hover around the 15 % margin, so a share still locks.
        assert!(
            locked * 100 <= estimates.len() * 35,
            "{locked} of {}",
            estimates.len()
        );
    }

    #[test]
    fn it_coasts_nothing_by_itself_a_new_estimate_follows_a_changed_tempo() {
        if !unit_binary() {
            return;
        }
        // 120 BPM for 30 s, then 100 BPM (0.6 s) for 40 s.
        let flux = |t: f32| {
            if t < 30.0 {
                bumps(t, 0.5, 0.0, 40.0)
            } else {
                bumps(t - 30.0, 0.6, 0.0, 40.0)
            }
        };
        let estimates = run(70.0, flux);
        let (_, last) = estimates.last().unwrap();
        assert!((last.period - 0.6).abs() < 0.02, "{last:?}");
    }

    #[test]
    fn the_estimate_comes_every_quarter_second_after_four_seconds() {
        if !unit_binary() {
            return;
        }
        let estimates = run(10.0, |t| bumps(t, 0.5, 0.0, 40.0));
        let first = estimates[0].0;
        assert!((4.0..5.0).contains(&first), "first at {first}");
        let gap = estimates[1].0 - estimates[0].0;
        assert!((gap - 0.256).abs() < 0.01, "gap {gap}");
    }

    // ---- Pins for the arithmetic: each test reads one stage through its own seam. ----

    /// A curve of `values`, one per hop, as the estimator keeps it.
    fn curve_of(values: &[f32]) -> Tempo {
        let mut tempo = Tempo::new();
        tempo.curve = values
            .iter()
            .enumerate()
            .map(|(k, &v)| ((k as u64 + 2) * HOP, v))
            .collect();
        tempo
    }

    /// A curve of impulse trains (`(period in hops, first hop, height)`) plus a little noise.
    fn trains(hops: usize, trains: &[(f32, f32, f32)], noise_level: f32) -> Vec<f32> {
        let mut state = 7u32;
        let mut out: Vec<f32> = (0..hops).map(|_| noise_level * noise(&mut state)).collect();
        for &(period, first, height) in trains {
            let mut at = first;
            while (at as usize) < hops {
                out[at as usize] += height;
                at += period;
            }
        }
        out
    }

    /// The peak search written plainly in f64: autocorrelation, comb with the prior, the best lag,
    /// the ratio against the median, the rival rule, the parabola and the fold.
    fn reference_analysis(x: &[f32]) -> Option<(f32, f32)> {
        let n = x.len();
        let mut acf = vec![0.0f64; 2 * MAX_LAG + 1];
        for lag in MIN_LAG..=2 * MAX_LAG {
            let sum: f64 = (0..n - lag)
                .map(|i| f64::from(x[i]) * f64::from(x[i + lag]))
                .sum();
            acf[lag] = sum / (n - lag) as f64;
        }
        let scores: Vec<f64> = (MIN_LAG..=MAX_LAG)
            .map(|lag| {
                let octaves = (lag as f64 * f64::from(HOP_S) / 0.5).log2() / 0.5;
                (acf[lag] + 0.5 * acf[2 * lag]) * (-0.5 * octaves * octaves).exp()
            })
            .collect();
        let mut best = 0;
        for k in 1..scores.len() {
            if scores[k] > scores[best] {
                best = k;
            }
        }
        let top = scores[best];
        if top <= 0.0 {
            return None;
        }
        let mut sorted = scores.clone();
        sorted.sort_by(f64::total_cmp);
        let median = sorted[sorted.len() / 2];
        let mut ratio = ((top - median) / top).clamp(0.0, 1.0);
        let best_lag = (best + MIN_LAG) as f64;
        let mut rival = false;
        for k in 0..scores.len() {
            let lag = (k + MIN_LAG) as f64;
            let above_left = k == 0 || scores[k] > scores[k - 1];
            let above_right = k + 1 == scores.len() || scores[k] >= scores[k + 1];
            let far = (lag / best_lag - 1.0).abs() > 0.1;
            let octave = (lag.max(best_lag) / lag.min(best_lag) - 2.0).abs() < 0.08;
            if above_left && above_right && far && !octave && scores[k] >= 0.85 * top {
                rival = true;
            }
        }
        if rival {
            ratio = ratio.min(0.3);
        }
        let mut lag = (best + MIN_LAG) as f64;
        if best > 0 && best + 1 < scores.len() {
            let (a, b, c) = (scores[best - 1], scores[best], scores[best + 1]);
            let d = a - 2.0 * b + c;
            if d.abs() > f64::from(f32::EPSILON) {
                lag += 0.5 * (a - c) / d;
            }
        }
        let mut period = lag * f64::from(HOP_S);
        while period < 60.0 / 140.0 {
            period *= 2.0;
        }
        while period > 60.0 / 70.0 {
            period /= 2.0;
        }
        Some((period as f32, ratio as f32))
    }

    fn assert_analysis_matches_the_reference(x: &[f32], what: &str) {
        let mut tempo = curve_of(x);
        let got = tempo.analyse();
        let want = reference_analysis(x);
        match (got, want) {
            (Some((p, r)), Some((wp, wr))) => {
                assert!((p - wp).abs() < 1e-3, "{what}: period {p} against {wp}");
                assert!((r - wr).abs() < 1e-3, "{what}: ratio {r} against {wr}");
            }
            (None, None) => {}
            other => panic!("{what}: {other:?}"),
        }
    }

    #[test]
    fn the_peak_search_agrees_with_a_plain_reference_on_clean_trains() {
        if !unit_binary() {
            return;
        }
        let cases: [(&str, Vec<f32>); 6] = [
            ("0.5 s", trains(600, &[(46.875, 3.0, 10.0)], 0.5)),
            ("0.6 s", trains(700, &[(56.25, 5.0, 10.0)], 0.5)),
            ("0.33 s folds up", trains(600, &[(30.9, 2.0, 10.0)], 0.5)),
            ("0.95 s folds down", trains(900, &[(89.0, 4.0, 10.0)], 0.5)),
            ("0.3 s at the edge", trains(600, &[(28.1, 2.0, 10.0)], 0.5)),
            (
                "1.0 s at the other edge",
                trains(900, &[(93.75, 4.0, 10.0)], 0.5),
            ),
        ];
        for (what, x) in &cases {
            assert_analysis_matches_the_reference(x, what);
        }
    }

    #[test]
    fn the_peak_search_agrees_with_the_reference_on_noise_and_competing_trains() {
        if !unit_binary() {
            return;
        }
        let mut state = 99u32;
        let noisy: Vec<f32> = (0..700).map(|_| noise(&mut state)).collect();
        assert_analysis_matches_the_reference(&noisy, "noise");
        let rivals = trains(900, &[(56.25, 5.0, 30.0), (42.2, 9.0, 26.0)], 0.3);
        assert_analysis_matches_the_reference(&rivals, "two rivals");
        let mut tempo = curve_of(&rivals);
        let (_, ratio) = tempo.analyse().unwrap();
        assert!(ratio <= AMBIGUOUS_CAP + 1e-6, "{ratio}");
        // A train and its octave are not rivals.
        let octave = trains(900, &[(46.875, 3.0, 20.0), (93.75, 3.0, 12.0)], 0.3);
        assert_analysis_matches_the_reference(&octave, "octave");
        let mut tempo = curve_of(&octave);
        let (_, ratio) = tempo.analyse().unwrap();
        assert!(ratio > AMBIGUOUS_CAP, "{ratio}");
    }

    #[test]
    fn a_curve_without_a_positive_score_has_no_analysis() {
        assert_eq!(curve_of(&[0.0; 600]).analyse(), None);
        let mut tempo = curve_of(&[0.0; 600]);
        let e = tempo.estimate();
        assert!(!e.locked);
        assert_eq!((e.period, e.next_beat, e.confidence), (0.5, 0, 0.0));
    }

    /// The `finish` of a curve with one impulse at `at` (the newest hop is later and empty).
    fn impulse_curve(at_s: f64, now_s: f64) -> Tempo {
        let mut tempo = Tempo::new();
        let sample = |s: f64| (s * f64::from(RATE)).round() as u64;
        tempo.curve = [(sample(at_s), 1.0), (sample(now_s), 0.0)]
            .into_iter()
            .collect();
        tempo
    }

    #[test]
    fn the_next_beat_is_the_phase_of_the_curve_ahead_of_the_newest_hop() {
        // Impulse at 1.1 s, period 0.5 s: the phase is 0.2 of a period; the newest hop is at 2.0 s,
        // so the next beat is at 2.1 s.
        let mut tempo = impulse_curve(1.1, 2.0);
        assert_eq!(tempo.finish(0.5, 0.9).next_beat, 100_800);
        // Newest hop at 2.15 s: 0.05 s past a beat, the next is 0.45 s on, at 2.6 s.
        let mut tempo = impulse_curve(1.1, 2.15);
        assert_eq!(tempo.finish(0.5, 0.9).next_beat, 124_800);
        // A period that is not a divisor of a second.
        let mut tempo = impulse_curve(1.0, 3.0);
        let e = tempo.finish(0.4, 0.9);
        // 1.0 s is phase 0.2 of 0.4 s; 3.0 s is 0.2 of the period past 2.8 s: the next beat is 3.0 s.
        assert_eq!(e.next_beat, 144_000);
        assert_eq!(e.period, 0.4);
    }

    #[test]
    fn a_curve_without_weight_is_no_estimate() {
        let mut tempo = impulse_curve(1.0, 2.0);
        tempo.curve[0].1 = 0.0;
        tempo.locked = true;
        let e = tempo.finish(0.5, 0.9);
        assert!(!e.locked);
        assert_eq!(e.next_beat, 0);
    }

    #[test]
    fn the_jump_of_the_predicted_beat_is_kept_within_half_a_period() {
        let mut tempo = impulse_curve(1.1, 2.0);
        tempo.finish(0.5, 0.9);
        assert!(tempo.jumps.is_empty());
        // The next beat moves 10 ms later.
        let mut moved = impulse_curve(1.11, 2.0);
        moved.last_beat = tempo.last_beat;
        moved.finish(0.5, 0.9);
        assert!((moved.jumps[0] - 0.01).abs() < 1e-4, "{:?}", moved.jumps);
        // 10 ms earlier.
        let mut moved = impulse_curve(1.09, 2.0);
        moved.last_beat = tempo.last_beat;
        moved.finish(0.5, 0.9);
        assert!((moved.jumps[0] + 0.01).abs() < 1e-4, "{:?}", moved.jumps);
        // 0.26 s later is 0.24 s earlier, one period less.
        let mut moved = impulse_curve(1.36, 2.0);
        moved.last_beat = tempo.last_beat;
        moved.finish(0.5, 0.9);
        assert!((moved.jumps[0] + 0.24).abs() < 1e-3, "{:?}", moved.jumps);
    }

    #[test]
    fn only_the_last_sixteen_jumps_are_kept() {
        let mut tempo = impulse_curve(1.1, 2.0);
        for _ in 0..40 {
            tempo.finish(0.5, 0.9);
        }
        assert_eq!(tempo.jumps.len(), JITTER_OF);
    }

    #[test]
    fn the_jitter_is_the_spread_of_the_jumps_in_ms_and_infinite_below_eight() {
        let mut tempo = Tempo::new();
        tempo.jumps = [0.01f32; 7].into_iter().collect();
        assert_eq!(tempo.jitter_ms(), f32::INFINITY);
        tempo.jumps = [0.0f32; 8].into_iter().collect();
        assert_eq!(tempo.jitter_ms(), 0.0);
        // Spread 10 ms around a mean of 20 ms, and the same around zero.
        tempo.jumps = [0.01f32, 0.03].into_iter().cycle().take(8).collect();
        assert!((tempo.jitter_ms() - 10.0).abs() < 1e-3);
        tempo.jumps = [-0.01f32, 0.01].into_iter().cycle().take(12).collect();
        assert!((tempo.jitter_ms() - 10.0).abs() < 1e-3);
        // Three at one value and one far off: a mean that is not a member.
        tempo.jumps = [0.0f32, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.04]
            .into_iter()
            .collect();
        let mean = 0.005f32;
        let var = (7.0 * mean * mean + (0.04 - mean) * (0.04 - mean)) / 8.0;
        assert!((tempo.jitter_ms() - var.sqrt() * 1000.0).abs() < 1e-3);
    }

    /// A tempo whose gate sees `jitter_ms` of 0 (sixteen zero jumps and a repeating beat).
    fn steady_tempo() -> Tempo {
        let mut tempo = impulse_curve(1.1, 2.0);
        for _ in 0..JITTER_OF + 1 {
            tempo.finish(0.5, 0.0);
        }
        tempo.lock_run = 0;
        tempo.unlock_run = 0;
        tempo.locked = false;
        tempo
    }

    #[test]
    fn the_gate_locks_after_four_good_updates_and_a_ratio_of_exactly_one_half_is_good() {
        let mut tempo = steady_tempo();
        for _ in 0..LOCK_UPDATES - 1 {
            assert!(!tempo.finish(0.5, 0.5).locked);
        }
        assert!(tempo.finish(0.5, 0.5).locked);
        // A bad update in between starts the count again.
        let mut tempo = steady_tempo();
        for _ in 0..LOCK_UPDATES - 1 {
            tempo.finish(0.5, 0.6);
        }
        assert!(!tempo.finish(0.5, 0.49).locked);
        for _ in 0..LOCK_UPDATES - 1 {
            assert!(!tempo.finish(0.5, 0.6).locked);
        }
        assert!(tempo.finish(0.5, 0.6).locked);
    }

    #[test]
    fn a_jitter_a_little_under_forty_ms_locks_and_a_jitter_over_it_never_does() {
        let mut tempo = steady_tempo();
        // Sixteen jumps whose spread is exactly 40 ms.
        tempo.jumps = [-0.04f32, 0.04]
            .into_iter()
            .cycle()
            .take(JITTER_OF)
            .collect();
        assert!((tempo.jitter_ms() - 40.0).abs() < 1e-3);
        // `finish` adds a jump of about zero, which moves the spread a little under 40 ms.
        for _ in 0..LOCK_UPDATES {
            tempo.finish(0.5, 0.9);
        }
        assert!(tempo.locked);
        let mut tempo = steady_tempo();
        tempo.jumps = [-0.045f32, 0.045]
            .into_iter()
            .cycle()
            .take(JITTER_OF)
            .collect();
        for _ in 0..LOCK_UPDATES {
            tempo.finish(0.5, 0.9);
        }
        assert!(!tempo.locked);
    }

    #[test]
    fn the_gate_unlocks_after_eight_bad_updates_and_a_good_one_clears_the_count() {
        let mut tempo = steady_tempo();
        tempo.locked = true;
        for _ in 0..UNLOCK_UPDATES - 1 {
            assert!(tempo.finish(0.5, 0.2).locked);
        }
        assert!(!tempo.finish(0.5, 0.2).locked);
        assert_eq!(tempo.lock_run, 0);
        // A ratio of 0.35 is not bad.
        let mut tempo = steady_tempo();
        tempo.locked = true;
        for _ in 0..3 * UNLOCK_UPDATES {
            assert!(tempo.finish(0.5, 0.35).locked);
        }
        // A good update between bad ones clears the count.
        let mut tempo = steady_tempo();
        tempo.locked = true;
        for _ in 0..UNLOCK_UPDATES - 1 {
            tempo.finish(0.5, 0.2);
        }
        tempo.finish(0.5, 0.9);
        assert_eq!(tempo.unlock_run, 0);
        for _ in 0..UNLOCK_UPDATES - 1 {
            assert!(tempo.finish(0.5, 0.2).locked);
        }
        // A jitter above 70 ms is bad whatever the ratio.
        let mut tempo = steady_tempo();
        tempo.locked = true;
        tempo.jumps = [-0.2f32, 0.2].into_iter().cycle().take(JITTER_OF).collect();
        for _ in 0..UNLOCK_UPDATES - 1 {
            assert!(tempo.finish(0.5, 0.9).locked);
        }
        assert!(!tempo.finish(0.5, 0.9).locked);
    }

    #[test]
    fn the_confidence_is_the_product_of_the_ratio_and_the_jitter_easings() {
        let mut tempo = steady_tempo();
        // Jitter near zero: 1 - smoothstep(30, 70, 0) is 1.
        let e = tempo.finish(0.5, 0.65);
        assert!((e.confidence - 0.5).abs() < 1e-3, "{}", e.confidence);
        assert_eq!(tempo.finish(0.5, 0.5).confidence, 0.0);
        assert_eq!(tempo.finish(0.5, 0.8).confidence, 1.0);
    }

    #[test]
    fn the_estimate_and_the_buffers_follow_the_hop_counts() {
        if !unit_binary() {
            return;
        }
        let mut tempo = Tempo::new();
        let mut state = 5u32;
        let mut first = None;
        for k in 0..2_000u64 {
            let flux = 1.0 + noise(&mut state);
            let got = tempo.push((k + 2) * HOP, flux);
            if got.is_some() && first.is_none() {
                first = Some(k);
            }
            assert!(tempo.recent.len() <= AVERAGE && tempo.curve.len() <= HISTORY);
        }
        assert_eq!(first, Some(MIN_HOPS as u64 - 1));
        assert_eq!(tempo.recent.len(), AVERAGE);
        assert_eq!(tempo.curve.len(), HISTORY);
        // The moving mean is of the last 47 values.
        let mean: f32 = tempo.recent.iter().sum::<f32>() / AVERAGE as f32;
        assert!((tempo.recent_sum / AVERAGE as f32 - mean).abs() < 1e-3);
        // After the first estimate the next comes exactly STEP hops on.
        let mut tempo = Tempo::new();
        let mut at = Vec::new();
        for k in 0..2 * MIN_HOPS as u64 {
            if tempo.push((k + 2) * HOP, 1.0 + noise(&mut state)).is_some() {
                at.push(k);
            }
        }
        assert_eq!(at[1] - at[0], STEP as u64);
    }

    #[test]
    fn the_best_score_is_the_first_of_equals_and_zero_when_nothing_is_positive() {
        assert_eq!(best_of(&[0.0, 1.0, 3.0, 3.0, 2.0]), (2, 3.0));
        assert_eq!(best_of(&[2.0, 2.0]), (0, 2.0));
        assert_eq!(best_of(&[0.0, 0.0]).1, 0.0);
        assert_eq!(best_of(&[-1.0, -2.0]).1, 0.0);
    }

    /// 67 scores (lags 28 to 94), `base` everywhere, with the given `(index, value)` set.
    fn scores_with(base: f32, set: &[(usize, f32)]) -> Vec<f32> {
        let mut scores = vec![base; MAX_LAG - MIN_LAG + 1];
        for &(k, v) in set {
            scores[k] = v;
        }
        scores
    }

    #[test]
    fn a_rival_peak_must_be_far_not_an_octave_a_peak_and_within_85_percent() {
        // Best at index 10 (lag 38); a rival at index 40 (lag 68): far, not an octave.
        assert!(is_ambiguous(
            &scores_with(0.0, &[(10, 10.0), (40, 8.5)]),
            10
        ));
        assert!(!is_ambiguous(
            &scores_with(0.0, &[(10, 10.0), (40, 8.4)]),
            10
        ));
        // At the best itself and a close lag (10 % of it or less) are not rivals.
        assert!(!is_ambiguous(
            &scores_with(0.0, &[(10, 10.0), (12, 9.0)]),
            10
        ));
        // Just over 10 % away (lag 38 against 42: 10.5 %) is far enough...
        assert!(is_ambiguous(
            &scores_with(0.0, &[(10, 10.0), (14, 9.0)]),
            10
        ));
        // ...and an octave (lag 76 against 38) is not a rival.
        assert!(!is_ambiguous(
            &scores_with(0.0, &[(10, 10.0), (48, 9.0)]),
            10
        ));
        // Within 0.08 of a ratio of two is still an octave: lag 79 (2.079) and lag 73 (1.921) are,
        // lag 80 (2.105) and lag 72 (1.895) are not.
        assert!(!is_ambiguous(
            &scores_with(0.0, &[(10, 10.0), (51, 9.0)]),
            10
        ));
        assert!(is_ambiguous(
            &scores_with(0.0, &[(10, 10.0), (52, 9.0)]),
            10
        ));
        assert!(!is_ambiguous(
            &scores_with(0.0, &[(10, 10.0), (45, 9.0)]),
            10
        ));
        assert!(is_ambiguous(
            &scores_with(0.0, &[(10, 10.0), (44, 9.0)]),
            10
        ));
        // The slope of the best itself is no rival, even a flat foot of it (not above its left
        // neighbour), though it is far and high enough.
        assert!(!is_ambiguous(
            &scores_with(
                0.0,
                &[
                    (10, 10.0),
                    (11, 9.9),
                    (12, 9.8),
                    (13, 9.6),
                    (14, 9.4),
                    (15, 9.0),
                    (16, 9.0)
                ]
            ),
            10
        ));
        // A flat top counts once: a plateau's first point is no peak (not above its left neighbour),
        // the second is (it is not below its right one).
        assert!(is_ambiguous(
            &scores_with(0.0, &[(10, 10.0), (40, 9.0), (41, 9.0)]),
            10
        ));
        // A rival at the very first or last lag.
        assert!(is_ambiguous(&scores_with(0.0, &[(20, 10.0), (0, 9.0)]), 20));
        assert!(is_ambiguous(
            &scores_with(0.0, &[(30, 10.0), (66, 9.0)]),
            30
        ));
        // Nothing else is high.
        assert!(!is_ambiguous(&scores_with(0.0, &[(10, 10.0)]), 10));
    }

    #[test]
    fn the_parabola_moves_the_lag_by_half_the_slope_over_the_curvature() {
        // Neighbours 3 and 5 around 6: the peak is a quarter of a lag towards the 5.
        let scores = scores_with(0.0, &[(9, 3.0), (10, 6.0), (11, 5.0)]);
        assert!(
            (interpolated_lag(&scores, 10) - (38.0 + 0.5 * (3.0 - 5.0) / (3.0 - 12.0 + 5.0))).abs()
                < 1e-6
        );
        assert!((interpolated_lag(&scores, 10) - 38.25).abs() < 1e-6);
        let scores = scores_with(0.0, &[(9, 5.0), (10, 6.0), (11, 3.0)]);
        assert!((interpolated_lag(&scores, 10) - 37.75).abs() < 1e-6);
        // A flat top has no curvature: the lag itself.
        let scores = scores_with(0.0, &[(9, 6.0), (10, 6.0), (11, 6.0)]);
        assert_eq!(interpolated_lag(&scores, 10), 38.0);
        // At the edges there is no neighbour on one side.
        let scores = scores_with(1.0, &[(0, 6.0)]);
        assert_eq!(interpolated_lag(&scores, 0), 28.0);
        let last = MAX_LAG - MIN_LAG;
        let scores = scores_with(1.0, &[(last, 6.0)]);
        assert_eq!(interpolated_lag(&scores, last), MAX_LAG as f32);
        // One lag before the end still interpolates.
        let scores = scores_with(1.0, &[(last - 1, 6.0), (last, 5.0), (last - 2, 3.0)]);
        assert!(
            (interpolated_lag(&scores, last - 1)
                - (MAX_LAG as f32 - 1.0 + 0.5 * (3.0 - 5.0) / (3.0 - 12.0 + 5.0)))
                .abs()
                < 1e-6
        );
    }

    #[test]
    fn a_period_is_folded_into_70_to_140_bpm_and_the_limits_themselves_stay() {
        assert_eq!(fold_into_range(0.5), 0.5);
        assert_eq!(fold_into_range(0.2), 0.8);
        assert_eq!(fold_into_range(0.3), 0.6);
        assert_eq!(fold_into_range(1.0), 0.5);
        assert_eq!(fold_into_range(1.9), 0.475);
        assert_eq!(fold_into_range(60.0 / 140.0), 60.0 / 140.0);
        assert_eq!(fold_into_range(60.0 / 70.0), 60.0 / 70.0);
        assert_eq!(fold_into_range(0.1), 0.8);
    }

    #[test]
    fn a_jitter_between_30_and_70_ms_takes_confidence_away() {
        let mut tempo = steady_tempo();
        tempo.jumps = [-0.05f32, 0.05]
            .into_iter()
            .cycle()
            .take(JITTER_OF)
            .collect();
        let e = tempo.finish(0.5, 0.8);
        let jitter = tempo.jitter_ms();
        assert!((40.0..60.0).contains(&jitter), "{jitter}");
        // Plainly: the jitter's easing between 30 and 70 ms, taken from one.
        let t = (jitter - 30.0) / 40.0;
        let eased = t * t * (3.0 - 2.0 * t);
        assert!(
            (e.confidence - (1.0 - eased)).abs() < 1e-4,
            "{}",
            e.confidence
        );
        assert!(e.confidence > 0.1 && e.confidence < 0.9);
    }

    #[test]
    fn the_rising_side_of_the_best_itself_is_no_rival() {
        // Lag 34 to 37 climb to the best at lag 38: far (over 10 %) and high enough, but not peaks.
        assert!(!is_ambiguous(
            &scores_with(0.0, &[(6, 9.0), (7, 9.2), (8, 9.4), (9, 9.6), (10, 10.0)]),
            10
        ));
    }

    #[test]
    fn no_pair_of_lags_sits_exactly_on_a_ratio_limit() {
        // `far` (over 0.1 from the best) and `octave` (under 0.08 from two) compare a quotient of two
        // lags with a limit; the quotient is never that limit in f32, so `>=` and `<=` cannot change
        // a result.
        for a in MIN_LAG..=MAX_LAG {
            for b in MIN_LAG..=MAX_LAG {
                let (a, b) = (a as f32, b as f32);
                assert_ne!((a / b - 1.0).abs(), 0.1);
                assert_ne!((a.max(b) / a.min(b) - 2.0).abs(), 0.08);
            }
        }
    }

    #[test]
    fn a_curvature_of_exactly_epsilon_is_still_none() {
        // d = a - 2b + c = EPSILON: not above it, so the lag stays.
        let scores = scores_with(0.0, &[(11, f32::EPSILON)]);
        assert_eq!(interpolated_lag(&scores, 10), 38.0);
        let scores = scores_with(0.0, &[(11, 2.0 * f32::EPSILON)]);
        assert!((interpolated_lag(&scores, 10) - 37.5).abs() < 1e-6);
    }

    #[test]
    fn jumps_that_are_all_the_same_have_no_jitter() {
        let mut tempo = Tempo::new();
        tempo.jumps.extend([0.01; JITTER_OF / 2]);
        assert!(tempo.jitter_ms() < 0.01, "{}", tempo.jitter_ms());
    }

    /// Sixteen jumps whose jitter is exactly `ms`, not a rounding next to it.
    fn jumps_with_jitter(ms: f32) -> VecDeque<f32> {
        let near = (ms / 1000.0).to_bits();
        let mut tempo = Tempo::new();
        (near - 64..near + 64)
            .map(f32::from_bits)
            .find_map(|x| {
                tempo.jumps = (0..JITTER_OF)
                    .map(|k| if k % 2 == 0 { x } else { -x })
                    .collect();
                (tempo.jitter_ms() == ms).then(|| tempo.jumps.clone())
            })
            .expect("a spread with that jitter")
    }

    /// An estimator with a curve that has a clear phase, ready for `finish`.
    fn with_beats() -> Tempo {
        let mut tempo = Tempo::new();
        for k in 0..500u64 {
            let value = if k % 47 == 0 { 1.0 } else { 0.0 };
            tempo.curve.push_back(((k + 2) * HOP, value));
        }
        tempo
    }

    #[test]
    fn a_lock_holds_at_a_jitter_of_exactly_70_ms() {
        let mut tempo = with_beats();
        tempo.locked = true;
        tempo.jumps = jumps_with_jitter(70.0);
        tempo.finish(0.5, 0.9);
        assert_eq!(tempo.unlock_run, 0);
    }

    #[test]
    fn a_jump_of_more_than_half_a_period_is_the_short_way_round() {
        let mut tempo = with_beats();
        let beat = tempo.finish(0.5, 0.9).next_beat as f64 / f64::from(RATE);
        for (moved, want) in [(0.05, 0.05), (0.45, -0.05), (-0.45, 0.05), (1.05, 0.05)] {
            tempo.jumps.clear();
            tempo.last_beat = Some(beat - moved);
            tempo.finish(0.5, 0.9);
            let got = *tempo.jumps.back().unwrap();
            assert!((got - want).abs() < 1e-4, "{moved}: {got}");
        }
    }
}
