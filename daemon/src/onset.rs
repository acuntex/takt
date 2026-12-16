//! Live onsets from the PCM the daemon already decodes: positive spectral flux over a 1024-point
//! FFT (hop 512, 48 kHz mono), an adaptive threshold (median of the last 0.5 s times 1.5 plus a
//! floor), peak picking and a refractory period. Mid and high onsets come from the flux of all bands,
//! low onsets from the low band's own flux with a threshold of its own; each kind is held to four a
//! second, so at most eight in all. Pure: it takes samples and reports where in the stream each onset
//! is; the caller dates it.

// The tempo of the music, from the flux this detector computes: a module of its own file, declared
// here so that every crate that includes this file gets it too.
#[path = "tempo.rs"]
pub mod tempo;
// The beat tracker, next to it; `BEAT_TRACKER` picks which of the two the `Tap` runs.
#[path = "beat.rs"]
pub mod beat;

/// The window and the hop, in samples at 48 kHz.
const WINDOW: usize = 1024;
const HOP: usize = 512;
const SAMPLE_RATE: f32 = 48_000.0;
/// The flux history the threshold's median is taken over: 0.5 s of hops.
const HISTORY: usize = 47;
/// No onset is reported before this many windows (0.1 s) of flux have been seen.
const MIN_HISTORY: usize = 10;
/// The threshold is this many times the median plus `FLOOR`.
const RATIO: f32 = 1.5;
/// Keeps a silent or steady stream from firing on rounding noise (magnitudes of a Hann-windowed
/// FFT of samples in -1..1).
const FLOOR: f32 = 2.0;
/// No second onset of the same picker within this many samples (250 ms): at most four a second.
const REFRACTORY: u64 = 12_000;
/// The low band's own picker: its threshold is this many times the median of its flux plus
/// `LOW_FLOOR`. Its 3 bins below `LOW_HZ` make a flux about a tenth of the mid band's, so it needs a
/// scale of its own; both values were chosen on recordings against kicks from a low-pass of the
/// audio (issue #342).
const LOW_RATIO: f32 = 8.0;
const LOW_FLOOR: f32 = 16.0;
/// The band edges.
const LOW_HZ: f32 = 150.0;
const HIGH_HZ: f32 = 4_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Band {
    Low,
    Mid,
    High,
}

/// One onset: where it is in the stream (the sample at the centre of the window that peaked),
/// how strong (0 to 1) and its band: low from the low band's own picker, else mid or high, whichever
/// had more of the flux. A low and a mid or high onset can stand at the same sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Onset {
    pub at: u64,
    pub strength: f32,
    pub band: Band,
}

pub struct Detector {
    pending: Vec<f32>,
    /// The stream sample at index 0 of `pending`.
    base: u64,
    previous: Option<Vec<f32>>,
    /// The last flux values, newest last: `(centre sample, total, [low, mid, high])`.
    fluxes: Vec<(u64, f32, [f32; 3])>,
    last_fired: Option<u64>,
    last_low: Option<u64>,
    refractory: u64,
    /// The flux of the hops the last `push` completed: `(centre sample, sum over the bands)`.
    pub last_flux: Vec<(u64, f32, f32)>,
    window: Vec<f32>,
    twiddle: Vec<(f32, f32)>,
}

impl Band {
    pub fn name(self) -> &'static str {
        match self {
            Band::Low => "low",
            Band::Mid => "mid",
            Band::High => "high",
        }
    }
}

impl Default for Detector {
    fn default() -> Self {
        Self::new()
    }
}

impl Detector {
    pub fn new() -> Self {
        let tau = std::f32::consts::TAU;
        Self {
            pending: Vec::new(),
            base: 0,
            previous: None,
            fluxes: Vec::new(),
            last_fired: None,
            last_low: None,
            refractory: REFRACTORY,
            last_flux: Vec::new(),
            window: (0..WINDOW)
                .map(|i| 0.5 - 0.5 * (tau * i as f32 / WINDOW as f32).cos())
                .collect(),
            twiddle: (0..WINDOW / 2)
                .map(|k| {
                    let angle = -tau * k as f32 / WINDOW as f32;
                    (angle.cos(), angle.sin())
                })
                .collect(),
        }
    }

    /// The same detector with another refractory period, in samples (a harness knob).
    #[cfg(test)]
    fn with_refractory(mut self, samples: u64) -> Self {
        self.refractory = samples;
        self
    }

    /// Takes the next mono samples (-1 to 1) and returns the onsets that became certain. An onset
    /// is reported one hop after its peak, once the next window shows the flux falling.
    pub fn push(&mut self, mono: &[f32]) -> Vec<Onset> {
        self.pending.extend_from_slice(mono);
        self.last_flux.clear();
        let mut found = Vec::new();
        while self.pending.len() >= WINDOW {
            let magnitudes = self.magnitudes();
            let centre = self.base + (WINDOW / 2) as u64;
            let flux = self.flux(&magnitudes);
            self.previous = Some(magnitudes);
            self.fluxes.push((centre, flux.iter().sum(), flux));
            self.last_flux.push((centre, flux.iter().sum(), flux[0]));
            if self.fluxes.len() > HISTORY + 3 {
                self.fluxes.remove(0);
            }
            found.extend(self.pick_low());
            found.extend(self.pick());
            self.pending.drain(..HOP);
            self.base += HOP as u64;
        }
        found
    }

    /// The magnitude spectrum of the first window of `pending` (bins 0 to WINDOW / 2).
    fn magnitudes(&self) -> Vec<f32> {
        let mut re = vec![0.0f32; WINDOW];
        let mut im = vec![0.0f32; WINDOW];
        // Bit-reversed load of the windowed samples.
        let bits = WINDOW.trailing_zeros();
        for i in 0..WINDOW {
            let j = i.reverse_bits() >> (usize::BITS - bits);
            re[j] = self.pending[i] * self.window[i];
        }
        let mut size = 2;
        while size <= WINDOW {
            let step = WINDOW / size;
            for start in (0..WINDOW).step_by(size) {
                for k in 0..size / 2 {
                    let (wr, wi) = self.twiddle[k * step];
                    let (a, b) = (start + k, start + k + size / 2);
                    let tr = re[b] * wr - im[b] * wi;
                    let ti = re[b] * wi + im[b] * wr;
                    re[b] = re[a] - tr;
                    im[b] = im[a] - ti;
                    re[a] += tr;
                    im[a] += ti;
                }
            }
            size *= 2;
        }
        (0..=WINDOW / 2).map(|k| re[k].hypot(im[k])).collect()
    }

    /// The positive spectral flux per band against the window before (none for the first).
    fn flux(&self, magnitudes: &[f32]) -> [f32; 3] {
        let mut out = [0.0f32; 3];
        let Some(previous) = &self.previous else {
            return out;
        };
        let bin_hz = SAMPLE_RATE / WINDOW as f32;
        for k in 1..magnitudes.len() {
            let rise = (magnitudes[k] - previous[k]).max(0.0);
            let hz = k as f32 * bin_hz;
            let band = if hz < LOW_HZ {
                0
            } else if hz < HIGH_HZ {
                1
            } else {
                2
            };
            out[band] += rise;
        }
        out
    }

    /// The low band's own onset, in the window before the newest: a peak of the low band's flux
    /// above its own threshold, with its own refractory period. The kick has too few bins below
    /// `LOW_HZ` to stand out in the total flux.
    fn pick_low(&mut self) -> Option<Onset> {
        let n = self.fluxes.len();
        if n < MIN_HISTORY {
            return None;
        }
        let (centre, _, bands) = self.fluxes[n - 2];
        let low = bands[0];
        if low <= self.fluxes[n - 3].2[0] || low <= self.fluxes[n - 1].2[0] {
            return None;
        }
        let mut history: Vec<f32> = self.fluxes[..n - 2].iter().map(|f| f.2[0]).collect();
        history.sort_by(|a, b| a.total_cmp(b));
        let median = history.get(history.len() / 2).copied().unwrap_or(0.0);
        let threshold = median * LOW_RATIO + LOW_FLOOR;
        if low <= threshold {
            return None;
        }
        if self
            .last_low
            .is_some_and(|last| centre < last + self.refractory)
        {
            return None;
        }
        self.last_low = Some(centre);
        Some(Onset {
            at: centre,
            strength: ((low - threshold) / threshold).clamp(0.0, 1.0),
            band: Band::Low,
        })
    }

