//! The calibration of the visualizer values to one look across servers (spec 7.4b): the stream's
//! loudness range is learnt slowly, never per track; the quiet rule; a slow gain per spectrum
//! band; and the dance's energy from the calibrated loudness. Pure numbers.

use crate::react::BANDS;

/// Where the loudness range starts (measured p5 and p95 over recordings of the 2.10 release candidate) and how fast it follows.
const LO_START: f32 = 0.46;
const HI_START: f32 = 0.80;
const RATE: f32 = 0.02;
const MIN_SPAN: f32 = 0.15;
/// Below this a frame is silence: it says nothing about the range.
const SILENCE: f32 = 0.08;
/// The share of frames the bounds converge on below `lo` and above `hi`.
const TAIL: f32 = 0.05;

/// The stream's loudness range: `lo` and `hi` follow the 5th and 95th percentile of what is heard.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loudness {
    lo: f32,
    hi: f32,
}

impl Loudness {
    pub fn new() -> Self {
        Self {
            lo: LO_START,
            hi: HI_START,
        }
    }

    /// Back to the start, as on a reconnect. A track change does not call it.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn bounds(&self) -> (f32, f32) {
        (self.lo, self.hi)
    }

    /// Takes a frame `x` (0 to 1) that lasted `dt` seconds and returns the calibrated loudness.
    pub fn step(&mut self, x: f32, dt: f32) -> f32 {
        if x >= SILENCE {
            let below = if x < self.lo { 1.0 } else { 0.0 };
            let above = if x > self.hi { 1.0 } else { 0.0 };
            self.lo += RATE * dt * (TAIL - below);
            self.lo = self.lo.min(self.hi - MIN_SPAN);
            self.hi += RATE * dt * (above - TAIL);
            self.hi = self.hi.max(self.lo + MIN_SPAN);
        }
        self.level(x)
    }

    /// `x` placed in the range, 0 to 1.
    pub fn level(&self, x: f32) -> f32 {
        ((x - self.lo) / (self.hi - self.lo)).clamp(0.0, 1.0)
    }
}

impl Default for Loudness {
    fn default() -> Self {
        Self::new()
    }
}

/// How far below `lo` (as a share of the range) a loudness counts as quiet.
const QUIET_BELOW: f32 = 0.25;
/// How long the music must stay below the limit before it counts as quiet; leaving is at once.
const QUIET_ENTER: f32 = 1.0;

/// Whether the music is quiet (a beat then makes no pop): clearly below the stream's own 5th
/// percentile, or in absolute silence, for a second; the first frame above the limit ends it, so a
/// click track (loud for a moment, then near nothing) is never quiet and its beats still pop.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Quiet {
    on: bool,
    /// How long the raw reading has been below the limit, in seconds.
    below: f32,
}

impl Quiet {
    pub fn is_quiet(&self) -> bool {
        self.on
    }

