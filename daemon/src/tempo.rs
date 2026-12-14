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
        let Some((lag_f, ratio)) = peak(&scores) else {
            return self.unlocked_estimate();
        };
        if acf0 <= f32::EPSILON {
            return self.unlocked_estimate();
        }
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
        let Some((chosen, dominance)) = select(&candidates) else {
            return self.unlocked_estimate();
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
            let jump = wrapped(beat_s - prev, p);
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
                let off = |k: usize| wrapped(beat_of(thetas[k]) - prev, p).abs();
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
        let var = self.jumps.iter().map(|j| (j - mean).powi(2)).sum::<f32>() / n;
        var.sqrt() * 1000.0
    }
}

/// The highest of the scores of the lags from `MIN_LAG` up: its lag in hops (between whole lags
/// by a parabola) and how far it stands out, 0 to 1. None when no score is above zero.
fn peak(scores: &[f32]) -> Option<(f32, f32)> {
    let (best, top) = scores
        .iter()
        .copied()
        .enumerate()
        .fold((0, 0.0f32), |b, (k, s)| if s > b.1 { (k, s) } else { b });
    if top <= 0.0 {
        return None;
    }
    let mut sorted = scores.to_vec();
    sorted.sort_by(f32::total_cmp);
    let median = sorted[sorted.len() / 2];
    let mut ratio = ((top - median) / top).clamp(0.0, 1.0);
    // A rival peak almost as high and not an octave away: the period is ambiguous.
    let rival = scores.iter().enumerate().any(|(k, &s)| {
        let peak = (k == 0 || s > scores[k - 1]) && (k + 1 == scores.len() || s >= scores[k + 1]);
        // A tenth of the best lag or more away, counted in whole hops.
        let far = 10 * k.abs_diff(best) >= best + MIN_LAG;
        // Within 4 % of double or half the best lag.
        let (low, high) = (k.min(best) + MIN_LAG, k.max(best) + MIN_LAG);
        let octave = 25 * high.abs_diff(2 * low) <= 2 * low;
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
    Some((lag_f, ratio))
}

/// The period folded into 70 to 140 BPM (octaves do not matter for a swing). Four steps are
/// enough for every lag that is tried.
fn fold(mut p: f32) -> f32 {
    for _ in 0..4 {
        if p < FOLD_MIN {
            p *= 2.0;
        }
        if p > FOLD_MAX {
            p /= 2.0;
        }
    }
    p
}

/// The candidate to believe, from a list with the best score first, and how far its score leads
/// the next different period (infinite when there is none). The prior only breaks ties: among the
/// near-best, the period closest to 120 BPM.
fn select(candidates: &[Candidate]) -> Option<(Candidate, f32)> {
    let top_score = candidates.first()?.score;
    if top_score <= 0.0 {
        return None;
    }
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
    // The chosen score is above zero, so no other period gives infinity.
    Some((chosen, chosen.score / second))
}

/// How far a prediction moved, wrapped into plus or minus half a period.
fn wrapped(moved: f64, period: f64) -> f64 {
    moved - period * (moved / period).round()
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
    // Bounded by the curve: a grid is at least a hop wide.
    for _ in 0..values.len() {
        if pos + hops / 2.0 >= n {
            break;
        }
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

    #[test]
    fn the_folded_range_is_70_to_140_bpm_and_the_autocorrelation_reaches_four_periods() {
        assert!((FOLD_MIN - 0.428_571_4).abs() < 1e-6);
        assert!((FOLD_MAX - 0.857_142_9).abs() < 1e-6);
        assert_eq!(ACF_MAX, 326);
    }

    #[test]
    fn a_period_is_folded_by_octaves_into_the_range_and_its_edges_stay() {
        assert_eq!(fold(FOLD_MIN), FOLD_MIN);
        assert_eq!(fold(FOLD_MAX), FOLD_MAX);
        assert_eq!(fold(0.3), 0.6);
        assert_eq!(fold(0.93), 0.465);
        assert_eq!(fold(0.6), 0.6);
    }

    fn candidate_of(period: f32, score: f32) -> Candidate {
        Candidate {
            period,
            theta: 0.0,
            contrast: 2.0,
            score,
        }
    }

    #[test]
    fn a_tie_goes_to_the_period_nearest_120_bpm_in_either_order() {
        for (first, second) in [(0.55, 0.9), (0.9, 0.55)] {
            let list = [candidate_of(first, 1.0), candidate_of(second, 0.99)];
            let (chosen, dominance) = select(&list).unwrap();
            assert_eq!(chosen.period, 0.55);
            let lead = if first == 0.55 { 1.0 / 0.99 } else { 0.99 };
            assert!((dominance - lead).abs() < 1e-6, "{dominance}");
        }
        let (chosen, dominance) =
            select(&[candidate_of(0.9, 1.04), candidate_of(0.5, 1.0)]).unwrap();
        assert_eq!(chosen.period, 0.5);
        assert!((dominance - 1.0 / 1.04).abs() < 1e-6, "{dominance}");
    }

    #[test]
    fn a_candidate_well_behind_the_best_is_no_tie_and_a_lone_one_leads_infinitely() {
        let (chosen, dominance) =
            select(&[candidate_of(0.9, 1.0), candidate_of(0.5, 0.5)]).unwrap();
        assert_eq!(chosen.period, 0.9);
        assert_eq!(dominance, 2.0);
        let (_, dominance) = select(&[candidate_of(0.5, 1.0), candidate_of(0.505, 0.9)]).unwrap();
        assert_eq!(dominance, f32::INFINITY);
        assert!(select(&[candidate_of(0.5, 0.0)]).is_none());
        assert!(select(&[]).is_none());
    }

    #[test]
    fn the_grid_mean_takes_each_point_with_its_neighbours_and_stops_half_a_period_early() {
        let values = [1.0, 2.0, 3.0, 9.0, 0.0, 0.0, 0.0, 0.0, 0.0, 7.0];
        // Points 0 and 4: max(1, 2) and max(9, 0, 0); 8 is half a period from the end.
        assert_eq!(grid_mean(&values, 0.0, 4.0, false), Some(5.5));
        // Half a period later: points 2 and 6.
        assert_eq!(grid_mean(&values, 0.0, 4.0, true), Some(4.5));
        assert_eq!(grid_mean(&values, 4.0, 20.0, false), None);
        // The left neighbour counts too.
        assert_eq!(grid_mean(&values, 4.0, 10.0, false), Some(9.0));
        assert_eq!(grid_mean(&values, 20.0, 4.0, false), None);
    }

    /// Deterministic values in 0..`top`.
    fn random(seed: u32, len: usize, top: f32) -> Vec<f32> {
        let mut state = seed;
        (0..len).map(|_| noise(&mut state) * top).collect()
    }

    #[test]
    fn the_curves_are_the_flux_over_its_half_second_average_kept_for_16_s() {
        let flux = random(3, 1_700, 10.0);
        let low = random(11, 1_700, 10.0);
        let mut tempo = Tempo::new();
        for k in 0..flux.len() {
            tempo.push(k as u64 * HOP, flux[k], low[k]);
        }
        let over = |x: &[f32], k: usize| {
            let window = &x[(k + 1).saturating_sub(AVERAGE)..=k];
            (x[k] - window.iter().sum::<f32>() / window.len() as f32).max(0.0)
        };
        assert_eq!(tempo.curve.len(), HISTORY);
        assert_eq!(tempo.low_curve.len(), HISTORY);
        for i in 0..HISTORY {
            let k = flux.len() - HISTORY + i;
            assert_eq!(tempo.curve[i].0, k as u64 * HOP);
            assert!((tempo.curve[i].1 - over(&flux, k)).abs() < 1e-2, "{k}");
            assert!((tempo.low_curve[i] - over(&low, k)).abs() < 1e-2, "{k}");
        }
    }

    #[test]
    fn a_curve_whose_mean_square_is_nothing_has_no_period() {
        let mut tempo = Tempo::new();
        for k in 0..HISTORY {
            let value = if k % 47 == 0 { 2e-4 } else { 0.0 };
            tempo.curve.push_back((k as u64 * HOP, value));
            tempo.low_curve.push_back(value);
        }
        assert_eq!(tempo.estimate().confidence, 0.0);
        assert!(tempo.gate().is_none());
    }

    /// The comb, the grid's phase and the contrast, written out apart from the estimator.
    fn reference_candidate(values: &[f32], acf: &[f32], period: f32, acf0: f32) -> [f32; 3] {
        let at = |lag: f32| {
            let l = lag / HOP_S;
            let k = l as usize;
            if k + 1 >= acf.len() {
                return 0.0;
            }
            acf[k] + (acf[k + 1] - acf[k]) * (l - k as f32)
        };
        let comb = [1.0, 2.0, 3.0, 4.0]
            .iter()
            .map(|k| at(period * k) / acf0)
            .sum::<f32>()
            / 4.0;
        let hops = period / HOP_S;
        let mean = values.iter().sum::<f32>() / values.len() as f32;
        let steps = hops.round() as usize;
        let mut best = (0.0f32, -1.0f32);
        for step in 0..steps {
            let theta = step as f32 * hops / steps as f32;
            if let Some(on) = grid_mean(values, theta, hops, false) {
                if on > best.1 {
                    best = (theta, on);
                }
            }
        }
        let off = grid_mean(values, best.0, hops, true).unwrap_or(0.0);
        let contrast = (best.1 / (off + 0.05 * mean)).min(10.0);
        [best.0, contrast, comb.max(0.0) * contrast]
    }

    #[test]
    fn a_candidate_is_the_comb_of_four_periods_times_the_contrast_of_its_best_grid() {
        let mut tempo = Tempo::new();
        tempo.values = random(5, 900, 0.5);
        tempo.acf = random(7, ACF_MAX + 2, 1.0);
        let edge = |lag: f32| lag / 4.0 * HOP_S;
        for period in [0.45, 0.5, 0.61, 0.83, edge(327.5), edge(328.5)] {
            let c = tempo.candidate(period, 0.7);
            let [theta, contrast, score] =
                reference_candidate(&tempo.values, &tempo.acf, period, 0.7);
            assert!((c.theta - theta).abs() < 1e-3, "{period}: theta {theta}");
            assert!((c.contrast - contrast).abs() < 1e-4, "{period}: {contrast}");
            assert!((c.score - score).abs() < 1e-4, "{period}: {score}");
        }
    }

    #[test]
    fn of_equally_loud_grids_the_first_is_the_phase() {
        let mut tempo = Tempo::new();
        tempo.values = vec![0.5; 900];
        assert_eq!(tempo.candidate(0.5, 1.0).theta, 0.0);
    }

    /// An estimator with a curve of `len` hops, ready for `finish`.
    fn with_curve(len: usize) -> Tempo {
        let mut tempo = Tempo::new();
        for k in 0..len {
            tempo.curve.push_back(((k as u64 + 2) * HOP, 0.0));
        }
        tempo
    }

    fn finish_with(tempo: &mut Tempo, ratio: f32, contrast: f32, dominance: f32) -> Estimate {
        let c = Candidate {
            period: 0.5,
            theta: 3.25,
            contrast,
            score: 1.0,
        };
        tempo.finish(c, ratio, dominance)
    }

    #[test]
    fn the_next_beat_is_the_first_grid_point_after_the_newest_hop_and_its_jump_is_wrapped() {
        let hops = f64::from(0.5f32) / f64::from(HOP_S);
        let m = ((499.0 - 3.25) / hops).floor() + 1.0;
        let beat = 2 * HOP + ((3.25 + m * hops) * HOP as f64).round() as u64;
        let beat_s = beat as f64 / f64::from(RATE);
        for (back, jump) in [(0.55, 0.05), (0.9 * 0.5, -0.05), (1.1 * 0.5, 0.05)] {
            let mut tempo = with_curve(500);
            tempo.last_beat = Some(beat_s - back);
            assert_eq!(finish_with(&mut tempo, 0.9, 2.0, 2.0).next_beat, beat);
            let got = *tempo.jumps.back().unwrap();
            assert!((got - jump).abs() < 1e-4, "{back}: {got}");
            assert_eq!(tempo.last_beat, Some(beat_s));
        }
    }

    /// Sixteen jumps of plus and minus `ms`, whose spread is `ms`.
    fn spread(tempo: &mut Tempo, ms: f32) {
        tempo.jumps.clear();
        for k in 0..JITTER_OF {
            let sign = if k % 2 == 0 { 1.0 } else { -1.0 };
            tempo.jumps.push_back(sign * ms / 1000.0);
        }
    }

    /// One update with the given gate values; no earlier beat, so the jumps stay as set.
    fn update(tempo: &mut Tempo, ratio: f32, contrast: f32, dominance: f32, ms: f32) -> Estimate {
        spread(tempo, ms);
        tempo.last_beat = None;
        finish_with(tempo, ratio, contrast, dominance)
    }

    #[test]
    fn the_confidence_is_the_product_of_ratio_jitter_and_contrast() {
        let mut tempo = with_curve(500);
        let e = update(&mut tempo, 0.65, 1.3, 2.0, 40.0);
        let want = smoothstep(0.5, 0.8, 0.65)
            * (1.0 - smoothstep(30.0, 70.0, 40.0))
            * (0.5 + 0.5 * smoothstep(1.15, 1.6, 1.3));
        assert!((e.confidence - want).abs() < 1e-4, "{}", e.confidence);
    }

    #[test]
    fn a_clean_grid_locks_after_4_updates_and_a_weak_one_after_8() {
        for (contrast, ms, updates) in [(2.0, 30.0, LOCK_UPDATES), (1.2, 10.0, WEAK_UPDATES)] {
            let mut tempo = with_curve(500);
            for n in 1..updates {
                assert!(!update(&mut tempo, 0.8, contrast, 2.0, ms).locked, "{n}");
            }
            assert!(update(&mut tempo, 0.8, contrast, 2.0, ms).locked);
        }
        // Below the lower contrast neither locks.
        let mut tempo = with_curve(500);
        for _ in 0..2 * WEAK_UPDATES {
            assert!(!update(&mut tempo, 0.8, 1.05, 2.0, 10.0).locked);
        }
    }

    fn locked() -> Tempo {
        let mut tempo = with_curve(500);
        tempo.locked = true;
        tempo
    }

    /// A spread whose jitter is exactly `ms`, not a rounding next to it.
    fn exact_spread(ms: f32) -> f32 {
        let near = (ms / 1000.0).to_bits();
        let mut tempo = Tempo::new();
        (near - 64..near + 64)
            .map(|bits| f32::from_bits(bits) * 1000.0)
            .find(|&try_ms| {
                spread(&mut tempo, try_ms);
                tempo.jitter_ms() == ms
            })
            .expect("a spread with that jitter")
    }

    #[test]
    fn a_lock_holds_at_every_limit_and_is_lost_after_8_updates_past_any_one() {
        // At the limits themselves nothing counts towards the unlock.
        let at_70 = exact_spread(70.0);
        for (ratio, contrast, dominance, ms) in [
            (0.35, 2.0, 2.0, 30.0),
            (0.8, CONTRAST_UNLOCK, 2.0, 30.0),
            (0.8, 2.0, DOMINANCE_UNLOCK, 30.0),
            (0.8, 2.0, 2.0, at_70),
        ] {
            let mut tempo = locked();
            update(&mut tempo, ratio, contrast, dominance, ms);
            assert_eq!(tempo.unlock_run, 0, "{ratio} {contrast} {dominance} {ms}");
        }
        for (ratio, contrast, dominance, ms) in [
            (0.3, 2.0, 2.0, 30.0),
            (0.8, 2.0, 2.0, 100.0),
            (0.8, 1.05, 2.0, 30.0),
            (0.8, 2.0, 1.0, 30.0),
        ] {
            let mut tempo = locked();
            for n in 1..UNLOCK_UPDATES {
                assert!(
                    update(&mut tempo, ratio, contrast, dominance, ms).locked,
                    "{n}"
                );
            }
            assert!(!update(&mut tempo, ratio, contrast, dominance, ms).locked);
        }
    }

    #[test]
    fn a_grid_at_the_clean_contrast_does_not_vote_on_the_phase() {
        let mut tempo = with_curve(500);
        tempo.shift_votes = 2;
        update(&mut tempo, 0.8, CONTRAST_LOCK, 2.0, 10.0);
        assert_eq!(tempo.shift_votes, 0);
    }

    /// A low band with `own` on the grid from hop 2, ten hops apart, and `after` in between.
    fn low_band(own: f32, after: f32) -> (Tempo, Candidate) {
        let mut tempo = Tempo::new();
        tempo.low_values = vec![0.0; 100];
        for k in 0..10 {
            tempo.low_values[2 + 10 * k] = own;
            tempo.low_values[7 + 10 * k] = after;
        }
        let c = Candidate {
            period: 10.0 * HOP_S,
            theta: 2.0,
            contrast: 1.2,
            score: 1.0,
        };
        (tempo, c)
    }

    #[test]
    fn the_first_phase_is_the_one_the_low_band_is_louder_on() {
        for (own, after, offbeat) in [(1.0, 0.5, false), (0.5, 1.0, true), (1.0, 1.0, false)] {
            let (mut tempo, c) = low_band(own, after);
            let (theta, held) = tempo.pick_phase(&c, |theta| theta);
            assert_eq!(held, offbeat, "{own} {after}");
            assert!(
                (theta - if offbeat { 7.0 } else { 2.0 }).abs() < 1e-3,
                "{theta}"
            );
        }
    }

    #[test]
    fn the_phase_moves_after_4_updates_of_the_low_band_favouring_it_by_the_margin() {
        let (mut tempo, c) = low_band(1.0, 1.2);
        // The next beat of the own grid is where the last one said.
        tempo.last_beat = Some(2.0);
        let beat_of = |theta: f64| theta;
        for n in 1..SHIFT_UPDATES {
            assert!(!tempo.pick_phase(&c, beat_of).1);
            assert_eq!(tempo.shift_votes, n);
        }
        assert!(tempo.pick_phase(&c, beat_of).1);
        assert_eq!(tempo.shift_votes, 0);
        // Just under the margin over the floor there is no vote.
        let (mut tempo, c) = low_band(1.0, 1.15);
        tempo.last_beat = Some(2.0);
        tempo.pick_phase(&c, beat_of);
        assert_eq!(tempo.shift_votes, 0);
    }

    #[test]
    fn the_held_phase_is_the_one_whose_next_beat_is_nearest_the_last_one() {
        let (mut tempo, c) = low_band(1.0, 1.0);
        let p = f64::from(c.period);
        let beats = |theta: f64| if theta < 5.0 { 10.0 } else { 10.0 + 0.6 * p };
        for tenth in 0..20 {
            let prev = 10.0 + p * f64::from(tenth) / 10.0 + p / 40.0;
            let off = |beat: f64| {
                let turns = (beat - prev) / p;
                (turns - turns.round()).abs()
            };
            tempo.last_beat = Some(prev);
            tempo.shift_votes = 0;
            let held = tempo.pick_phase(&c, beats).1;
            assert_eq!(held, off(beats(7.0)) < off(beats(2.0)), "{tenth}");
        }
        // Equally near: the own grid.
        tempo.last_beat = Some(3.0);
        assert!(!tempo.pick_phase(&c, |_| 3.0).1);
    }

    #[test]
    fn jumps_that_are_all_the_same_have_no_jitter() {
        let mut tempo = Tempo::new();
        tempo.jumps.extend([0.01; JITTER_OF / 2]);
        assert!(tempo.jitter_ms() < 0.01, "{}", tempo.jitter_ms());
    }

    /// Scores of 0.5 everywhere but at the given places.
    fn scores_with(peaks: &[(usize, f32)]) -> Vec<f32> {
        let mut scores = vec![0.5; MAX_LAG - MIN_LAG + 1];
        for &(k, s) in peaks {
            scores[k] = s;
        }
        scores
    }

    #[test]
    fn of_two_equal_peaks_the_first_is_taken_and_the_other_makes_it_ambiguous() {
        let (lag, ratio) = peak(&scores_with(&[(10, 2.0), (40, 2.0)])).unwrap();
        assert_eq!(lag, (10 + MIN_LAG) as f32);
        assert_eq!(ratio, AMBIGUOUS_CAP);
    }

    #[test]
    fn a_lone_peak_stands_out_by_its_lead_over_the_median() {
        // Two scores below the rest: the median is the middle one, not one of the lowest.
        let (_, ratio) = peak(&scores_with(&[(10, 2.0), (30, 0.0), (50, 0.0)])).unwrap();
        assert!((ratio - 0.75).abs() < 1e-6, "{ratio}");
        assert!(peak(&[0.0; 20]).is_none());
    }

    #[test]
    fn only_a_peak_is_a_rival_not_a_slope_or_the_second_point_of_a_plateau() {
        // The far end of a plateau that begins too near the best to count.
        let plateau = scores_with(&[(10, 2.0), (13, 1.9), (14, 1.9)]);
        // The best peak's own flank.
        let flank = scores_with(&[(10, 2.0), (11, 1.95), (12, 1.9), (13, 1.85), (14, 1.8)]);
        let rise = scores_with(&[(37, 1.75), (38, 1.8), (39, 1.9), (40, 2.0)]);
        for scores in [plateau, flank, rise] {
            let (_, ratio) = peak(&scores).unwrap();
            assert!((ratio - 0.75).abs() < 1e-6, "{ratio} {scores:?}");
        }
    }

    #[test]
    fn a_peak_at_about_double_or_half_the_best_lag_is_no_rival() {
        // Lags 40 and 80, then 40 and 83 (within 4 % of double), each way round.
        for (best, other) in [(12, 52), (52, 12), (12, 55), (55, 12)] {
            let (_, ratio) = peak(&scores_with(&[(best, 2.0), (other, 1.9)])).unwrap();
            assert!((ratio - 0.75).abs() < 1e-6, "{best} {other}: {ratio}");
        }
    }

    #[test]
    fn a_peak_at_either_end_keeps_its_whole_lag() {
        for best in [0, MAX_LAG - MIN_LAG] {
            let (lag, _) = peak(&scores_with(&[(best, 2.0)])).unwrap();
            assert_eq!(lag, (best + MIN_LAG) as f32);
        }
    }

    #[test]
    fn a_parabola_no_more_curved_than_the_float_step_is_not_interpolated() {
        let mut scores = vec![0.0; 20];
        scores[10] = f32::EPSILON;
        scores[11] = f32::EPSILON;
        assert_eq!(peak(&scores).unwrap().0, (10 + MIN_LAG) as f32);
    }

    #[test]
    fn at_the_clean_contrast_the_low_band_does_not_move_the_grid() {
        let mut tempo = with_curve(500);
        // Loud half a period after theta 3.25, where a weak grid would be moved to.
        let hops = 0.5 / HOP_S;
        tempo.low_values = vec![0.0; 500];
        for k in 0..10 {
            tempo.low_values[(3.25 + hops / 2.0 + k as f32 * hops).round() as usize] = 1.0;
        }
        update(&mut tempo, 0.8, CONTRAST_LOCK, 2.0, 10.0);
        assert!(!tempo.gate().unwrap().offbeat);
    }

    #[test]
    fn the_next_beat_of_a_late_grid_is_still_within_a_period_of_the_newest_hop() {
        let mut tempo = with_curve(500);
        let c = Candidate {
            period: 0.5,
            theta: 20.0,
            contrast: 2.0,
            score: 1.0,
        };
        let next = tempo.finish(c, 0.9, 2.0).next_beat;
        let newest = 501 * HOP;
        assert!(next > newest && next <= newest + 24_001, "{next}");
    }
}
