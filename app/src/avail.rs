//! Which kinds of music data are there, and how fast their effects fade in and out (motion guide
//! 7.4a). Music Assistant builds its analysis while a new song plays: loudness and spectrum come
//! from the stream at once, the beats (an offline analysis) may arrive late or never. Every effect
//! therefore has an availability gain from 0 to 1 that follows a hysteresis: a type is "there"
//! after it has come in steadily for a while, and "gone" only after it has been silent for a
//! while longer, so patchy data does not make the screen flicker. Pure: it reads dated frames and
//! the clock.

use std::time::{Duration, Instant};

use crate::anim::{Curve, Tween};

/// The data types that arrive as a steady stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Loudness,
    Spectrum,
    FPeak,
}

/// The gains of all types at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gains {
    pub loudness: f32,
    pub spectrum: f32,
    pub f_peak: f32,
    /// Whether beats are there, and how many have come since they entered, as a ramp from 0 to 1
    /// over the first four (the nod builds up, it does not pop in).
    pub beat: bool,
    pub beat_ramp: f32,
}

/// A type with no frame for this long is not fresh.
const STALE: Duration = Duration::from_millis(300);
/// A type must be fresh without a break for this long to enter.
const ENTER: Duration = Duration::from_secs(1);
/// After going stale a type that was there is held this long before it leaves.
const HOLD: Duration = Duration::from_secs(2);
/// Beats leave after this many intervals without one, plus the hold.
const BEAT_GAP: f32 = 2.5;
/// How many beats in a row must be steady, and how steady (a share of their mean interval).
const BEATS_TO_ENTER: usize = 4;
const STEADY: f32 = 0.10;
/// A beat closer than this to the last one is the same beat.
const BEAT_APART: Duration = Duration::from_millis(250);
/// The nod builds up over this many beats after the entering one.
const RAMP_BEATS: u32 = 4;

/// One steady stream: when it was last heard, since when without a break, and its gain.
struct Gate {
    last: Option<Instant>,
    since: Option<Instant>,
    there: bool,
    /// Frames due at or before this moment belong to what a clear has ended.
    cleared: Option<Instant>,
    gain: Tween,
    fade_in_ms: f32,
    release_ms: f32,
}

impl Gate {
    fn new(fade_in_ms: f32, release_ms: f32, now: Instant) -> Self {
        Self {
            last: None,
            since: None,
            there: false,
            cleared: None,
            gain: Tween::new(0.0, 1.0, now),
            fade_in_ms,
            release_ms,
        }
    }

    fn heard(&mut self, at: Instant) {
        if self.cleared.is_some_and(|cleared| at <= cleared) {
            return;
        }
        if self
            .last
            .is_none_or(|last| at.saturating_duration_since(last) > STALE)
        {
            self.since = Some(at);
        }
        self.last = Some(self.last.map_or(at, |last| last.max(at)));
    }

    fn step(&mut self, now: Instant) -> f32 {
        let fresh = self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) <= STALE);
        if self.there {
            let gone = self
                .last
                .is_none_or(|last| now.saturating_duration_since(last) >= STALE + HOLD);
            if !fresh && gone {
                self.there = false;
                self.since = None;
            }
        } else if fresh {
            if self
                .since
                .is_some_and(|since| now.saturating_duration_since(since) >= ENTER)
            {
                self.there = true;
            }
        } else {
            self.since = None;
        }
        if self.there {
            self.gain.set(now, 1.0, self.fade_in_ms, Curve::InOut);
        } else {
            self.gain.set(now, 0.0, self.release_ms, Curve::InOut);
        }
        self.gain.value(now)
    }

    fn clear(&mut self, now: Instant) {
        self.there = false;
        self.last = None;
        self.since = None;
        self.cleared = Some(now);
        self.gain.set(now, 0.0, self.release_ms, Curve::InOut);
    }
}

