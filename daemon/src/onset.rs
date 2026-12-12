//! Live onsets from the PCM the daemon already decodes: positive spectral flux over a 1024-point
//! FFT (hop 512, 48 kHz mono), an adaptive threshold (median of the last 0.5 s times 1.5 plus a
//! floor), peak picking and a refractory period, so at most four a second. Pure: it takes samples
//! and reports where in the stream each onset is; the caller dates it.

/// The window and the hop, in samples at 48 kHz.
const WINDOW: usize = 1024;
const HOP: usize = 512;
const SAMPLE_RATE: f32 = 48_000.0;
/// The flux history the threshold's median is taken over: 0.5 s of hops.
const HISTORY: usize = 47;
/// The threshold is this many times the median plus `FLOOR`.
const RATIO: f32 = 1.5;
/// Keeps a silent or steady stream from firing on rounding noise (magnitudes of a Hann-windowed
/// FFT of samples in -1..1).
const FLOOR: f32 = 2.0;
/// No second onset within this many samples (250 ms): at most four a second.
const REFRACTORY: u64 = 12_000;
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
/// how strong (0 to 1) and in which band most of the flux was.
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
    window: Vec<f32>,
    twiddle: Vec<(f32, f32)>,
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

    /// Takes the next mono samples (-1 to 1) and returns the onsets that became certain. An onset
    /// is reported one hop after its peak, once the next window shows the flux falling.
    pub fn push(&mut self, mono: &[f32]) -> Vec<Onset> {
        self.pending.extend_from_slice(mono);
        let mut found = Vec::new();
        while self.pending.len() >= WINDOW {
            let magnitudes = self.magnitudes();
            let centre = self.base + (WINDOW / 2) as u64;
            let flux = self.flux(&magnitudes);
            self.previous = Some(magnitudes);
            self.fluxes.push((centre, flux.iter().sum(), flux));
            if self.fluxes.len() > HISTORY + 3 {
                self.fluxes.remove(0);
            }
            if let Some(onset) = self.pick() {
                found.push(onset);
            }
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

    /// Looks at the window before the newest: an onset if it is a peak above the threshold and
    /// the refractory period has passed.
    fn pick(&mut self) -> Option<Onset> {
        let n = self.fluxes.len();
        if n < 3 {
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
            .is_some_and(|last| centre < last + REFRACTORY)
        {
            return None;
        }
        self.last_fired = Some(centre);
        let band = if bands[0] >= bands[1] && bands[0] >= bands[2] {
            Band::Low
        } else if bands[1] >= bands[2] {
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
    fn silence_gives_none() {
        assert!(run(&vec![0.0; RATE * 3]).is_empty());
    }

    #[test]
    fn a_steady_sine_gives_none_after_its_start() {
        let sine: Vec<f32> = (0..RATE * 4)
            .map(|i| 0.5 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / RATE as f32).sin())
            .collect();
        let late: Vec<_> = run(&sine).into_iter().filter(|o| o.at > 4_000).collect();
        assert!(late.is_empty(), "{late:?}");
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

    #[test]
    fn a_kick_is_low_and_a_hat_is_high() {
        let tone = |hz: f32, len: usize| -> Vec<f32> {
            (0..len)
                .map(|i| {
                    let env = 1.0 - i as f32 / len as f32;
                    0.8 * env * (2.0 * std::f32::consts::PI * hz * i as f32 / RATE as f32).sin()
                })
                .collect()
        };
        let mut kick = vec![0.0f32; RATE * 2];
        for (i, v) in tone(60.0, 4_000).into_iter().enumerate() {
            kick[RATE / 2 + i] = v;
        }
        let found = run(&kick);
        assert_eq!(found.first().map(|o| o.band), Some(Band::Low), "{found:?}");
        let mut hat = vec![0.0f32; RATE * 2];
        for (i, v) in tone(8_000.0, 1_500).into_iter().enumerate() {
            hat[RATE / 2 + i] = v;
        }
        let found = run(&hat);
        assert_eq!(found.first().map(|o| o.band), Some(Band::High), "{found:?}");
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

    #[test]
    fn a_peak_needs_three_windows_and_to_stand_above_both_neighbours() {
        assert!(with_fluxes(&[1.0, 100.0]).pick().is_none());
        assert!(
            with_fluxes(&[1.0, 100.0, 1.0]).pick().is_some(),
            "three are enough"
        );
        assert!(
            with_fluxes(&[1.0, 100.0, 100.0]).pick().is_none(),
            "not above the next"
        );
        assert!(
            with_fluxes(&[100.0, 100.0, 1.0]).pick().is_none(),
            "not above the one before"
        );
        assert!(
            with_fluxes(&[1.0, 1.0, 100.0]).pick().is_none(),
            "rising still"
        );
    }

    #[test]
    fn the_threshold_is_the_median_of_the_history_times_1_5_plus_the_floor() {
        // The history is 10 10 10 40 40 40 with the median 40, so the threshold is 62; the peak's
        // neighbours are 40 before and 10 after.
        let history = [10.0, 10.0, 10.0, 40.0, 40.0, 40.0];
        let mut weak = history.to_vec();
        weak.extend([50.0, 10.0]);
        assert!(with_fluxes(&weak).pick().is_none(), "50 is under 62");
        let mut strong = history.to_vec();
        strong.extend([93.0, 10.0]);
        let onset = with_fluxes(&strong).pick().expect("93 is over 62");
        assert_eq!(onset.at, 100_000 + 512 * 6);
        assert!((onset.strength - 0.5).abs() < 1e-4, "{}", onset.strength);
        let mut huge = history.to_vec();
        huge.extend([5_000.0, 10.0]);
        assert_eq!(with_fluxes(&huge).pick().unwrap().strength, 1.0);
    }

    #[test]
    fn the_refractory_period_is_over_exactly_after_12_000_samples() {
        let totals = [1.0, 1.0, 1.0, 1.0, 100.0, 1.0];
        let centre = 100_000 + 512 * 4;
        let mut inside = with_fluxes(&totals);
        inside.last_fired = Some(centre - REFRACTORY + 1);
        assert!(inside.pick().is_none());
        let mut over = with_fluxes(&totals);
        over.last_fired = Some(centre - REFRACTORY);
        assert!(over.pick().is_some());
    }

    #[test]
    fn the_band_is_the_one_with_most_of_the_flux() {
        let at = |bands: [f32; 3]| {
            let mut detector = with_fluxes(&[1.0, 1.0, 1.0, 1.0, 100.0, 1.0]);
            detector.fluxes[4].2 = bands;
            detector.pick().unwrap().band
        };
        assert_eq!(at([10.0, 5.0, 1.0]), Band::Low);
        assert_eq!(at([5.0, 10.0, 1.0]), Band::Mid);
        assert_eq!(at([1.0, 5.0, 10.0]), Band::High);
        assert_eq!(at([5.0, 1.0, 10.0]), Band::High);
        assert_eq!(at([5.0, 5.0, 5.0]), Band::Low, "a tie goes to the lowest");
    }

    #[test]
    fn only_the_last_50_windows_are_kept() {
        let mut detector = Detector::new();
        detector.push(&vec![0.1; WINDOW + HOP * 200]);
        assert_eq!(detector.fluxes.len(), HISTORY + 3);
    }
}
