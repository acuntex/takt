//! The tempo and phase of the music, from the spectral flux of the audio the daemon plays: a
//! continuous onset-strength curve (the flux minus its 0.5 s moving average), its autocorrelation
//! over the last 16 s with a comb and a tempo prior around 120 BPM, whose peak is folded into 70 to
//! 140 BPM, and the phase as the argmax of the curve on the beat grid. A gate (peak ratio,
//! ambiguity, phase jitter and the contrast of the grid against the half-beat points) says when the
//! estimate may be believed. Pure: it takes one flux value per hop and says where the next beat is
//! in the stream; the caller dates it.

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
/// The folded periods, in hops (70 to 140 BPM), and how far the autocorrelation is needed: four
/// of the longest (60/70 s is 80.4 hops).
const FOLD_MIN: f32 = 60.0 / 140.0;
const FOLD_MAX: f32 = 60.0 / 70.0;
const ACF_MAX: usize = 4 * 81 + 2;
/// The beat grid must stand out from the half-beat points this much to lock, and below the lower
/// one for 2 s it unlocks; the best candidate must beat the second by the same kind of margins.
const CONTRAST_LOCK: f32 = 1.30;
const CONTRAST_UNLOCK: f32 = 1.10;
/// The weaker lock for off-beat music (reggae): the grid hardly stands out from the half-beat
/// points, but the period is clear and steady.
const WEAK_RATIO: f32 = 0.70;
const WEAK_JITTER_MS: f32 = 20.0;
/// Weak locks must hold for 2 s of updates, clean ones for one.
const WEAK_UPDATES: usize = 8;
/// The low band must favour the other phase by this factor, for `SHIFT_UPDATES` updates in a row,
/// to move the phase half a period.
const SHIFT_BY: f32 = 1.15;
const SHIFT_UPDATES: usize = 4;
const DOMINANCE_LOCK: f32 = 1.15;
const DOMINANCE_UNLOCK: f32 = 1.05;
/// Candidates whose score is within this share of the best are ties, which the prior breaks.
const TIE: f32 = 1.05;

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

/// What the gate looked at in the last estimate, for the log: how far the autocorrelation's peak
/// stands out, how far the beat grid stands out from the half-beat points, how far the chosen
/// period leads the next one, the phase jitter in ms (infinite until it is known) and the lock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gate {
    pub ratio: f32,
    pub contrast: f32,
    pub dominance: f32,
    pub jitter_ms: f32,
    /// The period of the estimate, seconds.
    pub period: f32,
    pub locked: bool,
    /// The phase sits half a period after the loudest points, on the low band's (only below the
    /// clean contrast).
    pub offbeat: bool,
}