    /// Looks at the window before the newest: a mid or high onset if the total flux peaks above
    /// the threshold, the refractory period has passed and the low band does not carry most of it.
    fn pick(&mut self) -> Option<Onset> {
        let n = self.fluxes.len();
        // Until the history holds some real flux the threshold means nothing: a stream or seek
        // that starts loud would otherwise fire at once.
        if n < MIN_HISTORY {
            return None;
        }
        let (centre, total, bands) = self.fluxes[n - 2];
        if total <= self.fluxes[n - 3].1 || total <= self.fluxes[n - 1].1 {
            return None;
        }
        let mut history: Vec<f32> = self.fluxes[..n - 2].iter().map(|f| f.1).collect();
        history.sort_by(|a, b| a.total_cmp(b));
        let median = history.get(history.len() / 2).copied().unwrap_or(0.0);
        let threshold = median * RATIO + FLOOR;
        if total <= threshold {
            return None;
        }
        if self
            .last_fired
            .is_some_and(|last| centre < last + self.refractory)
        {
            return None;
        }
        // Mostly low: the low band's own picker speaks for it, and it holds nothing back.
        if bands[0] >= bands[1] && bands[0] >= bands[2] {
            return None;
        }
        self.last_fired = Some(centre);
        let band = if bands[1] >= bands[2] {
            Band::Mid
        } else {
            Band::High
        };
        Some(Onset {
            at: centre,
            strength: ((total - threshold) / threshold).clamp(0.0, 1.0),
            band,
        })
    }
}

use std::time::{Duration, Instant};

/// How long after audio is handed to the player it is heard: the player's own cushion, which the
/// sink also asks `pacat` for (`--latency-msec`). The client feeds just in time, so a buffer that
/// only just covers the write-ahead makes every hiccup audible: at 200 ms the group offset wandered
/// ("sometimes better, sometimes worse"). Half a second absorbs the jitter and leaves a constant
/// offset the audio delay setting can trim. Changing this also changes pacat's buffer: a measured heard
/// delay needs its own constant.
pub const LEAD: Duration = Duration::from_millis(500);
/// Over how many seconds of audio the sample clock's anchor follows the hand-overs: long against
/// their bursts (three writes every 96 ms on the host), short against the drift of the player's clock.
const ANCHOR_SECS: f64 = 10.0;
/// A hand-over further than this (seconds) off the anchor sets it anew: the player's fill changed (it
/// ran dry, or the stream paused without a flush). Above any single write that hangs.
const ANCHOR_JUMP: f64 = 0.2;
/// Below this loudness (the 0 to 1 scale of `VisualLevels::level`) nothing is reported.
pub const LEVEL_FLOOR: f32 = 0.08;

/// A value 0 to 1 in thousandths.
fn thousandths_of(value: f32) -> u16 {
    (value.clamp(0.0, 1.0) * 1000.0).round() as u16
}

/// An onset dated for the clients: when it is heard.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timed {
    pub at: Instant,
    pub strength: f32,
    pub band: Band,
}

/// One S16LE stereo frame as the mean of its channels, on the scale of one.
fn mono_sample(frame: &[u8; 4]) -> f32 {
    let left = i16::from_le_bytes([frame[0], frame[1]]) as f32;
    let right = i16::from_le_bytes([frame[2], frame[3]]) as f32;
    (left + right) / 65_536.0
}

/// Which pulse estimator the `Tap` runs: the beat tracker instead of the tempo estimator (`false`
/// brings that one back).
const BEAT_TRACKER: bool = true;

/// The one estimator the `Tap` feeds; both answer with the same `Estimate` and `Gate`.
enum Pulse {
    Tempo(tempo::Tempo),
    Beat(beat::BeatTracker),
}

impl Pulse {
    fn new(beat: bool) -> Self {
        if beat {
            Self::Beat(beat::BeatTracker::new())
        } else {
            Self::Tempo(tempo::Tempo::new())
        }
    }

    fn push(&mut self, centre: u64, flux: f32, low: f32) -> Option<tempo::Estimate> {
        match self {
            Self::Tempo(t) => t.push(centre, flux, low),
            Self::Beat(b) => b.push(centre, flux, low),
        }
    }

    fn gate(&self) -> Option<tempo::Gate> {
        match self {
            Self::Tempo(t) => t.gate(),
            Self::Beat(b) => b.gate(),
        }
    }
}

/// The detector on the player's byte stream: S16LE stereo at 48 kHz in chunks, dated on the
/// stream's sample clock. The chunks are handed over in bursts, so a single hand-over says little
/// about when its audio is heard; the anchor of the clock is their mean, followed slowly.
pub struct Tap {
    detector: Detector,
    /// Mono samples fed so far.
    fed: u64,
    /// The sample clock: the instant of the first hand-over, and the smoothed offset in seconds of
    /// stream sample 0 from it. None until a chunk was fed.
    anchor: Option<(Instant, f64)>,
    /// Mono samples fed since the anchor was set anew.
    anchored: u64,
    tempo: Pulse,
    beat_tracker: bool,
    /// The newest estimate of the estimator that `take_pulse` has not handed out yet, with the stream
    /// sample of the hop it came with.
    pulse: Option<(u64, tempo::Estimate)>,
}

/// The music's pulse dated for the clients: `at` is when the hop it was estimated on is heard and
/// `beat_at` when the next beat is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimedPulse {
    pub at: Instant,
    pub beat_at: Instant,
    pub period_ms: u32,
    /// In thousandths (0 to 1000).
    pub confidence: u16,
    pub locked: bool,
}

impl Default for Tap {
    fn default() -> Self {
        Self::new()
    }
}

impl Tap {
    pub fn new() -> Self {
        Self::with_tracker(BEAT_TRACKER)
    }

    fn with_tracker(beat_tracker: bool) -> Self {
        Self {
            detector: Detector::new(),
            fed: 0,
            anchor: None,
            anchored: 0,
            tempo: Pulse::new(beat_tracker),
            beat_tracker,
            pulse: None,
        }
    }

    /// Feeds one chunk handed to the player at `now`, with the loudness the analyzer reports for
    /// it; returns the onsets that became certain, dated. A chunk below the loudness floor still
    /// feeds the detector and the sample clock (their history stays true) but reports nothing.
    pub fn feed(&mut self, pcm: &[u8], level: f32, now: Instant) -> Vec<Timed> {
        let mono: Vec<f32> = pcm.as_chunks::<4>().0.iter().map(mono_sample).collect();
        self.fed += mono.len() as u64;
        self.track(mono.len() as u64, now);
        let found = self.detector.push(&mono);
        for &(centre, flux, low) in &self.detector.last_flux {
            if let Some(estimate) = self.tempo.push(centre, flux, low) {
                self.pulse = Some((centre, estimate));
            }
        }
        if level < LEVEL_FLOOR {
            return Vec::new();
        }
        found
            .into_iter()
            .filter_map(|onset| {
                Some(Timed {
                    at: self.heard(onset.at)?,
                    strength: onset.strength,
                    band: onset.band,
                })
            })
            .collect()
    }

