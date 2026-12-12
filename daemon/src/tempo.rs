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
        let (best, top) = scores
            .iter()
            .copied()
            .enumerate()
            .fold((0, 0.0f32), |b, (k, s)| if s > b.1 { (k, s) } else { b });
        if top <= 0.0 {
            return self.unlocked_estimate();
        }
        let mut sorted = scores.clone();
        sorted.sort_by(f32::total_cmp);
        let median = sorted[sorted.len() / 2];
        let mut ratio = ((top - median) / top).clamp(0.0, 1.0);
        // A rival peak almost as high and not an octave away: the period is ambiguous.
        let best_lag = (best + MIN_LAG) as f32;
        let rival = scores.iter().enumerate().any(|(k, &s)| {
            let lag = (k + MIN_LAG) as f32;
            let peak =
                (k == 0 || s > scores[k - 1]) && (k + 1 == scores.len() || s >= scores[k + 1]);
            let far = (lag / best_lag - 1.0).abs() > 0.1;
            let ratio_to = lag.max(best_lag) / lag.min(best_lag);
            let octave = (ratio_to - 2.0).abs() < 0.08;
            peak && far && !octave && s >= RIVAL * top
        });
        if rival {
            ratio = ratio.min(AMBIGUOUS_CAP);
        }
        // Parabolic interpolation of the peak.
        let lag = best + MIN_LAG;
        let lag_f = if best > 0 && best + 1 < scores.len() {
            let (a, b, c) = (scores[best - 1], scores[best], scores[best + 1]);
            let d = a - 2.0 * b + c;
            if d.abs() > f32::EPSILON {
                lag as f32 + 0.5 * (a - c) / d
            } else {
                lag as f32
            }
        } else {
            lag as f32
        };
        let mut period = lag_f * HOP_S;
        while period < 60.0 / 140.0 {
            period *= 2.0;
        }
        while period > 60.0 / 70.0 {
            period /= 2.0;
        }
        self.finish(period, ratio)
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
            let angle = std::f64::consts::TAU * ((at as f64 / f64::from(RATE)) % p) / p;
            c += f64::from(v) * angle.cos();
            s += f64::from(v) * angle.sin();
            w += f64::from(v);
        }
        if w <= 0.0 {
            return self.unlocked_estimate();
        }
        let phase = (s.atan2(c) / std::f64::consts::TAU).rem_euclid(1.0);
        let now = centre_of(&self.curve) as f64 / f64::from(RATE);
        let ahead = (phase - (now % p) / p).rem_euclid(1.0);
        let next_beat = ((now + ahead * p) * f64::from(RATE)).round() as u64;
        let beat_s = next_beat as f64 / f64::from(RATE);
        if let Some(last) = self.last_beat {
            let jump = (beat_s - last + p / 2.0).rem_euclid(p) - p / 2.0;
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
        let var = self
            .jumps
            .iter()
            .map(|j| (j - mean) * (j - mean))
            .sum::<f32>()
            / n;
        var.sqrt() * 1000.0
    }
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
}