    pub fn step(&mut self, x: f32, bounds: (f32, f32), dt: f32) -> bool {
        let (lo, hi) = bounds;
        let raw = x < lo - QUIET_BELOW * (hi - lo) || x < SILENCE;
        if raw {
            self.below += dt;
            if self.below >= QUIET_ENTER {
                self.on = true;
            }
        } else {
            self.below = 0.0;
            self.on = false;
        }
        self.on
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

const BAND_TAU: f32 = 120.0;
const BAND_FLOOR: f32 = 0.05;
const GAIN: (f32, f32) = (0.6, 1.6);

/// The level each band is steered toward on average: bass about twice the mids, the top three bins lower still.
fn target(band: usize) -> f32 {
    match band {
        0..=2 => 0.44,
        3..=9 => 0.44 - (band as f32 - 2.0) / 8.0 * 0.22,
        10..=12 => 0.22,
        _ => 0.17,
    }
}

/// A slow gain per spectrum band: only the long-term offset of a server is taken out, a track
/// keeps its own tilt.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bands {
    mean: [f32; BANDS],
}

impl Bands {
    pub fn new() -> Self {
        let mut mean = [0.0; BANDS];
        for (band, m) in mean.iter_mut().enumerate() {
            *m = target(band);
        }
        Self { mean }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Takes one spectrum frame (0 to 1 per band) that lasted `dt` seconds.
    pub fn step(&mut self, bins: &[f32; BANDS], dt: f32) {
        let k = 1.0 - (-dt / BAND_TAU).exp();
        for (m, &x) in self.mean.iter_mut().zip(bins) {
            *m += (x - *m) * k;
        }
    }

    /// The gain of `band`: 1 while the band's average is below the floor, so an empty band is
    /// never amplified.
    pub fn gain(&self, band: usize) -> f32 {
        let m = self.mean[band];
        if m < BAND_FLOOR {
            1.0
        } else {
            (target(band) / m).clamp(GAIN.0, GAIN.1)
        }
    }

    pub fn apply(&self, bins: &[f32; BANDS]) -> [f32; BANDS] {
        let mut out = *bins;
        for (band, v) in out.iter_mut().enumerate() {
            *v *= self.gain(band);
        }
        out
    }
}

impl Default for Bands {
    fn default() -> Self {
        Self::new()
    }
}

/// The dance's energy from the calibrated loudness: the loudness itself, which the range already
/// places between 0 and 1 (a curve on top of it only pinned the energy at its ends).
pub fn energy(level: f32) -> f32 {
    level.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(cal: &mut Loudness, x: f32, secs: f32) {
        for _ in 0..(secs * 30.0) as usize {
            cal.step(x, 1.0 / 30.0);
        }
    }

    #[test]
    fn the_range_starts_where_a_stable_server_sits() {
        assert_eq!(Loudness::new().bounds(), (0.46, 0.80));
        let cal = Loudness::new();
        assert_eq!(cal.level(0.46), 0.0);
        assert_eq!(cal.level(0.80), 1.0);
        assert!((cal.level(0.63) - 0.5).abs() < 1e-6);
        assert_eq!(cal.level(0.1), 0.0, "clamped below");
        assert_eq!(cal.level(1.0), 1.0, "clamped above");
    }

    #[test]
    fn a_louder_stream_pulls_the_top_up_fast_and_the_bottom_up_slowly() {
        // Fast outward, slow inward: the top is passed at once, the bottom only creeps.
        let mut cal = Loudness::new();
        run(&mut cal, 0.90, 10.0);
        assert!(cal.bounds().1 > 0.88, "hi {}", cal.bounds().1);
        run(&mut cal, 0.90, 110.0);
        let (lo, hi) = cal.bounds();
        assert!((0.55..0.75).contains(&lo), "lo {lo}");
        assert!(hi - lo >= MIN_SPAN - 1e-6);
    }

    #[test]
    fn the_bounds_follow_the_percentiles_of_a_mixed_stream() {
        let mut cal = Loudness::new();
        // 90 % of the frames at 0.60, 5 % at 0.45 and 5 % at 0.80, over 10 minutes.
        for i in 0..(600 * 30) {
            let x = match i % 20 {
                0 => 0.45,
                1 => 0.80,
                _ => 0.60,
            };
            cal.step(x, 1.0 / 30.0);
        }
        let (lo, hi) = cal.bounds();
        assert!((0.43..=0.62).contains(&lo), "lo {lo}");
        assert!((0.58..=0.82).contains(&hi), "hi {hi}");
        assert!(hi - lo >= MIN_SPAN - 1e-6);
    }

    #[test]
    fn silence_does_not_move_the_range() {
        let mut cal = Loudness::new();
        run(&mut cal, 0.05, 300.0);
        assert_eq!(cal.bounds(), (0.46, 0.80));
    }

    #[test]
    fn the_span_never_closes_below_015() {
        let mut cal = Loudness::new();
        run(&mut cal, 0.6, 2000.0);
        let (lo, hi) = cal.bounds();
        assert!(hi - lo >= MIN_SPAN - 1e-6, "{lo} {hi}");
    }

    #[test]
    fn a_reset_goes_back_to_the_start() {
        let mut cal = Loudness::new();
        run(&mut cal, 0.9, 60.0);
        assert_ne!(cal.bounds(), (0.46, 0.80));
        cal.reset();
        assert_eq!(cal.bounds(), (0.46, 0.80));
    }

    fn quiet_run(q: &mut Quiet, x: f32, secs: f32) {
        for _ in 0..(secs * 100.0) as usize {
            q.step(x, (0.50, 0.76), 0.01);
        }
    }

    #[test]
    fn quiet_means_clearly_below_the_range_for_a_second() {
        let mut q = Quiet::default();
        // The limit is 0.50 - 0.25 * 0.26 = 0.435.
        quiet_run(&mut q, 0.40, 0.9);
        assert!(!q.is_quiet(), "not yet after 900 ms");
        quiet_run(&mut q, 0.40, 0.15);
        assert!(q.is_quiet(), "after 1.05 s");
    }

    #[test]
    fn the_first_frame_above_the_limit_ends_the_quiet() {
        let mut q = Quiet::default();
        quiet_run(&mut q, 0.40, 1.5);
        assert!(q.is_quiet());
        quiet_run(&mut q, 0.60, 0.01);
        assert!(!q.is_quiet(), "one frame is enough to leave");
    }

    #[test]
    fn a_level_just_inside_the_range_is_not_quiet() {
        let mut q = Quiet::default();
        quiet_run(&mut q, 0.45, 2.0);
        assert!(!q.is_quiet(), "0.45 is above 0.435");
    }

    #[test]
    fn absolute_silence_is_quiet_whatever_the_range() {
        // A range this low puts the relative limit below zero: only the absolute floor of 0.08 is
        // left to call 0.05 quiet.
        let mut q = Quiet::default();
        for _ in 0..110 {
            q.step(0.05, (0.05, 0.30), 0.01);
        }
        assert!(q.is_quiet());
        let mut q = Quiet::default();
        for _ in 0..110 {
            q.step(0.09, (0.05, 0.30), 0.01);
        }
        assert!(!q.is_quiet(), "0.09 is above the floor");
    }

    #[test]
    fn the_hold_to_enter_is_one_second() {
        let mut q = Quiet::default();
        quiet_run(&mut q, 0.40, 0.98);
        assert!(!q.is_quiet(), "980 ms");
        quiet_run(&mut q, 0.40, 0.04);
        assert!(q.is_quiet(), "1020 ms");
    }

    #[test]
    fn a_frame_just_above_silence_still_moves_the_range() {
        let mut cal = Loudness::new();
        run(&mut cal, 0.09, 300.0);
        assert!(cal.bounds().0 < 0.46, "{:?}", cal.bounds());
    }

    #[test]
    fn a_click_track_is_never_quiet() {
        // A click every 500 ms: loud for 50 ms, then 450 ms of near nothing (0.30 is under the limit).
        let mut q = Quiet::default();
        for _ in 0..20 {
            quiet_run(&mut q, 0.70, 0.05);
            quiet_run(&mut q, 0.30, 0.45);
            assert!(!q.is_quiet());
        }
    }

    #[test]
    fn a_dip_shorter_than_a_second_never_counts() {
        let mut q = Quiet::default();
        for _ in 0..10 {
            quiet_run(&mut q, 0.30, 0.9);
            assert!(!q.is_quiet());
            quiet_run(&mut q, 0.70, 0.1);
        }
    }

    #[test]
    fn the_band_targets_have_the_2_10_shape() {
        assert_eq!(target(0), 0.44);
        assert_eq!(target(2), 0.44);
        assert!((target(6) - 0.33).abs() < 1e-6);
        assert!((target(10) - 0.22).abs() < 1e-6);
        assert_eq!(target(12), 0.22);
        assert_eq!(target(13), 0.17, "the treble of a 2.10 server sits lower");
        assert_eq!(target(15), 0.17);
    }

    #[test]
    fn a_band_that_sits_on_its_target_has_gain_one() {
        let bands = Bands::new();
        for b in 0..BANDS {
            assert!((bands.gain(b) - 1.0).abs() < 1e-6, "band {b}");
        }
    }

    #[test]
    fn a_bass_heavy_server_is_brought_down_over_minutes() {
        let mut bands = Bands::new();
        let mut frame = [0.0; BANDS];
        for (b, v) in frame.iter_mut().enumerate() {
            *v = target(b) * 1.3;
        }
        for _ in 0..(600 * 30) {
            bands.step(&frame, 1.0 / 30.0);
        }
        // Ten minutes at 30 % too loud: the gain approaches 1/1.3.
        assert!(
            (bands.gain(0) - 1.0 / 1.3).abs() < 0.03,
            "{}",
            bands.gain(0)
        );
        let out = bands.apply(&frame);
        assert!((out[0] - target(0)).abs() < 0.02, "{}", out[0]);
    }

    #[test]
    fn the_gain_is_limited_and_an_empty_band_stays_at_one() {
        let mut bands = Bands::new();
        let mut frame = [0.0; BANDS];
        frame[0] = 1.0; // far too loud: clamped at 0.6
        frame[1] = 0.06; // far too quiet: clamped at 1.6
        for _ in 0..(1800 * 30) {
            bands.step(&frame, 1.0 / 30.0);
        }
        assert!((bands.gain(0) - 0.6).abs() < 1e-6);
        assert!((bands.gain(1) - 1.6).abs() < 1e-6);
        assert_eq!(bands.gain(2), 1.0, "an empty band is not amplified");
    }

    #[test]
    fn a_short_loud_passage_barely_moves_the_gain() {
        let mut bands = Bands::new();
        let mut frame = [0.0; BANDS];
        for (b, v) in frame.iter_mut().enumerate() {
            *v = target(b) * 2.0;
        }
        for _ in 0..(10 * 30) {
            bands.step(&frame, 1.0 / 30.0);
        }
        assert!(bands.gain(0) > 0.9, "{}", bands.gain(0));
    }

    #[test]
    fn the_dance_energy_is_the_calibrated_loudness_itself() {
        assert_eq!(energy(0.0), 0.0);
        assert_eq!(energy(0.12), 0.12, "no dead zone at the bottom");
        assert_eq!(energy(0.3), 0.3);
        assert_eq!(energy(0.9), 0.9, "no dead zone at the top");
        assert_eq!(energy(1.0), 1.0);
        assert_eq!(energy(1.5), 1.0, "clamped");
        assert_eq!(energy(-0.2), 0.0, "clamped");
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn a_frame_in_the_range_nudges_both_bounds_inward_by_rate_times_dt() {
        // x = 0.6 is neither below lo nor above hi; dt = 2 s: lo += 0.02 * 2 * 0.05, hi -= the same.
        let mut cal = Loudness::new();
        cal.step(0.6, 2.0);
        let (lo, hi) = cal.bounds();
        assert!(close(lo, 0.462), "lo {lo}");
        assert!(close(hi, 0.798), "hi {hi}");
    }

    #[test]
    fn a_frame_exactly_on_a_bound_is_not_outside_it() {
        let mut cal = Loudness::new();
        cal.step(0.46, 1.0); // exactly lo: not below
        assert!(close(cal.bounds().0, 0.461), "lo {}", cal.bounds().0);
        let mut cal = Loudness::new();
        cal.step(0.80, 1.0); // exactly hi: not above
        assert!(close(cal.bounds().1, 0.799), "hi {}", cal.bounds().1);
    }

    #[test]
    fn the_bounds_are_held_a_span_apart_by_moving_the_one_that_gave_way() {
        let mut cal = Loudness { lo: 0.6, hi: 0.7 };
        cal.step(0.65, 1.0);
        let (lo, hi) = cal.bounds();
        assert!(close(lo, 0.55), "lo {lo}");
        assert!(close(hi, 0.70), "hi {hi}");
    }

    #[test]
    fn a_reading_exactly_on_the_quiet_limit_is_not_quiet() {
        // The limit is 0.5 - 0.25 * 0.25 = 0.4375, exact in binary.
        let mut q = Quiet::default();
        for _ in 0..100 {
            q.step(0.4375, (0.5, 0.75), 0.01);
        }
        assert!(!q.is_quiet());
    }

    #[test]
    fn a_reading_exactly_on_the_silence_floor_is_not_quiet() {
        // The relative limit is below zero here, so only the floor can call it quiet.
        let mut q = Quiet::default();
        for _ in 0..100 {
            q.step(SILENCE, (0.05, 0.30), 0.01);
        }
        assert!(!q.is_quiet());
    }

    #[test]
    fn a_reset_clears_the_quiet_state() {
        let mut q = Quiet::default();
        quiet_run(&mut q, 0.30, 1.2);
        assert!(q.is_quiet());
        q.reset();
        assert_eq!(q, Quiet::default());
        assert!(!q.is_quiet());
    }

    #[test]
    fn a_reset_gives_the_bands_their_targets_back() {
        let mut bands = Bands::new();
        bands.step(&[1.0; BANDS], 100.0);
        assert_ne!(bands, Bands::new());
        bands.reset();
        assert_eq!(bands, Bands::new());
    }

    #[test]
    fn one_time_constant_moves_the_band_average_by_63_percent() {
        // k = 1 - e^-1 = 0.63212: the mean of band 0 goes from 0.44 to 0.44 + 0.06 * k = 0.47793.
        let mut bands = Bands::new();
        let mut frame = [0.44; BANDS];
        frame[0] = 0.5;
        bands.step(&frame, BAND_TAU);
        let gain = bands.gain(0);
        assert!((gain - 0.92064).abs() < 1e-4, "gain {gain}");
    }

    #[test]
    fn a_band_average_exactly_on_the_floor_is_still_amplified() {
        let mut bands = Bands::new();
        bands.mean[0] = BAND_FLOOR;
        assert_eq!(bands.gain(0), GAIN.1);
    }
}