    /// Moves the anchor with a chunk of `frames` samples handed over at `now`.
    fn track(&mut self, frames: u64, now: Instant) {
        if frames == 0 {
            return;
        }
        let Some((base, anchor)) = self.anchor else {
            self.anchored = frames;
            self.anchor = Some((now, -(self.fed as f64 / 48_000.0)));
            return;
        };
        // Where this hand-over puts stream sample 0, seen from the first one.
        let since = now.saturating_duration_since(base).as_secs_f64();
        let offset = since - self.fed as f64 / 48_000.0;
        if (offset - anchor).abs() > ANCHOR_JUMP {
            self.anchored = frames;
            self.anchor = Some((base, offset));
            return;
        }
        // The mean of all hand-overs at first, of about the last `ANCHOR_SECS` after that.
        self.anchored += frames;
        let weight = frames as f64 / (self.anchored as f64).min(ANCHOR_SECS * 48_000.0);
        self.anchor = Some((base, anchor + (offset - anchor) * weight.min(1.0)));
    }

    /// When a stream sample is heard: its place on the sample clock plus the lead.
    fn heard(&self, sample: u64) -> Option<Instant> {
        let (base, offset) = self.anchor?;
        let secs = offset + sample as f64 / 48_000.0 + LEAD.as_secs_f64();
        if secs >= 0.0 {
            Some(base + Duration::from_secs_f64(secs))
        } else {
            Some(
                base.checked_sub(Duration::from_secs_f64(-secs))
                    .unwrap_or(base),
            )
        }
    }

    /// What the pulse's gate saw in the newest estimate (for the log).
    pub fn gate(&self) -> Option<tempo::Gate> {
        self.tempo.gate()
    }

    /// The newest pulse estimate since the last call, dated like the onsets, or none when the
    /// stream is below the loudness floor or the estimator has nothing new.
    pub fn take_pulse(&mut self, level: f32) -> Option<TimedPulse> {
        let (centre, estimate) = self.pulse.take()?;
        if level < LEVEL_FLOOR || estimate.next_beat == 0 {
            return None;
        }
        Some(TimedPulse {
            at: self.heard(centre)?,
            beat_at: self.heard(estimate.next_beat)?,
            period_ms: (estimate.period * 1000.0).round() as u32,
            confidence: thousandths_of(estimate.confidence),
            locked: estimate.locked,
        })
    }

    /// The stream restarts (a flush): nothing of the old audio carries over.
    pub fn reset(&mut self) {
        *self = Self::with_tracker(self.beat_tracker);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: usize = 48_000;

    fn run(samples: &[f32]) -> Vec<Onset> {
        let mut detector = Detector::new();
        let mut found = Vec::new();
        for chunk in samples.chunks(1000) {
            found.extend(detector.push(chunk));
        }
        found
    }

    /// A short decaying burst of noise at each given sample, over silence of `len` samples.
    fn clicks(len: usize, at: &[usize], amp: f32) -> Vec<f32> {
        let mut out = vec![0.0f32; len];
        let mut seed = 12345u32;
        for &start in at {
            for i in 0..64 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (seed >> 8) as f32 / 8_388_608.0 - 1.0;
                if let Some(s) = out.get_mut(start + i) {
                    *s = amp * noise * (1.0 - i as f32 / 64.0);
                }
            }
        }
        out
    }

    #[test]
    fn a_click_train_gives_one_onset_per_click_within_one_hop() {
        let at: Vec<usize> = (0..8).map(|k| RATE / 2 + k * RATE / 2).collect();
        let found = run(&clicks(RATE * 6, &at, 0.8));
        assert_eq!(found.len(), at.len(), "{found:?}");
        for (onset, &click) in found.iter().zip(&at) {
            let off = (onset.at as i64 - click as i64).abs();
            assert!(off <= HOP as i64 + 64, "off by {off} samples");
            assert!(onset.strength > 0.9, "{}", onset.strength);
        }
    }