/// The beats: there once the last four are steady, gone after a gap of 2.5 intervals and the hold.
struct BeatGate {
    times: Vec<Instant>,
    /// The beat interval while the beats were steady, kept when a reset leaves one time.
    interval: Option<Duration>,
    there: bool,
    /// Beats since the entering one.
    counted: u32,
    cleared: Option<Instant>,
}

impl BeatGate {
    fn interval(&self) -> Option<Duration> {
        let (first, last) = (self.times.first()?, self.times.last()?);
        match self.times.len().checked_sub(1).filter(|&n| n > 0) {
            Some(n) => Some(last.saturating_duration_since(*first) / n as u32),
            None => self.interval,
        }
    }

    fn beat(&mut self, at: Instant) {
        if self.cleared.is_some_and(|cleared| at <= cleared) {
            return;
        }
        // Two beats can not be closer than a hit's own spacing: a duplicate counts once.
        if self
            .times
            .last()
            .is_some_and(|last| at.saturating_duration_since(*last) < BEAT_APART)
        {
            return;
        }
        // A long gap starts the count again.
        if let (Some(last), Some(interval)) = (self.times.last(), self.interval()) {
            if at.saturating_duration_since(*last).as_secs_f32() > BEAT_GAP * interval.as_secs_f32()
            {
                self.interval = Some(interval);
                self.times.clear();
            }
        }
        self.times.push(at);
        let keep = BEATS_TO_ENTER;
        if self.times.len() > keep {
            self.times.remove(0);
        }
        if self.there {
            self.counted += 1;
        } else if self.steady() {
            self.there = true;
            self.counted = 0;
        }
    }

    /// The last four beats' intervals are all within 10 % of their mean.
    fn steady(&self) -> bool {
        if self.times.len() < BEATS_TO_ENTER {
            return false;
        }
        let gaps: Vec<f32> = self
            .times
            .windows(2)
            .map(|w| w[1].saturating_duration_since(w[0]).as_secs_f32())
            .collect();
        let mean = gaps.iter().sum::<f32>() / gaps.len() as f32;
        // Beats closer than BEAT_APART never get here, so the mean is never zero.
        gaps.iter().all(|g| (g - mean).abs() <= STEADY * mean)
    }

    fn step(&mut self, now: Instant) {
        if !self.there {
            return;
        }
        let (Some(last), Some(interval)) = (self.times.last(), self.interval()) else {
            return;
        };
        let silent = now.saturating_duration_since(*last);
        if silent >= interval.mul_f32(BEAT_GAP) + HOLD {
            self.there = false;
            self.counted = 0;
            self.times.clear();
            self.interval = None;
        }
    }

    fn clear(&mut self, now: Instant) {
        self.there = false;
        self.counted = 0;
        self.times.clear();
        self.interval = None;
        self.cleared = Some(now);
    }
}

impl Gains {
    /// Everything there and complete.
    pub const ALL: Gains = Gains {
        loudness: 1.0,
        spectrum: 1.0,
        f_peak: 1.0,
        beat: true,
        beat_ramp: 1.0,
    };
}

pub struct Availability {
    loudness: Gate,
    spectrum: Gate,
    f_peak: Gate,
    beat: BeatGate,
}

impl Availability {
    pub fn new(now: Instant) -> Self {
        Self {
            loudness: Gate::new(1500.0, 1800.0, now),
            spectrum: Gate::new(2000.0, 1200.0, now),
            f_peak: Gate::new(1500.0, 1200.0, now),
            beat: BeatGate {
                times: Vec::new(),
                interval: None,
                there: false,
                counted: 0,
                cleared: None,
            },
        }
    }

    /// A frame of `kind` is due at `at`.
    pub fn heard(&mut self, kind: Kind, at: Instant) {
        match kind {
            Kind::Loudness => self.loudness.heard(at),
            Kind::Spectrum => self.spectrum.heard(at),
            Kind::FPeak => self.f_peak.heard(at),
        }
    }