pub struct Tempo {
    /// The gate of the last estimate that had a period; none after one that had not.
    gate: Option<Gate>,
    /// The flux of the newest hops, for the moving average.
    recent: VecDeque<f32>,
    recent_sum: f32,
    /// The onset-strength curve: `(centre sample, value)`, newest last.
    curve: VecDeque<(u64, f32)>,
    /// The same for the low band alone.
    low_recent: VecDeque<f32>,
    low_sum: f32,
    low_curve: VecDeque<f32>,
    /// The phase is held half a period after the loudest points, and how many updates in a row
    /// the low band has favoured the other phase.
    shift_votes: usize,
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
    /// Scratch for the autocorrelation.
    values: Vec<f32>,
    low_values: Vec<f32>,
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
            gate: None,
            recent: VecDeque::with_capacity(AVERAGE + 1),
            recent_sum: 0.0,
            curve: VecDeque::with_capacity(HISTORY + 1),
            low_recent: VecDeque::with_capacity(AVERAGE + 1),
            low_sum: 0.0,
            low_curve: VecDeque::with_capacity(HISTORY + 1),
            shift_votes: 0,
            since: 0,
            jumps: VecDeque::with_capacity(JITTER_OF + 1),
            last_beat: None,
            lock_run: 0,
            unlock_run: 0,
            locked: false,
            values: Vec::with_capacity(HISTORY),
            low_values: Vec::with_capacity(HISTORY),
            acf: vec![0.0; ACF_MAX + 2],
        }
    }

    /// Takes the flux of the next hop (its centre sample, the sum over the bands and the low band's
    /// own); returns an estimate every `STEP` hops once there is enough curve.
    pub fn push(&mut self, centre: u64, flux: f32, low: f32) -> Option<Estimate> {
        self.low_recent.push_back(low);
        self.low_sum += low;
        if self.low_recent.len() > AVERAGE {
            self.low_sum -= self.low_recent.pop_front().unwrap_or(0.0);
        }
        let low_mean = self.low_sum / self.low_recent.len() as f32;
        self.low_curve.push_back((low - low_mean).max(0.0));
        if self.low_curve.len() > HISTORY {
            self.low_curve.pop_front();
        }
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
        self.low_values.clear();
        self.low_values.extend(self.low_curve.iter());
        let n = self.values.len();
        let x = &self.values;
        let acf0 = x.iter().map(|v| v * v).sum::<f32>() / n as f32;
        for lag in MIN_LAG..=ACF_MAX {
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
        if acf0 <= f32::EPSILON {
            return self.unlocked_estimate();
        }
        // The raw peak folded into 70 to 140 BPM (octaves do not matter for a swing).
        let fold = |mut p: f32| {
            while p < FOLD_MIN {
                p *= 2.0;
            }
            while p > FOLD_MAX {
                p /= 2.0;
            }
            p
        };
        let raw = lag_f * HOP_S;
        // Only the raw peak: its 2:3, 3:2, 3:4 and 4:3 relatives as further candidates picked
        // polyrhythm grids on busy music (docs/viz-harness.md). The list stays a list for them to
        // come back behind a gate.
        let periods = [fold(raw)];
        let mut candidates: Vec<Candidate> = periods
            .into_iter()
            .map(|period| self.candidate(period, acf0))
            .collect();
        candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
        let top_score = candidates[0].score;
        if top_score <= 0.0 {
            return self.unlocked_estimate();
        }
        // The prior only breaks ties: among the near-best, the period closest to 120 BPM.
        let chosen = candidates
            .iter()
            .filter(|c| c.score * TIE >= top_score)
            .min_by(|a, b| {
                (a.period / PRIOR_S)
                    .log2()
                    .abs()
                    .total_cmp(&(b.period / PRIOR_S).log2().abs())
            })
            .copied()
            .unwrap_or(candidates[0]);
        let second = candidates
            .iter()
            .filter(|c| (c.period / chosen.period - 1.0).abs() >= 0.02)
            .map(|c| c.score)
            .fold(0.0f32, f32::max);
        let dominance = if second > 0.0 {
            chosen.score / second
        } else {
            f32::INFINITY
        };
        self.finish(chosen, ratio, dominance)
    }

    /// The comb (the mean autocorrelation at one to four periods) and the contrast of the beat
    /// grid against the half-beat points, with the grid's phase.
    fn candidate(&self, period: f32, acf0: f32) -> Candidate {
        let at = |lag: f32| {
            let l = lag / HOP_S;
            let k = l.floor() as usize;
            if k + 1 >= self.acf.len() {
                return 0.0;
            }
            let f = l - k as f32;
            self.acf[k] * (1.0 - f) + self.acf[k + 1] * f
        };
        let comb = (1..=4).map(|k| at(period * k as f32) / acf0).sum::<f32>() / 4.0;
        let hops = period / HOP_S;
        let n = self.values.len();
        let mean = self.values.iter().sum::<f32>() / n as f32;
        let (mut best_theta, mut best_on, mut best_off) = (0.0f32, -1.0f32, 0.0f32);
        let steps = hops.round() as usize;
        for step in 0..steps {
            let theta = step as f32 * hops / steps as f32;
            let Some(on) = grid_mean(&self.values, theta, hops, false) else {
                continue;
            };
            if on > best_on {
                let off = grid_mean(&self.values, theta, hops, true).unwrap_or(0.0);
                (best_theta, best_on, best_off) = (theta, on, off);
            }
        }
        let contrast = (best_on / (best_off + 0.05 * mean).max(f32::EPSILON)).min(10.0);
        Candidate {
            period,
            theta: best_theta,
            contrast,
            score: comb.max(0.0) * contrast,
        }
    }

    /// The gate of the newest estimate, if it found a period.
    pub fn gate(&self) -> Option<Gate> {
        self.gate
    }

    /// No usable period: nothing is locked and nothing believed.
    fn unlocked_estimate(&mut self) -> Estimate {
        self.gate = None;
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

    /// The next beat of the chosen grid, the jitter of the last beats, the gate and the lock.
    fn finish(&mut self, c: Candidate, ratio: f32, dominance: f32) -> Estimate {
        let p = f64::from(c.period);
        let first = self.curve.front().map_or(0, |c| c.0);
        let last = centre_of(&self.curve);
        let hop = f64::from(HOP_S);
        let newest = (last - first) as f64 / HOP as f64;
        let hops = p / hop;
        let weak_contrast = c.contrast < CONTRAST_LOCK;
        // The first grid point after the newest hop, for a grid at `theta` hops.
        let next_of = |theta: f64| {
            let m = ((newest - theta) / hops).floor() + 1.0;
            first + ((theta + m * hops) * HOP as f64).round() as u64
        };
        let seconds = |beat: u64| beat as f64 / f64::from(RATE);
        let (grid, offbeat) = if weak_contrast {
            self.pick_phase(&c, |theta| seconds(next_of(theta)))
        } else {
            self.shift_votes = 0;
            (f64::from(c.theta), false)
        };
        let next_beat = next_of(grid);
        let beat_s = seconds(next_beat);
        if let Some(prev) = self.last_beat {
            let jump = (beat_s - prev + p / 2.0).rem_euclid(p) - p / 2.0;
            self.jumps.push_back(jump as f32);
            if self.jumps.len() > JITTER_OF {
                self.jumps.pop_front();
            }
        }
        self.last_beat = Some(beat_s);
        let jitter = self.jitter_ms();
        let contrast = c.contrast;
        let clean = ratio >= 0.5 && jitter <= 40.0 && contrast >= CONTRAST_LOCK;
        let weak = ratio >= WEAK_RATIO && jitter <= WEAK_JITTER_MS && contrast >= CONTRAST_UNLOCK;
        let confidence = smoothstep(0.5, 0.8, ratio)
            * (1.0 - smoothstep(30.0, 70.0, jitter))
            * (0.5 + 0.5 * smoothstep(1.15, 1.6, contrast));
        if self.locked {
            if ratio < 0.35
                || jitter > 70.0
                || contrast < CONTRAST_UNLOCK
                || dominance < DOMINANCE_UNLOCK
            {
                self.unlock_run += 1;
                if self.unlock_run >= UNLOCK_UPDATES {
                    self.locked = false;
                    self.lock_run = 0;
                }
            } else {
                self.unlock_run = 0;
            }
        } else if (clean || weak) && dominance >= DOMINANCE_LOCK {
            self.lock_run += 1;
            if self.lock_run >= if clean { LOCK_UPDATES } else { WEAK_UPDATES } {
                self.locked = true;
                self.unlock_run = 0;
            }
        } else {
            self.lock_run = 0;
        }
        self.gate = Some(Gate {
            ratio,
            contrast,
            dominance,
            jitter_ms: jitter,
            period: c.period,
            locked: self.locked,
            offbeat,
        });
        Estimate {
            period: c.period,
            next_beat,
            confidence,
            locked: self.locked,
        }
    }

    /// Below the clean contrast the loudest points may be the skank, not the beat, and which of
    /// the two grids (the loudest points or half a period after them) the curve's argmax picks
    /// can alternate. The grid the last estimate held (the one whose next beat is the nearer to
    /// the last one) is kept, unless the low band (kick, one-drop) favours the other by
    /// `SHIFT_BY` for `SHIFT_UPDATES` updates in a row; the first time the low band picks. A tie
    /// or a silent low band keeps the phase. Returns the grid's theta and whether it is the one
    /// half a period after the loudest points.
    fn pick_phase(&mut self, c: &Candidate, beat_of: impl Fn(f64) -> f64) -> (f64, bool) {
        let hops = c.period / HOP_S;
        let own = grid_mean(&self.low_values, c.theta, hops, false).unwrap_or(0.0);
        let after = grid_mean(&self.low_values, c.theta, hops, true).unwrap_or(0.0);
        let mean = self.low_values.iter().sum::<f32>() / self.low_values.len().max(1) as f32;
        let floor = 0.05 * mean;
        let thetas = [f64::from(c.theta), f64::from(c.theta + hops / 2.0)];
        let lows = [own, after];
        let p = f64::from(c.period);
        let mut held = match self.last_beat {
            Some(prev) => {
                let off = |k: usize| {
                    ((beat_of(thetas[k]) - prev + p / 2.0).rem_euclid(p) - p / 2.0).abs()
                };
                usize::from(off(1) < off(0))
            }
            None => usize::from(after > own),
        };
        let other = 1 - held;
        if lows[other] > 0.0 && lows[other] >= SHIFT_BY * (lows[held] + floor) {
            self.shift_votes += 1;
            if self.shift_votes >= SHIFT_UPDATES {
                held = other;
                self.shift_votes = 0;
            }
        } else {
            self.shift_votes = 0;
        }
        (thetas[held], held == 1)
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

/// The mean of the curve on a grid of `hops` apart from `theta`, each point the largest of the hop
/// and its neighbours (a bump spreads); with `half` the points half a period after the grid's. The
/// grid stops half a period short of the end either way, so both count the same points.
fn grid_mean(values: &[f32], theta: f32, hops: f32, half: bool) -> Option<f32> {
    let offset = if half { hops / 2.0 } else { 0.0 };
    let n = values.len() as f32;
    let sample = |pos: f32| {
        let i = pos.round() as i64;
        (i - 1..=i + 1)
            .filter(|&j| j >= 0 && (j as usize) < values.len())
            .map(|j| values[j as usize])
            .fold(0.0f32, f32::max)
    };
    let (mut sum, mut count) = (0.0f32, 0u32);
    let mut pos = theta;
    while pos + hops / 2.0 < n {
        sum += sample(pos + offset);
        count += 1;
        pos += hops;
    }
    (count > 0).then(|| sum / count as f32)
}

/// One period the grid is tried at: where its beats fall (hops into the curve), how far the beat
/// grid stands out from the half-beat points, and the comb times the contrast.
#[derive(Clone, Copy)]
struct Candidate {
    period: f32,
    theta: f32,
    contrast: f32,
    score: f32,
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
        run_bands(secs, |t| (flux(t), flux(t))).0
    }

    /// The same with the low band apart: `bands(t)` gives the flux over all bands and the low
    /// band's. Returns the estimates and the estimator with the gate of the last one.
    fn run_bands(
        secs: f32,
        mut bands: impl FnMut(f32) -> (f32, f32),
    ) -> (Vec<(f32, Estimate)>, Tempo) {
        let mut tempo = Tempo::new();
        let mut out = Vec::new();
        let hops = (secs * RATE / HOP as f32) as u64;
        for k in 0..hops {
            let centre = (k + 2) * HOP;
            let t = centre as f32 / RATE;
            let (flux, low) = bands(t);
            if let Some(e) = tempo.push(centre, flux, low) {
                out.push((t, e));
            }
        }
        (out, tempo)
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
    fn the_gate_of_the_last_estimate_is_kept_for_the_log_and_silence_has_none() {
        if !unit_binary() {
            return;
        }
        let clicks = fed(30.0, |t| bumps(t, 0.5, 0.31, 40.0));
        let gate = clicks.gate().expect("a gate after an estimate");
        assert!(gate.locked, "{gate:?}");
        assert!((gate.period - 0.5).abs() < 0.015, "{gate:?}");
        assert!(
            gate.ratio >= 0.5 && gate.contrast >= CONTRAST_LOCK,
            "{gate:?}"
        );
        assert!(gate.dominance >= DOMINANCE_LOCK, "{gate:?}");
        assert!(gate.jitter_ms < 40.0, "{gate:?}");
        // Nothing to estimate from: no period, so no gate to look at.
        assert!(fed(10.0, |_| 0.0).gate().is_none());
    }

    #[test]
    fn a_grid_a_little_louder_than_the_half_beat_points_locks_weakly_at_half_size() {
        if !unit_binary() {
            return;
        }
        // The one-drop shape: the half-beat points are nearly as loud as the beats.
        let flux = |t: f32| bumps(t, 0.83, 0.1, 30.0) + bumps(t, 0.83, 0.1 + 0.415, 24.0);
        let (estimates, tempo) = run_bands(40.0, |t| (flux(t), flux(t)));
        let gate = tempo.gate().expect("a gate");
        assert!(
            gate.contrast >= 1.10 && gate.contrast < CONTRAST_LOCK,
            "{gate:?}"
        );
        assert!(gate.locked && !gate.offbeat, "{gate:?}");
        assert!((gate.period - 0.83).abs() < 0.02, "{gate:?}");
        let (_, last) = estimates.last().unwrap();
        // Half size at the weakest contrast, full size from 1.6 on.
        assert!(last.confidence > 0.3 && last.confidence < 0.6, "{last:?}");
        // The same grid with as much on the half-beat points is no pulse.
        let flat = |t: f32| bumps(t, 0.83, 0.1, 30.0) + bumps(t, 0.83, 0.1 + 0.415, 30.0);
        let (_, tempo) = run_bands(40.0, |t| (flat(t), flat(t)));
        assert!(
            !tempo.gate().is_some_and(|g| g.locked),
            "{:?}",
            tempo.gate()
        );
    }

    #[test]
    fn a_kick_on_the_beat_under_a_louder_skank_moves_the_phase_to_the_kick() {
        if !unit_binary() {
            return;
        }
        let kick = |t: f32| bumps(t, 0.83, 0.1, 30.0);
        let skank = |t: f32| bumps(t, 0.83, 0.1 + 0.415, 34.0);
        let (estimates, tempo) = run_bands(40.0, |t| (kick(t) + skank(t), kick(t)));
        let gate = tempo.gate().expect("a gate");
        assert!(gate.locked && gate.offbeat, "{gate:?}");
        assert!(gate.contrast < CONTRAST_LOCK, "{gate:?}");
        let (_, last) = estimates.last().unwrap();
        assert!(phase_error_ms(last, 0.83, 0.1).abs() < 30.0, "{last:?}");
        // A low band that is silent has no opinion: the phase stays.
        let (_, tempo) = run_bands(40.0, |t| (kick(t) + skank(t), 0.0));
        assert!(!tempo.gate().is_some_and(|g| g.offbeat));
        // Without a low band that tells them apart the phase stays on the louder points.
        let (estimates, tempo) = run_bands(40.0, |t| (kick(t) + skank(t), kick(t) + skank(t)));
        assert!(!tempo.gate().unwrap().offbeat);
        let (_, last) = estimates.last().unwrap();
        assert!(
            phase_error_ms(last, 0.83, 0.1 + 0.415).abs() < 30.0,
            "{last:?}"
        );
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

    /// A bump with a sustained tail (a pad or a reverb after the attack).
    fn tailed(t: f32, period: f32, first: f32, height: f32, tail: f32) -> f32 {
        if t < first {
            return 0.0;
        }
        let d = (t - first).rem_euclid(period);
        height * (-d / tail).exp()
    }

    #[test]
    fn a_sustained_tail_does_not_drag_the_phase_late() {
        let (period, first) = (0.5, 0.2);
        let estimates = run(40.0, |t| {
            tailed(t, period, first, 40.0, 0.01) + tailed(t, period, first, 12.0, 0.08)
        });
        let (_, last) = estimates.last().unwrap();
        assert!(last.locked, "{last:?}");
        let error = phase_error_ms(last, period, first);
        assert!(error.abs() < 25.0, "{error} ms");
    }

    /// A tempo that has been fed `secs` seconds of `flux`, with the scratch of its last estimate.
    fn fed(secs: f32, mut flux: impl FnMut(f32) -> f32) -> Tempo {
        let mut tempo = Tempo::new();
        for k in 0..(secs * RATE / HOP as f32) as u64 {
            let centre = (k + 2) * HOP;
            let flux = flux(centre as f32 / RATE);
            tempo.push(centre, flux, flux);
        }
        tempo.estimate();
        tempo
    }

    #[test]
    fn a_grid_as_loud_between_the_beats_as_on_them_has_no_contrast() {
        let flux = |t: f32| bumps(t, 0.6, 0.1, 30.0) + bumps(t, 0.6, 0.4, 30.0);
        let tempo = fed(30.0, flux);
        let c = tempo.candidate(0.6, 1.0);
        assert!(c.contrast < CONTRAST_UNLOCK, "contrast {}", c.contrast);
        // The same beats without the half-beat bumps stand out.
        let clean = fed(30.0, |t| bumps(t, 0.6, 0.1, 30.0));
        let c = clean.candidate(0.6, 1.0);
        assert!(c.contrast > 3.0, "contrast {}", c.contrast);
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