    #[test]
    fn a_stream_that_starts_loud_gives_no_onset_from_its_first_windows() {
        let mut seed = 11u32;
        let noise: Vec<f32> = (0..RATE / 4)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                0.4 * ((seed >> 8) as f32 / 8_388_608.0 - 1.0)
            })
            .collect();
        assert!(run(&noise).is_empty(), "the history is still empty");
    }

    #[test]
    fn silence_gives_none() {
        assert!(run(&vec![0.0; RATE * 3]).is_empty());
    }

    #[test]
    fn a_steady_sine_gives_none_after_its_start() {
        for hz in [440.0, 60.0] {
            let sine: Vec<f32> = (0..RATE * 4)
                .map(|i| 0.5 * (2.0 * std::f32::consts::PI * hz * i as f32 / RATE as f32).sin())
                .collect();
            let late: Vec<_> = run(&sine).into_iter().filter(|o| o.at > 4_000).collect();
            assert!(late.is_empty(), "{hz} Hz: {late:?}");
        }
    }

    #[test]
    fn steady_noise_gives_none_once_the_history_has_filled() {
        let mut seed = 7u32;
        let noise: Vec<f32> = (0..RATE * 6)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                0.2 * ((seed >> 8) as f32 / 8_388_608.0 - 1.0)
            })
            .collect();
        let late: Vec<_> = run(&noise)
            .into_iter()
            .filter(|o| o.at > RATE as u64)
            .collect();
        assert!(late.len() <= 2, "steady noise fired {}", late.len());
    }

    #[test]
    fn a_dense_train_is_held_to_four_a_second() {
        // A click every 50 ms for 3 s.
        let at: Vec<usize> = (0..60).map(|k| RATE / 2 + k * 2_400).collect();
        let found = run(&clicks(RATE * 4, &at, 0.8));
        for pair in found.windows(2) {
            assert!(pair[1].at - pair[0].at >= REFRACTORY, "{pair:?}");
        }
        assert!(found.len() <= 14, "{}", found.len());
        assert!(!found.is_empty());
    }

    /// A tone of amplitude 0.8 falling linearly to 0 over `len` samples.
    fn decaying(hz: f32, len: usize) -> Vec<f32> {
        (0..len)
            .map(|i| {
                let env = 1.0 - i as f32 / len as f32;
                0.8 * env * (2.0 * std::f32::consts::PI * hz * i as f32 / RATE as f32).sin()
            })
            .collect()
    }

    /// Adds `sound` into `out` from sample `at` on.
    fn mix(out: &mut [f32], at: usize, sound: &[f32]) {
        for (i, v) in sound.iter().enumerate() {
            out[at + i] += v;
        }
    }

    fn kick() -> Vec<f32> {
        decaying(60.0, 4_000)
    }

    fn hat() -> Vec<f32> {
        decaying(8_000.0, 1_500)
    }

    /// The onsets of `band` within one hop (plus a click's length) of sample `at`.
    fn near(found: &[Onset], band: Band, at: usize) -> usize {
        found
            .iter()
            .filter(|o| o.band == band && (o.at as i64 - at as i64).abs() <= HOP as i64 + 64)
            .count()
    }

    #[test]
    fn a_kick_alone_is_one_low_onset() {
        let mut audio = vec![0.0f32; RATE * 2];
        mix(&mut audio, RATE / 2, &kick());
        let found = run(&audio);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].band, Band::Low);
    }

    #[test]
    fn a_kick_under_a_hat_is_still_low() {
        let mut audio = vec![0.0f32; RATE * 2];
        mix(&mut audio, RATE / 2, &kick());
        mix(&mut audio, RATE / 2, &hat());
        let found = run(&audio);
        assert_eq!(near(&found, Band::Low, RATE / 2), 1, "{found:?}");
        assert_eq!(near(&found, Band::High, RATE / 2), 1, "{found:?}");
    }

    #[test]
    fn a_hat_100_ms_after_a_kick_is_still_reported() {
        let mut audio = vec![0.0f32; RATE * 2];
        mix(&mut audio, RATE / 2, &kick());
        mix(&mut audio, RATE / 2 + 4_800, &hat());
        let found = run(&audio);
        assert_eq!(near(&found, Band::High, RATE / 2 + 4_800), 1, "{found:?}");
    }

    #[test]
    fn a_hat_or_a_click_alone_gives_no_low_onset() {
        let mut audio = vec![0.0f32; RATE * 2];
        mix(&mut audio, RATE / 2, &hat());
        let found = run(&audio);
        assert_eq!(found.first().map(|o| o.band), Some(Band::High), "{found:?}");
        let at: Vec<usize> = (0..8).map(|k| RATE / 2 + k * RATE / 2).collect();
        let found = run(&clicks(RATE * 6, &at, 0.8));
        assert!(found.iter().all(|o| o.band != Band::Low), "{found:?}");
    }

    #[test]
    fn low_onsets_and_the_others_each_keep_250_ms_apart() {
        // A kick and a hat every 50 ms for 3 s.
        let mut audio = vec![0.0f32; RATE * 4];
        for k in 0..60 {
            mix(&mut audio, RATE / 2 + k * 2_400, &decaying(60.0, 2_000));
            mix(&mut audio, RATE / 2 + k * 2_400, &decaying(8_000.0, 500));
        }
        let found = run(&audio);
        let low: Vec<u64> = found
            .iter()
            .filter(|o| o.band == Band::Low)
            .map(|o| o.at)
            .collect();
        let rest: Vec<u64> = found
            .iter()
            .filter(|o| o.band != Band::Low)
            .map(|o| o.at)
            .collect();
        assert!(!low.is_empty() && !rest.is_empty(), "{found:?}");
        for list in [low, rest] {
            for pair in list.windows(2) {
                assert!(pair[1] - pair[0] >= REFRACTORY, "{pair:?}");
            }
        }
    }

    #[test]
    fn the_chunking_of_the_input_does_not_change_the_result() {
        let at: Vec<usize> = (0..5).map(|k| RATE / 2 + k * RATE / 2).collect();
        let samples = clicks(RATE * 4, &at, 0.8);
        let whole = {
            let mut d = Detector::new();
            d.push(&samples)
        };
        assert_eq!(whole, run(&samples));
    }

    /// `cargo test --release onset::tests::cost -- --ignored --nocapture`: how many seconds of
    /// audio the detector gets through per second of one core.
    #[test]
    #[ignore]
    fn cost() {
        let mut seed = 3u32;
        let noise: Vec<f32> = (0..RATE * 60)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                0.3 * ((seed >> 8) as f32 / 8_388_608.0 - 1.0)
            })
            .collect();
        let started = std::time::Instant::now();
        let mut detector = Detector::new();
        for chunk in noise.chunks(4096) {
            detector.push(chunk);
        }
        let took = started.elapsed().as_secs_f32();
        println!(
            "60 s of audio in {took:.3} s: {:.2} % of one core",
            took / 60.0 * 100.0
        );
    }

    /// 1024 samples of a sine exactly on bin `k`.
    fn tone(k: usize) -> Vec<f32> {
        (0..WINDOW)
            .map(|i| (2.0 * std::f32::consts::PI * (k * i) as f32 / WINDOW as f32).sin())
            .collect()
    }

    #[test]
    fn the_spectrum_of_a_tone_peaks_on_its_bin_at_a_quarter_of_the_window() {
        for k in [3, 21, 100, 300] {
            let mut detector = Detector::new();
            detector.pending = tone(k);
            let magnitudes = detector.magnitudes();
            assert_eq!(magnitudes.len(), WINDOW / 2 + 1);
            // A sine of 1 through a Hann window of 1024 reads 256 on its own bin.
            assert!(
                (magnitudes[k] - 256.0).abs() < 2.0,
                "{k}: {}",
                magnitudes[k]
            );
            for (other, m) in magnitudes.iter().enumerate() {
                if other.abs_diff(k) > 2 {
                    assert!(*m < 2.0, "{k} leaks into {other}: {m}");
                }
            }
        }
    }

    #[test]
    fn the_flux_sums_the_rises_per_band_and_ignores_the_falls() {
        let mut detector = Detector::new();
        assert_eq!(detector.flux(&[1.0; 513]), [0.0; 3], "nothing before it");
        detector.previous = Some(vec![0.0; 513]);
        let mut now = vec![0.0; 513];
        now[2] = 1.0; // 94 Hz: low
        now[21] = 2.0; // 984 Hz: mid
        now[22] = 3.0; // 1031 Hz: mid
        now[100] = 4.0; // 4.7 kHz: high
        assert_eq!(detector.flux(&now), [1.0, 5.0, 4.0]);
        // Where it was louder before, the fall counts for nothing.
        detector.previous = Some(vec![9.0; 513]);
        assert_eq!(detector.flux(&now), [0.0; 3]);
    }

    /// A detector whose last windows are `totals` (the middle band carries all of each).
    fn with_fluxes(totals: &[f32]) -> Detector {
        let mut detector = Detector::new();
        detector.fluxes = totals
            .iter()
            .enumerate()
            .map(|(i, total)| (100_000 + 512 * i as u64, *total, [0.0, *total, 0.0]))
            .collect();
        detector
    }

    /// `lead` quiet windows of 1.0 followed by `rest`.
    fn after_quiet(lead: usize, rest: &[f32]) -> Vec<f32> {
        let mut totals = vec![1.0; lead];
        totals.extend_from_slice(rest);
        totals
    }

    #[test]
    fn a_peak_needs_some_history_and_to_stand_above_both_neighbours() {
        // Ten windows are the least that mean anything.
        assert!(with_fluxes(&after_quiet(6, &[1.0, 100.0, 1.0]))
            .pick()
            .is_none());
        assert!(with_fluxes(&after_quiet(7, &[1.0, 100.0, 1.0]))
            .pick()
            .is_some());
        let enough = |tail: [f32; 3]| with_fluxes(&after_quiet(7, &tail)).pick().is_some();
        assert!(!enough([1.0, 100.0, 100.0]), "not above the next");
        assert!(!enough([100.0, 100.0, 1.0]), "not above the one before");
        assert!(!enough([1.0, 1.0, 100.0]), "rising still");
    }

    #[test]
    fn the_threshold_is_the_median_of_the_history_times_1_5_plus_the_floor() {
        // The history is five 10s and five 40s with the median 40, so the threshold is 62; the
        // peak's neighbours are 40 before and 10 after.
        let history = [10.0, 10.0, 10.0, 10.0, 10.0, 40.0, 40.0, 40.0, 40.0, 40.0];
        let mut weak = history.to_vec();
        weak.extend([50.0, 10.0]);
        assert!(with_fluxes(&weak).pick().is_none(), "50 is under 62");
        let mut strong = history.to_vec();
        strong.extend([93.0, 10.0]);
        let onset = with_fluxes(&strong).pick().expect("93 is over 62");
        assert_eq!(onset.at, 100_000 + 512 * 10);
        assert!((onset.strength - 0.5).abs() < 1e-4, "{}", onset.strength);
        let mut huge = history.to_vec();
        huge.extend([5_000.0, 10.0]);
        assert_eq!(with_fluxes(&huge).pick().unwrap().strength, 1.0);
    }

    #[test]
    fn the_refractory_period_is_over_exactly_after_12_000_samples() {
        let totals = after_quiet(10, &[100.0, 1.0]);
        let centre = 100_000 + 512 * 10;
        let mut inside = with_fluxes(&totals);
        inside.last_fired = Some(centre - REFRACTORY + 1);
        assert!(inside.pick().is_none());
        let mut over = with_fluxes(&totals);
        over.last_fired = Some(centre - REFRACTORY);
        assert!(over.pick().is_some());
    }

    #[test]
    fn the_total_picker_reports_mid_or_high_and_leaves_low_to_its_own() {
        let at = |bands: [f32; 3]| {
            let mut detector = with_fluxes(&after_quiet(10, &[100.0, 1.0]));
            detector.fluxes[10].2 = bands;
            detector.pick().map(|o| o.band)
        };
        assert_eq!(at([10.0, 5.0, 1.0]), None);
        assert_eq!(at([5.0, 5.0, 5.0]), None, "a tie goes to the low picker");
        assert_eq!(at([5.0, 10.0, 1.0]), Some(Band::Mid));
        assert_eq!(at([1.0, 5.0, 10.0]), Some(Band::High));
        assert_eq!(at([5.0, 1.0, 10.0]), Some(Band::High));
        assert_eq!(
            at([1.0, 5.0, 5.0]),
            Some(Band::Mid),
            "a tie goes to the lower"
        );
    }

    #[test]
    fn a_dropped_low_onset_does_not_hold_back_the_next() {
        let mut detector = with_fluxes(&after_quiet(10, &[100.0, 1.0]));
        detector.fluxes[10].2 = [100.0, 0.0, 0.0];
        assert!(detector.pick().is_none());
        assert_eq!(detector.last_fired, None);
    }

    /// A detector whose last windows have `lows` in the low band and nothing elsewhere.
    fn with_lows(lows: &[f32]) -> Detector {
        let mut detector = Detector::new();
        detector.fluxes = lows
            .iter()
            .enumerate()
            .map(|(i, low)| (100_000 + 512 * i as u64, *low, [*low, 0.0, 0.0]))
            .collect();
        detector
    }

    #[test]
    fn the_low_threshold_is_its_own_median_times_8_plus_16() {
        // Ten windows of 1.0: the threshold is 24.
        let strength = |peak: f32| with_lows(&after_quiet(10, &[peak, 1.0])).pick_low();
        assert!(strength(24.0).is_none());
        let onset = strength(36.0).expect("36 is over 24");
        assert_eq!((onset.at, onset.band), (100_000 + 512 * 10, Band::Low));
        assert!((onset.strength - 0.5).abs() < 1e-4, "{}", onset.strength);
        assert_eq!(strength(48.0).unwrap().strength, 1.0);
    }

    #[test]
    fn the_low_threshold_takes_the_median_of_the_whole_history() {
        // Five 1s and five 10s: the median is 10 and the threshold 96. The first half alone would
        // give a median of 1 and a threshold of 24.
        let mut lows = vec![1.0; 5];
        lows.extend([10.0; 5]);
        lows.extend([50.0, 1.0]);
        assert!(with_lows(&lows).pick_low().is_none(), "50 is under 96");
        lows[10] = 120.0;
        assert!(with_lows(&lows).pick_low().is_some(), "120 is over 96");
    }

    #[test]
    fn the_low_picker_needs_some_history_and_a_peak() {
        let low = |lows: &[f32]| with_lows(lows).pick_low().is_some();
        assert!(!low(&after_quiet(6, &[1.0, 100.0, 1.0])));
        assert!(low(&after_quiet(7, &[1.0, 100.0, 1.0])));
        assert!(
            !low(&after_quiet(7, &[1.0, 100.0, 100.0])),
            "not above the next"
        );
        assert!(
            !low(&after_quiet(7, &[100.0, 100.0, 1.0])),
            "not above the one before"
        );
    }

    #[test]
    fn the_low_refractory_period_is_its_own() {
        let centre = 100_000 + 512 * 10;
        let mut detector = with_lows(&after_quiet(10, &[100.0, 1.0]));
        detector.last_fired = Some(centre - 1);
        assert!(
            detector.pick_low().is_some(),
            "the other picker's period does not count"
        );
        let mut inside = with_lows(&after_quiet(10, &[100.0, 1.0]));
        inside.last_low = Some(centre - REFRACTORY + 1);
        assert!(inside.pick_low().is_none());
        let mut over = with_lows(&after_quiet(10, &[100.0, 1.0]));
        over.last_low = Some(centre - REFRACTORY);
        assert!(over.pick_low().is_some());
    }

    #[test]
    fn only_the_last_50_windows_are_kept() {
        let mut detector = Detector::new();
        detector.push(&vec![0.1; WINDOW + HOP * 200]);
        assert_eq!(detector.fluxes.len(), HISTORY + 3);
    }

    /// Dates the detector's onsets of a recorded click track against the clicks themselves (the
    /// samples above half the peak, at least 0.25 s apart). `TAKT_CLICK_PCM` is the recording's
    /// `pcm.raw` (48 kHz S16LE stereo), `TAKT_CLICK_FROM` and `TAKT_CLICK_SECS` pick the part of
    /// it that is the click track (seconds). Prints the median and spread of the detector's date
    /// minus the click's, which is what a lead for the sink's `at` would have to take out.
    #[test]
    #[ignore]
    fn click_track_dating() {
        let path = std::env::var("TAKT_CLICK_PCM").expect("TAKT_CLICK_PCM");
        let from: usize = std::env::var("TAKT_CLICK_FROM").unwrap().parse().unwrap();
        let secs: usize = std::env::var("TAKT_CLICK_SECS").unwrap().parse().unwrap();
        let raw = std::fs::read(path).unwrap();
        let bytes = &raw[from * RATE * 4..((from + secs) * RATE * 4).min(raw.len())];
        let mono: Vec<f32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|f| {
                (i16::from_le_bytes([f[0], f[1]]) as f32 + i16::from_le_bytes([f[2], f[3]]) as f32)
                    / 65_536.0
            })
            .collect();
        let peak = mono.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        let mut clicks: Vec<u64> = Vec::new();
        for (i, s) in mono.iter().enumerate() {
            if s.abs() > 0.5 * peak
                && clicks
                    .last()
                    .is_none_or(|&c| i as u64 - c >= RATE as u64 / 4)
            {
                clicks.push(i as u64);
            }
        }
        let mut detector = Detector::new();
        let found: Vec<Onset> = mono.chunks(4096).flat_map(|c| detector.push(c)).collect();
        let mut diffs: Vec<f32> = clicks
            .iter()
            .filter_map(|&c| {
                found
                    .iter()
                    .map(|o| (o.at as f32 - c as f32) / RATE as f32 * 1000.0)
                    .filter(|d| d.abs() < 120.0)
                    .min_by(|a, b| a.abs().total_cmp(&b.abs()))
            })
            .collect();
        diffs.sort_by(f32::total_cmp);
        let at = |q: f32| diffs[((diffs.len() - 1) as f32 * q) as usize];
        println!(
            "{} clicks, {} onsets, {} matched: detector minus click, ms: p10 {:.1} median {:.1} p90 {:.1}",
            clicks.len(),
            found.len(),
            diffs.len(),
            at(0.1),
            at(0.5),
            at(0.9)
        );
    }

    /// Prints every onset of a whole recording (`TAKT_DUMP_PCM`, 48 kHz S16LE stereo) as
    /// `<sample> <strength> <band>` lines, for `scripts/viz/tempo.js`.
    #[test]
    #[ignore]
    fn dump_onsets() {
        let raw = std::fs::read(std::env::var("TAKT_DUMP_PCM").expect("TAKT_DUMP_PCM")).unwrap();
        let mono: Vec<f32> = raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|f| {
                (i16::from_le_bytes([f[0], f[1]]) as f32 + i16::from_le_bytes([f[2], f[3]]) as f32)
                    / 65_536.0
            })
            .collect();
        let refractory: u64 = std::env::var("TAKT_DUMP_REFRACTORY")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(REFRACTORY);
        let mut detector = Detector::new().with_refractory(refractory);
        let flux = std::env::var("TAKT_DUMP_FLUX").is_ok();
        let mut tempo = tempo::Tempo::new();
        let mut spent = std::time::Duration::ZERO;
        // One hop at a time, so that each push adds at most one flux value.
        for chunk in mono.chunks(if flux { HOP } else { 4_800 }) {
            let seen = detector.fluxes.last().map(|f| f.0);
            for o in detector.push(chunk) {
                println!("ONSET {} {:.3} {}", o.at, o.strength, o.band.name());
            }
            if std::env::var("TAKT_DUMP_PULSE").is_ok() {
                for &(centre, flux, low) in &detector.last_flux {
                    let began = std::time::Instant::now();
                    let estimate = tempo.push(centre, flux, low);
                    spent += began.elapsed();
                    if let Some(e) = estimate {
                        println!(
                            "PULSE {centre} {} {:.4} {:.3} {} {} {}",
                            e.next_beat,
                            e.period,
                            e.confidence,
                            e.locked,
                            tempo.gate().is_some_and(|g| g.offbeat),
                            tempo.gate().map_or(String::new(), |g| format!(
                                "{:.2},{:.2},{:.2},{:.0}",
                                g.ratio, g.contrast, g.dominance, g.jitter_ms
                            ))
                        );
                    }
                }
            }
            if let Some((at, _, bands)) = detector.fluxes.last().filter(|f| Some(f.0) != seen) {
                if flux {
                    println!("FLUX {at} {:.3} {:.3} {:.3}", bands[0], bands[1], bands[2]);
                }
            }
        }
        if std::env::var("TAKT_DUMP_PULSE").is_ok() {
            println!(
                "TIMING {:.3} {:.1}",
                spent.as_secs_f64() * 1000.0,
                mono.len() as f64 / RATE as f64
            );
        }
    }

    /// Replays the pulse estimator per excerpt, each with a fresh `Detector` and a fresh tracker.
    /// `TAKT_DUMP_PCM` is a 48 kHz S16LE stereo file, `TAKT_DUMP_JOBS` a JSON file
    /// `[{"startByte":u64,"bytes":u64}]` (the excerpts of it) and `TAKT_DUMP_TRACKER` the estimator
    /// (`tempo` or `beat`). Prints `PULSE <centre> <next beat> <period> <confidence> <locked> <gate>` lines
    /// with both sample positions absolute in the file (as `dump_onsets` does, so the scorers read
    /// them) and a closing `TIMING <ms in the tracker> <seconds of audio>` line. Instead of a
    /// file, `TAKT_DUMP_NOISE=white|pink` with `TAKT_DUMP_NOISE_SECS` (default 300) replays
    /// generated noise as one job.
    #[test]
    #[ignore]
    fn dump_beats() {
        let which = std::env::var("TAKT_DUMP_TRACKER").unwrap_or_else(|_| "tempo".into());
        let fresh = || match which.as_str() {
            "tempo" => Pulse::new(false),
            "beat" => Pulse::new(true),
            other => panic!("TAKT_DUMP_TRACKER: unknown tracker {other}"),
        };
        // (first sample of the job in the file, the job's mono samples)
        // Loaded one at a time: the whole train set held in memory cost 2.6 GB a process.
        let jobs: Box<dyn Iterator<Item = (u64, Vec<f32>)>> = if let Ok(kind) =
            std::env::var("TAKT_DUMP_NOISE")
        {
            let secs: usize = std::env::var("TAKT_DUMP_NOISE_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(300);
            let mut seed = 99u32;
            let mut white = || {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as f32 / 8_388_608.0 - 1.0
            };
            // Pink noise: white through three one-pole low-passes of different corners, summed
            // (a rough 1/f over the band, enough for a noise check).
            let mut poles = [0.0f32; 3];
            let mut samples = Vec::with_capacity(secs * RATE);
            for _ in 0..secs * RATE {
                let w = white();
                samples.push(match kind.as_str() {
                    "white" => 0.2 * w,
                    "pink" => {
                        poles[0] = 0.99765 * poles[0] + w * 0.099_046;
                        poles[1] = 0.963 * poles[1] + w * 0.296_516_4;
                        poles[2] = 0.57 * poles[2] + w * 1.052_691_3;
                        0.05 * (poles[0] + poles[1] + poles[2] + w * 0.184)
                    }
                    other => panic!("TAKT_DUMP_NOISE: white or pink, not {other}"),
                });
            }
            Box::new(std::iter::once((0, samples)))
        } else {
            use std::io::{Read, Seek, SeekFrom};
            let mut file =
                std::fs::File::open(std::env::var("TAKT_DUMP_PCM").expect("TAKT_DUMP_PCM"))
                    .unwrap();
            let list =
                std::fs::read_to_string(std::env::var("TAKT_DUMP_JOBS").expect("TAKT_DUMP_JOBS"))
                    .unwrap();
            let list: serde_json::Value = serde_json::from_str(&list).unwrap();
            Box::new(
                list.as_array()
                    .unwrap()
                    .clone()
                    .into_iter()
                    .map(move |job| {
                        let start = job["startByte"].as_u64().unwrap();
                        let bytes = job["bytes"].as_u64().unwrap();
                        let mut raw = vec![0u8; bytes as usize];
                        file.seek(SeekFrom::Start(start)).unwrap();
                        file.read_exact(&mut raw).unwrap();
                        let mono = raw.as_chunks::<4>().0.iter().map(mono_sample).collect();
                        (start / 4, mono)
                    }),
            )
        };
        let mut spent = std::time::Duration::ZERO;
        let mut audio = 0usize;
        for (first, mono) in jobs {
            audio += mono.len();
            let mut detector = Detector::new();
            let mut tracker = fresh();
            for chunk in mono.chunks(4_800) {
                detector.push(chunk);
                for &(centre, flux, low) in &detector.last_flux {
                    let began = std::time::Instant::now();
                    let estimate = tracker.push(centre, flux, low);
                    spent += began.elapsed();
                    if let Some(e) = estimate {
                        // An unset beat stays 0, not the job's offset.
                        let next = if e.next_beat == 0 {
                            0
                        } else {
                            e.next_beat + first
                        };
                        println!(
                            "PULSE {} {next} {:.4} {:.3} {} {}",
                            centre + first,
                            e.period,
                            e.confidence,
                            e.locked,
                            tracker.gate().map_or(String::new(), |g| format!(
                                "{:.2},{:.2},{:.2},{:.0}",
                                g.ratio, g.contrast, g.dominance, g.jitter_ms
                            ))
                        );
                    }
                }
            }
        }
        println!(
            "TIMING {:.3} {:.1}",
            spent.as_secs_f64() * 1000.0,
            audio as f64 / RATE as f64
        );
    }

    fn stereo(mono: &[f32]) -> Vec<u8> {
        mono.iter()
            .flat_map(|s| {
                let v = (s * 32_767.0) as i16;
                [v.to_le_bytes(), v.to_le_bytes()].concat()
            })
            .collect()
    }

    #[test]
    fn on_a_steady_stream_a_click_is_dated_by_its_hand_over_plus_the_lead() {
        let click_at = RATE; // one second into the stream
        let samples = clicks(RATE * 3, &[click_at], 0.8);
        let start = Instant::now();
        let mut tap = Tap::new();
        let mut found = Vec::new();
        // 100 ms chunks, handed over as the stream's own clock runs.
        for (i, chunk) in samples.chunks(4_800).enumerate() {
            let now = start + Duration::from_millis(100 * (i as u64 + 1));
            found.extend(tap.feed(&stereo(chunk), 0.5, now));
        }
        assert_eq!(found.len(), 1, "{found:?}");
        let heard = found[0].at.duration_since(start).as_secs_f32();
        // The click is 1 s into the audio, which is handed over by 1.1 s and heard LEAD later,
        // less what remains of its chunk: the stream's own time plus the lead, within a hop.
        let expected = 1.0 + 0.1 + LEAD.as_secs_f32() - 0.1;
        assert!((heard - expected).abs() < 0.03, "{heard} vs {expected}");
    }

    #[test]
    fn below_the_loudness_floor_nothing_is_reported_and_above_it_it_is() {
        let samples = clicks(RATE * 2, &[RATE], 0.8);
        let run = |level: f32| {
            let mut tap = Tap::new();
            let now = Instant::now();
            samples
                .chunks(4_800)
                .flat_map(|c| tap.feed(&stereo(c), level, now))
                .count()
        };
        assert_eq!(run(0.05), 0);
        assert_eq!(run(0.5), 1);
        assert_eq!(run(LEVEL_FLOOR), 1, "the floor itself still counts");
    }

    #[test]
    fn a_frame_is_the_mean_of_its_two_channels_on_the_scale_of_one() {
        let frame = |l: i16, r: i16| [l.to_le_bytes(), r.to_le_bytes()].concat();
        let mono = |l: i16, r: i16| mono_sample(frame(l, r).as_slice().try_into().unwrap());
        assert_eq!(mono(16_384, 16_384), 0.5);
        assert_eq!(mono(16_384, -16_384), 0.0, "opposite channels cancel");
        assert_eq!(mono(-32_768, 0), -0.5);
        assert_eq!(mono(32_767, 32_767), 65_534.0 / 65_536.0);
    }

    /// A 120 BPM click track (a click every 0.5 s from 0.3 s) through the tap in 100 ms chunks.
    fn click_pulses(secs: usize, level: f32) -> (Instant, Vec<TimedPulse>) {
        let at: Vec<usize> = (0..secs * 2).map(|k| 14_400 + k * RATE / 2).collect();
        let samples = clicks(RATE * secs, &at, 0.8);
        let start = Instant::now();
        let mut tap = Tap::new();
        let mut out = Vec::new();
        for (i, chunk) in samples.chunks(4_800).enumerate() {
            let now = start + Duration::from_millis(100 * (i as u64 + 1));
            tap.feed(&stereo(chunk), level, now);
            out.extend(tap.take_pulse(level));
        }
        (start, out)
    }

    #[test]
    fn a_tap_hands_on_the_gate_of_its_pulse_estimate() {
        let at: Vec<usize> = (0..40).map(|k| 14_400 + k * RATE / 2).collect();
        let samples = clicks(RATE * 20, &at, 0.8);
        let start = Instant::now();
        let mut tap = Tap::new();
        assert!(tap.gate().is_none(), "nothing heard, nothing gated");
        for (i, chunk) in samples.chunks(4_800).enumerate() {
            tap.feed(
                &stereo(chunk),
                0.5,
                start + Duration::from_millis(100 * (i as u64 + 1)),
            );
        }
        assert!(tap.gate().is_some(), "twenty seconds of clicks give a gate");
    }

    #[test]
    fn a_click_track_gives_a_locked_pulse_dated_to_the_clicks_heard() {
        let (start, pulses) = click_pulses(30, 0.5);
        assert!(pulses.len() > 50, "{}", pulses.len());
        let last = pulses.last().unwrap();
        assert!(last.locked && last.confidence > 800, "{last:?}");
        assert!((last.period_ms as i32 - 500).abs() < 15, "{last:?}");
        // A click at 0.3 s + k * 0.5 s of the audio is heard LEAD later than it was handed over
        // (the chunk's own end is its hand-over time); the predicted beat must sit on one.
        let heard = last.beat_at.duration_since(start).as_secs_f32() - LEAD.as_secs_f32();
        let off = (heard - 0.3).rem_euclid(0.5);
        let off = if off > 0.25 { off - 0.5 } else { off };
        assert!(off.abs() < 0.06, "off by {off} s");
        assert!(last.at > start, "dated into the heard stream");
    }

    #[test]
    fn the_floor_itself_still_gives_a_pulse() {
        let (_, pulses) = click_pulses(15, LEVEL_FLOOR);
        assert!(!pulses.is_empty());
    }

    #[test]
    fn thousandths_are_rounded_and_held_between_0_and_1() {
        assert_eq!(thousandths_of(0.0), 0);
        assert_eq!(thousandths_of(0.5), 500);
        assert_eq!(thousandths_of(0.1234), 123);
        assert_eq!(thousandths_of(0.1236), 124);
        assert_eq!(thousandths_of(1.0), 1000);
        assert_eq!(thousandths_of(7.0), 1000);
        assert_eq!(thousandths_of(-3.0), 0);
    }

    #[test]
    fn a_quiet_stream_gives_no_pulse() {
        let (_, pulses) = click_pulses(15, 0.05);
        assert!(pulses.is_empty());
    }

    #[test]
    fn the_tap_runs_the_beat_tracker_by_default() {
        assert!(matches!(Tap::new().tempo, Pulse::Beat(_)));
    }

    #[test]
    fn a_tap_can_still_run_the_tempo_estimator_and_keeps_it_over_a_reset() {
        let mut tap = Tap::with_tracker(false);
        assert!(matches!(tap.tempo, Pulse::Tempo(_)));
        tap.reset();
        assert!(matches!(tap.tempo, Pulse::Tempo(_)));
    }

    #[test]
    fn a_tap_with_the_beat_tracker_gives_a_locked_pulse_of_the_same_format() {
        let at: Vec<usize> = (0..30).map(|k| 14_400 + k * RATE / 2).collect();
        let samples = clicks(RATE * 15, &at, 0.8);
        let start = Instant::now();
        let mut tap = Tap::with_tracker(true);
        assert!(matches!(tap.tempo, Pulse::Beat(_)));
        let mut out = Vec::new();
        for (i, chunk) in samples.chunks(4_800).enumerate() {
            let now = start + Duration::from_millis(100 * (i as u64 + 1));
            tap.feed(&stereo(chunk), 0.5, now);
            out.extend(tap.take_pulse(0.5));
        }
        let last = out.last().expect("a pulse");
        assert!(last.locked);
        assert!(last.period_ms.abs_diff(500) <= 15, "{}", last.period_ms);
        assert!(last.beat_at > last.at && last.confidence <= 1000);
        tap.reset();
        assert!(matches!(tap.tempo, Pulse::Beat(_)));
    }

    #[test]
    fn a_reset_forgets_the_pulse_too() {
        let (_, pulses) = click_pulses(15, 0.5);
        assert!(!pulses.is_empty());
        let mut tap = Tap::new();
        tap.feed(&stereo(&vec![0.3; 3_000]), 0.5, Instant::now());
        tap.reset();
        assert!(tap.take_pulse(0.5).is_none());
    }

    #[test]
    fn a_reset_forgets_the_old_stream() {
        let mut tap = Tap::new();
        tap.feed(&stereo(&vec![0.3; 3_000]), 0.5, Instant::now());
        tap.reset();
        assert_eq!(tap.fed, 0);
        assert!(tap.anchor.is_none());
    }

    #[test]
    fn a_pulse_is_dated_on_the_sample_clock_plus_the_lead() {
        let now = Instant::now();
        let mut tap = Tap::new();
        // One second of audio is fed and its end was handed over at `now`.
        tap.fed = 48_000;
        tap.anchor = Some((now, -1.0));
        tap.pulse = Some((
            24_000,
            tempo::Estimate {
                period: 0.4567,
                next_beat: 72_000,
                confidence: 0.25,
                locked: true,
            },
        ));
        let pulse = tap.take_pulse(0.5).unwrap();
        // The estimate's newest hop is half a second older than the end of the audio fed, the beat half
        // a second ahead of it; everything is heard LEAD later.
        assert_eq!(pulse.at, now + LEAD - Duration::from_millis(500));
        assert_eq!(pulse.beat_at, now + LEAD + Duration::from_millis(500));
        assert_eq!(
            (pulse.period_ms, pulse.confidence, pulse.locked),
            (457, 250, true)
        );
    }

    /// Clicks every 47 hops from sample 48 128, so that the detector's own error is the same for
    /// each of them.
    const EVERY: usize = 47 * HOP;
    const FIRST: usize = 48_128;

    fn spaced_clicks(secs: usize) -> Vec<f32> {
        let at: Vec<usize> = (FIRST..RATE * secs).step_by(EVERY).collect();
        clicks(RATE * secs, &at, 0.8)
    }

    /// An onset's date less the stream time of the click it belongs to, in seconds from `start`.
    fn off_its_click(start: Instant, onset: &Timed) -> f64 {
        let heard = onset.at.duration_since(start).as_secs_f64();
        let click = |k: f64| (FIRST as f64 + k * EVERY as f64) / RATE as f64;
        let k = ((heard - 0.6 - click(0.0)) / (EVERY as f64 / RATE as f64)).round();
        heard - click(k)
    }

    /// Feeds `samples` in chunks of `frames`, chunk `i` handed over at `at(i)`.
    fn fed_at(samples: &[f32], frames: usize, at: impl Fn(usize) -> Instant) -> Vec<Timed> {
        let mut tap = Tap::new();
        samples
            .chunks(frames)
            .enumerate()
            .flat_map(|(i, chunk)| tap.feed(&stereo(chunk), 0.5, at(i)))
            .collect()
    }

    #[test]
    fn bursts_of_hand_overs_do_not_move_an_onsets_date() {
        // As measured on the host: 4608 frames arrive every 96 ms and are handed over at once as
        // writes of 2048, 2048 and 512 frames.
        let samples = spaced_clicks(20);
        let start = Instant::now();
        let mut tap = Tap::new();
        let mut found = Vec::new();
        for (i, arrived) in samples.chunks(4_608).enumerate() {
            let now = start + Duration::from_millis(96 * (i as u64 + 1));
            for write in arrived.chunks(2_048) {
                found.extend(tap.feed(&stereo(write), 0.5, now));
            }
        }
        assert!(found.len() >= 35, "{}", found.len());
        let off: Vec<f64> = found.iter().map(|o| off_its_click(start, o)).collect();
        let spread = off.iter().fold(f64::MIN, |m, &d| m.max(d))
            - off.iter().fold(f64::MAX, |m, &d| m.min(d));
        assert!(spread < 0.0107, "spread {spread}");
    }

    #[test]
    fn the_anchor_follows_a_clock_that_drifts() {
        // Two minutes of 100 ms chunks handed over every 100.1 ms: the player runs 1000 ppm slow.
        let samples = spaced_clicks(120);
        let start = Instant::now();
        let found = fed_at(&samples, 4_800, |i| {
            start + Duration::from_micros(100_100 * (i as u64 + 1))
        });
        let last = found.last().unwrap();
        // By then the hand-overs are 0.12 s late; on a steady stream a click is off by the lead.
        let late = off_its_click(start, last) - LEAD.as_secs_f64();
        assert!((late - 0.12).abs() < 0.02, "{late}");
    }

    #[test]
    fn a_hand_over_far_off_the_anchor_sets_it_anew() {
        // Five seconds steady, then every hand-over 400 ms later: the player ran dry in between.
        let samples = clicks(RATE * 8, &[RATE * 6], 0.8);
        let start = Instant::now();
        let found = fed_at(&samples, 4_800, |i| {
            start + Duration::from_millis(100 * (i as u64 + 1) + if i >= 50 { 400 } else { 0 })
        });
        assert_eq!(found.len(), 1, "{found:?}");
        let heard = found[0].at.duration_since(start).as_secs_f64();
        assert!(
            (heard - (6.0 + 0.4 + LEAD.as_secs_f64())).abs() < 0.03,
            "{heard}"
        );
    }

    #[test]
    fn one_late_hand_over_hardly_moves_the_anchor() {
        // As measured on the host: a single write that hung, by less than the jump.
        let samples = clicks(RATE * 8, &[RATE * 6], 0.8);
        let start = Instant::now();
        let found = fed_at(&samples, 4_800, |i| {
            start + Duration::from_millis(100 * (i as u64 + 1) + if i == 59 { 150 } else { 0 })
        });
        assert_eq!(found.len(), 1, "{found:?}");
        let heard = found[0].at.duration_since(start).as_secs_f64();
        assert!(
            (heard - (6.0 + LEAD.as_secs_f64())).abs() < 0.015,
            "{heard}"
        );
    }

    #[test]
    fn a_chunk_without_a_whole_frame_leaves_the_anchor_alone() {
        let now = Instant::now();
        let mut tap = Tap::new();
        tap.feed(&stereo(&vec![0.3; 4_800]), 0.5, now);
        let anchor = tap.anchor;
        assert!(anchor.is_some());
        let later = now + Duration::from_secs(3_600);
        tap.feed(&[], 0.5, later);
        tap.feed(&[0, 0, 0], 0.5, later);
        assert_eq!(tap.anchor, anchor);
    }

    #[test]
    fn no_pulse_before_the_first_chunk() {
        let mut tap = Tap::new();
        tap.pulse = Some((
            24_000,
            tempo::Estimate {
                period: 0.5,
                next_beat: 72_000,
                confidence: 0.5,
                locked: true,
            },
        ));
        assert!(tap.take_pulse(0.5).is_none());
    }

    /// Steady 100 ms chunks for `secs`, then one more handed over `late` seconds late: how far that
    /// one moved the anchor, in seconds.
    fn moved_by_a_late_hand_over(secs: u64, late: f64) -> f64 {
        let start = Instant::now();
        let chunk = stereo(&vec![0.0; 4_800]);
        let mut tap = Tap::new();
        for i in 0..secs * 10 {
            tap.feed(&chunk, 0.5, start + Duration::from_millis(100 * i));
        }
        let before = tap.anchor.unwrap().1;
        let on_time = Duration::from_millis(100 * secs * 10);
        tap.feed(&chunk, 0.5, start + on_time + Duration::from_secs_f64(late));
        tap.anchor.unwrap().1 - before
    }

    #[test]
    fn a_late_hand_over_moves_the_anchor_by_its_share_of_at_most_ten_seconds() {
        // After 6 s the anchor is the mean of 61 chunks: one that is 150 ms late moves it by 150 / 61.
        let early = moved_by_a_late_hand_over(6, 0.15);
        assert!((early - 0.15 / 61.0).abs() < 1e-6, "{early}");
        // After 20 s it is the mean of about the last 10 s, 100 chunks: 150 / 100.
        let settled = moved_by_a_late_hand_over(20, 0.15);
        assert!((settled - 0.0015).abs() < 1e-6, "{settled}");
    }

    #[test]
    fn a_hand_over_exactly_the_jump_off_the_anchor_is_still_followed() {
        // 0.25 s of audio handed over at `start`, the next 0.25 s after 0.45 s: 0.2 s late, which in
        // floating point is exactly the jump (0.45 - 0.5 + 0.25).
        let start = Instant::now();
        let chunk = stereo(&vec![0.0; 12_000]);
        let mut tap = Tap::new();
        tap.feed(&chunk, 0.5, start);
        tap.feed(&chunk, 0.5, start + Duration::from_millis(450));
        // The mean of the two, not the second alone.
        let anchor = tap.anchor.unwrap().1;
        assert!((anchor - (-0.25 + 0.1)).abs() < 1e-9, "{anchor}");
    }

    #[test]
    fn a_sample_heard_before_the_first_hand_over_is_dated_before_it() {
        let base = Instant::now() + Duration::from_secs(60);
        let mut tap = Tap::new();
        // Ten seconds of audio were fed by the first hand-over.
        tap.anchor = Some((base, -10.0));
        // Sample 48 000 is 9 s older than that and heard LEAD later.
        assert_eq!(
            tap.heard(48_000),
            Some(base - Duration::from_secs(9) + LEAD)
        );
        assert_eq!(tap.heard(480_000), Some(base + LEAD));
    }
}