    /// A beat is due at `at`.
    pub fn beat(&mut self, at: Instant) {
        self.beat.beat(at);
    }

    /// Pause, a track change or a clear: every type lets go with its own release, and has to
    /// qualify again.
    pub fn clear(&mut self, now: Instant) {
        self.loudness.clear(now);
        self.spectrum.clear(now);
        self.f_peak.clear(now);
        self.beat.clear(now);
    }

    /// Call it every frame: the hysteresis and the fades run on the calls.
    pub fn step(&mut self, now: Instant) -> Gains {
        self.beat.step(now);
        Gains {
            loudness: self.loudness.step(now),
            spectrum: self.spectrum.step(now),
            f_peak: self.f_peak.step(now),
            beat: self.beat.there,
            beat_ramp: self.beat.counted.min(RAMP_BEATS) as f32 / RAMP_BEATS as f32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    /// Feeds frames of `kind` every 30 ms from `from_ms` up to `to_ms`, stepping on every frame
    /// as the screen does.
    fn stream(av: &mut Availability, t0: Instant, kind: Kind, from_ms: u64, to_ms: u64) {
        let mut ms = from_ms;
        while ms <= to_ms {
            av.heard(kind, at(t0, ms));
            av.step(at(t0, ms));
            ms += 30;
        }
    }

    /// Steps every 30 ms from `from_ms` to `to_ms` without data and returns the last gains.
    fn walk(av: &mut Availability, t0: Instant, from_ms: u64, to_ms: u64) -> Gains {
        let mut ms = from_ms;
        while ms < to_ms {
            av.step(at(t0, ms));
            ms += 30;
        }
        av.step(at(t0, to_ms))
    }

    #[test]
    fn a_frame_dated_exactly_at_a_clear_is_void_and_the_next_millisecond_is_not() {
        let t0 = Instant::now();
        let mut av = Availability::new(t0);
        av.clear(at(t0, 100));
        av.heard(Kind::Loudness, at(t0, 100));
        av.beat(at(t0, 100));
        assert!(av.loudness.last.is_none() && av.beat.times.is_empty());
        av.heard(Kind::Loudness, at(t0, 101));
        av.beat(at(t0, 101));
        assert!(av.loudness.last.is_some() && av.beat.times.len() == 1);
    }

    #[test]
    fn a_gap_of_exactly_300_ms_is_no_gap_and_one_more_millisecond_is() {
        let t0 = Instant::now();
        let mut av = Availability::new(t0);
        av.heard(Kind::Loudness, at(t0, 0));
        av.heard(Kind::Loudness, at(t0, 300));
        assert_eq!(av.loudness.since, Some(at(t0, 0)));
        av.heard(Kind::Loudness, at(t0, 601));
        assert_eq!(av.loudness.since, Some(at(t0, 601)));
    }

    #[test]
    fn beats_exactly_250_ms_apart_count_and_closer_ones_do_not() {
        let t0 = Instant::now();
        let mut av = Availability::new(t0);
        av.beat(at(t0, 0));
        av.beat(at(t0, 249));
        assert_eq!(av.beat.times.len(), 1);
        av.beat(at(t0, 250));
        assert_eq!(av.beat.times.len(), 2);
    }

    #[test]
    fn a_beat_gap_of_exactly_2_5_intervals_keeps_the_count_and_a_bit_more_ends_it() {
        let t0 = Instant::now();
        let mut av = Availability::new(t0);
        beats(&mut av, t0, &[0, 500, 1_000]);
        av.beat(at(t0, 1_000 + 1_250));
        assert_eq!(av.beat.times.len(), 4);
        let mut av = Availability::new(t0);
        beats(&mut av, t0, &[0, 500, 1_000]);
        av.beat(at(t0, 1_000 + 1_251));
        assert_eq!(av.beat.times.len(), 1);
    }

    #[test]
    fn beats_within_10_percent_of_their_mean_are_steady_and_further_off_ones_are_not() {
        let t0 = Instant::now();
        // Gaps of 455, 500 and 545 ms are 9 % off their mean; 440 ms is 12 % off.
        let mut av = Availability::new(t0);
        beats(&mut av, t0, &[0, 455, 955, 1_500]);
        assert!(av.beat.there);
        let mut av = Availability::new(t0);
        beats(&mut av, t0, &[0, 440, 940, 1_500]);
        assert!(!av.beat.there);
    }

    #[test]
    fn a_type_is_not_there_before_it_has_come_in_steadily_for_a_second() {
        let t0 = Instant::now();
        let mut av = Availability::new(t0);
        stream(&mut av, t0, Kind::Loudness, 0, 900);
        assert_eq!(av.step(at(t0, 900)).loudness, 0.0);
        stream(&mut av, t0, Kind::Loudness, 930, 3000);
        let g = av.step(at(t0, 3000)).loudness;
        assert!(g > 0.9, "after the fade-in it is there: {g}");
    }

    #[test]
    fn the_fade_in_takes_its_time_and_never_jumps() {
        let t0 = Instant::now();
        let mut av = Availability::new(t0);
        stream(&mut av, t0, Kind::Loudness, 0, 1_050);
        let first = av.step(at(t0, 1_050)).loudness;
        assert!(first < 0.1, "it has just entered: {first}");
        stream(&mut av, t0, Kind::Loudness, 1_080, 1_800);
        let mid = av.step(at(t0, 1_800)).loudness;
        assert!(mid > first && mid < 0.9, "{mid}");
    }

    #[test]
    fn a_gap_under_the_hold_does_not_let_go_and_a_longer_one_does() {
        let t0 = Instant::now();
        let mut av = Availability::new(t0);
        stream(&mut av, t0, Kind::Spectrum, 0, 4_000);
        assert!(av.step(at(t0, 4_000)).spectrum > 0.9);
        // Silent for 0.3 s stale + 2 s hold less a little: still there.
        assert!(walk(&mut av, t0, 4_030, 6_200).spectrum > 0.9);
        // Past the hold it falls, with its release, not at once.
        let falling = walk(&mut av, t0, 6_230, 6_900).spectrum;
        assert!(falling < 0.9 && falling > 0.0, "{falling}");
        assert!(walk(&mut av, t0, 6_930, 9_300).spectrum < 0.01);
    }

    #[test]
    fn patchy_data_does_not_enter() {
        // Bursts of 0.6 s with half-second holes never reach a second of steady data.
        let t0 = Instant::now();
        let mut av = Availability::new(t0);
        for burst in 0..6 {
            let from = burst * 1_500;
            stream(&mut av, t0, Kind::FPeak, from, from + 600);
            assert_eq!(av.step(at(t0, from + 600)).f_peak, 0.0, "burst {burst}");
            walk(&mut av, t0, from + 630, from + 1_400);
        }
    }

    fn beats(av: &mut Availability, t0: Instant, times_ms: &[u64]) {
        for &ms in times_ms {
            av.beat(at(t0, ms));
        }
    }

    #[test]
    fn four_steady_beats_enter_and_the_fifth_is_the_first_one_that_counts() {
        let t0 = Instant::now();
        let mut av = Availability::new(t0);
        beats(&mut av, t0, &[0, 500, 1_000]);
        assert!(!av.step(at(t0, 1_000)).beat);
        beats(&mut av, t0, &[1_500]);
        let g = av.step(at(t0, 1_500));
        assert!(g.beat, "four beats within 10 % are there");
        assert_eq!(g.beat_ramp, 0.0, "the entering beat itself shows nothing");
        beats(&mut av, t0, &[2_000]);
        assert_eq!(av.step(at(t0, 2_000)).beat_ramp, 0.25);
        beats(&mut av, t0, &[2_500, 3_000, 3_500, 4_000]);
        assert_eq!(av.step(at(t0, 4_000)).beat_ramp, 1.0);
    }

    #[test]
    fn beats_that_are_not_steady_do_not_enter() {
        let t0 = Instant::now();
        let mut av = Availability::new(t0);
        // Intervals 500, 500, 650: the last is 30 % off.
        beats(&mut av, t0, &[0, 500, 1_000, 1_650]);
        assert!(!av.step(at(t0, 1_650)).beat);
        // Within ten per cent of each other they do.
        let mut av = Availability::new(t0);
        beats(&mut av, t0, &[0, 500, 1_020, 1_540]);
        assert!(av.step(at(t0, 1_540)).beat);
    }

    #[test]
    fn a_beat_gap_of_2_4_intervals_keeps_beats_and_2_5_plus_the_hold_ends_them() {
        let t0 = Instant::now();
        let mut av = Availability::new(t0);
        beats(&mut av, t0, &[0, 500, 1_000, 1_500, 2_000]);
        assert!(
            walk(&mut av, t0, 2_030, 2_000 + 1_200 + 2_000).beat,
            "2.4 intervals and a hold"
        );
        assert!(walk(&mut av, t0, 5_230, 2_000 + 1_250 + 1_900).beat);
        assert!(!walk(&mut av, t0, 5_160, 2_000 + 1_250 + 2_000).beat);
        // And they have to qualify again from scratch.
        beats(&mut av, t0, &[6_000, 6_500, 7_000]);
        assert!(!av.step(at(t0, 7_000)).beat);
    }

    #[test]
    fn a_single_beat_after_a_gap_still_leaves_when_the_beats_stop() {
        let t0 = Instant::now();
        let mut av = Availability::new(t0);
        beats(&mut av, t0, &[0, 500, 1_000, 1_500]);
        // A gap of 3 intervals (past 2.5, inside the hold), then one beat, then nothing.
        walk(&mut av, t0, 1_530, 3_000);
        beats(&mut av, t0, &[3_000]);
        assert!(av.step(at(t0, 3_000)).beat, "the hold kept them");
        assert!(!walk(&mut av, t0, 3_030, 3_000 + 1_250 + 2_100).beat);
    }

    #[test]
    fn a_duplicate_beat_counts_once() {
        let t0 = Instant::now();
        let mut av = Availability::new(t0);
        beats(&mut av, t0, &[0, 500, 1_000, 1_500, 2_000]);
        let first = av.step(at(t0, 2_000)).beat_ramp;
        beats(&mut av, t0, &[2_050]);
        assert_eq!(
            av.step(at(t0, 2_050)).beat_ramp,
            first,
            "50 ms later is the same beat"
        );
    }

    #[test]
    fn a_clear_lets_every_type_go_by_its_own_release_and_none_jumps() {
        let t0 = Instant::now();
        let mut av = Availability::new(t0);
        stream(&mut av, t0, Kind::Loudness, 0, 4_000);
        stream(&mut av, t0, Kind::Spectrum, 0, 4_000);
        beats(&mut av, t0, &[0, 500, 1_000, 1_500, 2_000, 2_500]);
        let before = av.step(at(t0, 4_000));
        assert!(before.loudness > 0.9 && before.spectrum > 0.9 && before.beat);
        av.clear(at(t0, 4_000));
        let soon = walk(&mut av, t0, 4_030, 4_100);
        assert!(!soon.beat);
        assert!(soon.loudness > 0.8, "no jump: {}", soon.loudness);
        assert!(soon.spectrum > 0.8, "no jump: {}", soon.spectrum);
        let later = walk(&mut av, t0, 4_130, 4_000 + 2_500);
        assert!(later.loudness < 0.1 && later.spectrum < 0.1);
        // Frames that were due before the clear and arrive after it are ignored until fresh again.
        assert!(
            later.loudness < before.loudness && later.spectrum < before.spectrum,
            "both released"
        );
    }
}
