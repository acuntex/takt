//! The music as facts: the only place that knows where a beat comes from. It picks the source
//! (Music Assistant's beats, else the daemon's locked pulse, else onsets only) and says for a
//! moment what has sounded, what comes next and what is heard. No look, no setting and no ramp:
//! each element of the screen decides what it makes of the facts. Pure: it reads dated frames and
//! the clock.

use std::time::{Duration, Instant};

use crate::calib;
use crate::onsets::{Confidence, MIN_STRENGTH};
use crate::react::{BANDS, BEAT_LEAD_MS};
use crate::tempo::Tempo;
use crate::viz::{Band, Data, Frame, Queue};

/// Where the beats come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Music Assistant's analysis, from the second play on.
    Server,
    /// The daemon's locked pulse.
    Pulse,
    /// No beats: single onsets at most.
    Onsets,
}

/// A beat that has sounded. It never changes any more, only its age grows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Beat {
    /// Counts every beat sounded; never used twice.
    pub id: u64,
    /// Seconds since it sounded.
    pub age: f32,
    /// How hard it is hit, 0 to 1.
    pub strength: f32,
    /// Music Assistant says it is a one.
    pub downbeat: bool,
}

/// The beat that will sound next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Next {
    /// Seconds until it sounds.
    pub ahead: f32,
    /// As of now: an onset is known only about 400 ms before it is heard.
    pub strength: f32,
    pub downbeat: bool,
}

/// An onset that was heard.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub age: f32,
    pub strength: f32,
}

/// The dominant frequency in hertz (0 until one was heard) and how strong it is, 0 to 1. The axis is
/// the reader's: the server's bands are spaced by mel, not by logarithm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FPeak {
    pub hz: f32,
    pub amplitude: f32,
}

/// What is known about the music at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Facts {
    pub source: Source,
    /// How far to believe the source, 0 to 1.
    pub confidence: f32,
    /// Whether the server's stream names the ones.
    pub downbeats: bool,
    /// The last three beats, the newest first.
    pub beats: [Option<Beat>; 3],
    pub next: Option<Next>,
    /// The last onset of each band: low, mid, high.
    pub onsets: [Option<Hit>; 3],
    pub levels: [f32; BANDS],
    pub f_peak: FPeak,
    /// The loudness in the stream's own range, 0 to 1.
    pub loudness: f32,
    /// False while the music is quiet: nothing should react then.
    pub gate: bool,
    /// The loudness over seconds, 0 to 1.
    pub energy: f32,
}

impl Facts {
    /// Nothing heard: no beat, no onset, no level, the gate shut.
    pub fn quiet() -> Self {
        Self {
            source: Source::Onsets,
            confidence: 0.0,
            downbeats: false,
            beats: [None; 3],
            next: None,
            onsets: [None; 3],
            levels: [0.0; BANDS],
            f_peak: FPeak {
                hz: 0.0,
                amplitude: 0.0,
            },
            loudness: 0.0,
            gate: false,
            energy: 0.0,
        }
    }
}

/// Two beats of the server closer than this are one.
const BEAT_APART: Duration = Duration::from_millis(250);

/// A peak or an onset this close to a beat is its hit.
const HIT_NEAR: Duration = Duration::from_millis(60);
/// The strength of a beat nobody heard a hit at.
const NO_STRENGTH: f32 = 0.5;

/// The server's beat interval until two of its beats have sounded, and the longest one believed.
const INTERVAL: f32 = 0.5;
const INTERVAL_MAX: f32 = 1.5;
/// The server's beats go on over a gap of this many intervals: one that is missing is not filled.
const SERVER_GAP: f32 = 2.5;
/// When they end or pause, the pulse takes over this many intervals after the last one at the
/// earliest.
const SERVER_OVER: f32 = 0.75;

/// A signal that has sent nothing for this long is silent.
const SILENT: Duration = Duration::from_millis(300);
/// A signal's frame counts as at most this many seconds long, and a step of the clock as this many.
const FRAME_MAX: f32 = 0.2;
const STEP_MAX: f32 = 0.1;
/// The energy's time constants in seconds: it is there after three of them, 4 s up and 12 s down.
const ENERGY_UP: f32 = 4.0 / 3.0;
const ENERGY_DOWN: f32 = 4.0;

/// The newest frame of a signal, and when it was heard.
#[derive(Debug, Clone, Copy)]
struct Signal<T> {
    value: T,
    at: Option<Instant>,
}

impl<T: Copy> Signal<T> {
    fn new(rest: T) -> Self {
        Self {
            value: rest,
            at: None,
        }
    }

    /// The time since the frame before the one at `at`, in seconds; 0 for the first.
    fn lasted(&self, at: Instant) -> f32 {
        self.at.map_or(0.0, |last| secs(last, at).min(FRAME_MAX))
    }

    fn hear(&mut self, value: T, at: Instant) {
        *self = Self {
            value,
            at: Some(at),
        };
    }

    /// The value, unless it has gone silent.
    fn fresh(&self, now: Instant) -> Option<T> {
        self.at
            .filter(|at| now.saturating_duration_since(*at) <= SILENT)
            .map(|_| self.value)
    }
}

/// What a stream's values are worth: learnt slowly and kept over tracks.
#[derive(Default)]
struct Calibration {
    range: calib::Loudness,
    bands: calib::Bands,
}

/// A beat still to come.
#[derive(Debug, Clone, Copy)]
struct Coming {
    at: Instant,
    downbeat: bool,
}

/// A beat that has sounded.
#[derive(Debug, Clone, Copy)]
struct Sounded {
    id: u64,
    at: Instant,
    strength: f32,
    downbeat: bool,
    source: Source,
}

pub struct Music {
    /// The server's beats that have left the queue and have not sounded.
    held: Vec<Coming>,
    /// The last three beats, the newest first.
    beats: [Option<Sounded>; 3],
    next_id: u64,
    /// The server's peaks and the onsets that count, taken from the queue: what tells a beat's
    /// strength.
    hits: Vec<Frame>,
    /// What is taken from the queue and not yet heard.
    pending: Vec<Frame>,
    /// The server's last beat interval in seconds.
    interval: f32,
    tempo: Tempo,
    /// The pulse's phase at the last step: a whole number passed since is a beat.
    walked: Option<f32>,
    regular: Confidence,
    /// The last onset of each band: when and how strong.
    onsets: [Option<(Instant, f32)>; 3],
    /// As sent and in the stream's range.
    loudness: Signal<(f32, f32)>,
    levels: Signal<[f32; BANDS]>,
    f_peak: Signal<FPeak>,
    calibration: Calibration,
    quiet: calib::Quiet,
    energy: f32,
    last: Instant,
}

impl Music {
    pub fn new(now: Instant) -> Self {
        Self {
            held: Vec::new(),
            beats: [None; 3],
            next_id: 0,
            hits: Vec::new(),
            pending: Vec::new(),
            interval: INTERVAL,
            tempo: Tempo::new(),
            walked: None,
            regular: Confidence::new(),
            onsets: [None; 3],
            loudness: Signal::new((0.0, 0.0)),
            levels: Signal::new([0.0; BANDS]),
            f_peak: Signal::new(FPeak {
                hz: 0.0,
                amplitude: 0.0,
            }),
            calibration: Calibration::default(),
            quiet: calib::Quiet::default(),
            energy: 0.0,
            last: now,
        }
    }

    /// A track change, or a clear of everything from the server: only the count of the beats, the
    /// stream's range and the slow energy go on. The energy falls by its own time while nothing is
    /// heard, so the hand's colour never drops in one frame.
    pub fn clear(&mut self) {
        *self = Self {
            next_id: self.next_id,
            calibration: std::mem::take(&mut self.calibration),
            energy: self.energy,
            ..Self::new(self.last)
        };
    }

    /// A new connection to the daemon: its stream's range is learnt anew.
    pub fn reset_calibration(&mut self) {
        self.calibration = Calibration::default();
    }

    /// New frames from the queue, taken [`crate::react::LEAD`] early.
    pub fn push(&mut self, frames: Vec<Frame>) {
        for frame in frames {
            self.held.extend(announced(&frame));
            if hit(&frame).is_some() {
                self.hits.push(frame.clone());
            }
            match frame.data {
                Data::Pulse {
                    beat,
                    period_ms,
                    confidence,
                    locked,
                } => self
                    .tempo
                    .push(frame.at, beat, period_ms, confidence, locked),
                _ => self.pending.push(frame),
            }
        }
    }

    /// The facts at `now`; `queue` is looked at for what is further ahead. While nothing plays
    /// there are none, and nothing is kept.
    pub fn step(&mut self, now: Instant, playing: bool, queue: &Queue) -> Facts {
        let dt = secs(self.last, now).min(STEP_MAX);
        self.last = now;
        if !playing {
            self.clear();
        }
        self.hear(now);
        if self.loudness.at.is_some() {
            let range = self.calibration.range.bounds();
            self.quiet.step(self.loudness.value.0, range, dt);
        }
        let loudness = self.loudness.fresh(now).map_or(0.0, |(_, level)| level);
        let tau = if loudness > self.energy {
            ENERGY_UP
        } else {
            ENERGY_DOWN
        };
        self.energy += (loudness - self.energy) * (1.0 - (-dt / tau).exp());
        self.tempo.step(now, 0.0);
        let regular = self.regular.step(now);
        let (source, next) = loop {
            if !playing {
                break (Source::Onsets, None);
            }
            let (source, next) = self.coming(now, queue);
            match next {
                Some(beat) if beat.at <= now => {
                    let strength = self.strength(beat.at, queue);
                    self.sound(beat, strength, source);
                }
                _ => break (source, next),
            }
        };
        self.walked = self.tempo.phase(now);
        self.held.retain(|beat| beat.at > now);
        // Every beat up to now has sounded.
        self.hits.retain(|frame| frame.at + HIT_NEAR >= now);
        Facts {
            source,
            confidence: match source {
                Source::Server => 1.0,
                Source::Pulse => self.tempo.locked().unwrap_or(0.0),
                Source::Onsets => regular,
            },
            downbeats: queue.stream().is_some_and(|stream| stream.downbeats),
            beats: self.beats.map(|beat| {
                beat.map(|beat| Beat {
                    id: beat.id,
                    age: secs(beat.at, now),
                    strength: beat.strength,
                    downbeat: beat.downbeat,
                })
            }),
            next: next.map(|beat| Next {
                ahead: secs(now, beat.at),
                strength: self.strength(beat.at, queue),
                downbeat: beat.downbeat,
            }),
            onsets: self.onsets.map(|onset| {
                onset.map(|(at, strength)| Hit {
                    age: secs(at, now),
                    strength,
                })
            }),
            levels: self.levels.fresh(now).unwrap_or([0.0; BANDS]),
            f_peak: self.f_peak.fresh(now).unwrap_or(FPeak {
                amplitude: 0.0,
                ..self.f_peak.value
            }),
            loudness,
            gate: !self.quiet.is_quiet(),
            energy: self.energy,
        }
    }

    /// Takes what is heard by `now`.
    fn hear(&mut self, now: Instant) {
        self.pending.sort_by_key(|frame| frame.at);
        let due = self.pending.partition_point(|frame| frame.at <= now);
        for frame in self.pending.drain(..due) {
            if let Some(Struck::Onset(strength, band)) = hit(&frame) {
                self.regular.note(frame.at);
                self.onsets[band as usize] = Some((frame.at, strength));
            }
            match frame.data {
                Data::Loudness(level) => {
                    let raw = share(level);
                    let dt = self.loudness.lasted(frame.at);
                    let level = self.calibration.range.step(raw, dt);
                    self.loudness.hear((raw, level), frame.at);
                }
                Data::Spectrum(bins) => {
                    let raw = std::array::from_fn(|band| {
                        bins.get(band * bins.len() / BANDS)
                            .map_or(0.0, |bin| share(*bin))
                    });
                    let bands = &mut self.calibration.bands;
                    bands.step(&raw, self.levels.lasted(frame.at));
                    let levels = bands.apply(&raw).map(|level| level.min(1.0));
                    self.levels.hear(levels, frame.at);
                }
                Data::FPeak { hz, amp } => {
                    // Without a frequency the place of the last one stays.
                    let f_peak = match hz {
                        0 => FPeak {
                            amplitude: 0.0,
                            ..self.f_peak.value
                        },
                        _ => FPeak {
                            hz: f32::from(hz),
                            amplitude: share(amp),
                        },
                    };
                    self.f_peak.hear(f_peak, frame.at);
                }
                _ => {}
            }
        }
    }

    /// The beat that sounds next, and by that where the beats come from. The two are decided
    /// together, so a handover can neither double a beat nor lose one.
    fn coming(&self, now: Instant, queue: &Queue) -> (Source, Option<Coming>) {
        let last = self.beats[0];
        let server = self.server_beat(queue);
        let pulse = self.pulse_beat(now);
        // The server's beats go on. With none in sight only a pulse can say what comes.
        if let Some(last) = last.filter(|last| last.source == Source::Server) {
            let goes_on = match server {
                Some(beat) => secs(last.at, beat.at) <= SERVER_GAP * self.interval,
                None => pulse.is_none() && secs(last.at, now) <= SERVER_OVER * self.interval,
            };
            if goes_on {
                return (Source::Server, server);
            }
        }
        match (server, pulse) {
            // The pulse leads up to the server's first beat, not into it.
            (Some(beat), Some(pulse)) if beat.at >= pulse.at + self.half_period() => {
                (Source::Pulse, Some(pulse))
            }
            (Some(beat), _) => (Source::Server, Some(beat)),
            (None, Some(pulse)) => (Source::Pulse, Some(pulse)),
            (None, None) => (Source::Onsets, None),
        }
    }

    /// The server's next beat. One right after the last beat, whoever gave that, is the same one.
    fn server_beat(&self, queue: &Queue) -> Option<Coming> {
        let from = self.beats[0].map(|last| {
            last.at
                + match last.source {
                    Source::Server => BEAT_APART,
                    _ => self.half_period(),
                }
        });
        self.held
            .iter()
            .copied()
            .chain(queue.ahead().filter_map(announced))
            .filter(|beat| from.is_none_or(|from| beat.at >= from))
            .min_by_key(|beat| beat.at)
    }

    /// The locked pulse's next beat that is not the last beat again: half a period after one of its
    /// own, [`SERVER_OVER`] after one of the server's. It lies in the past when it fell since the
    /// last step; of several only the newest counts.
    fn pulse_beat(&self, now: Instant) -> Option<Coming> {
        self.tempo.locked()?;
        let phase = self.tempo.phase(now)?;
        let fell = self.walked.is_some_and(|w| w.floor() < phase.floor());
        let mut beat = phase.floor() + if fell { 0.0 } else { 1.0 };
        let period = self.tempo.period_ms() / 1000.0;
        let from = self.beats[0].map(|last| {
            last.at
                + match last.source {
                    Source::Server => Duration::from_secs_f32(SERVER_OVER * self.interval),
                    _ => self.half_period(),
                }
        });
        loop {
            let away = (beat - phase) * period;
            let at = if away >= 0.0 {
                now + Duration::from_secs_f32(away)
            } else {
                now - Duration::from_secs_f32(-away)
            };
            if from.is_none_or(|from| at >= from) {
                return Some(Coming {
                    at,
                    downbeat: false,
                });
            }
            beat += 1.0;
        }
    }

    fn half_period(&self) -> Duration {
        Duration::from_secs_f32(self.tempo.period_ms() / 2000.0)
    }

    /// How hard the beat at `at` is hit: the server's peak there, else the low onset, else half.
    fn strength(&self, at: Instant, queue: &Queue) -> f32 {
        let (mut peak, mut low) = (None, None);
        for frame in self.hits.iter().chain(queue.ahead()) {
            if frame.at.max(at) - frame.at.min(at) > HIT_NEAR {
                continue;
            }
            match hit(frame) {
                Some(Struck::Peak(s)) => peak = Some(s.max(peak.unwrap_or(0.0))),
                Some(Struck::Onset(s, Band::Low)) => low = Some(s.max(low.unwrap_or(0.0))),
                _ => {}
            }
        }
        peak.or(low).unwrap_or(NO_STRENGTH)
    }

    fn sound(&mut self, beat: Coming, strength: f32, source: Source) {
        if let Some(last) = self.beats[0] {
            let gap = secs(last.at, beat.at);
            if (last.source, source) == (Source::Server, Source::Server) && gap <= INTERVAL_MAX {
                self.interval = gap;
            }
        }
        let sounded = Sounded {
            id: self.next_id,
            at: beat.at,
            strength,
            downbeat: beat.downbeat,
            source,
        };
        self.next_id += 1;
        self.beats = [Some(sounded), self.beats[0], self.beats[1]];
    }
}

/// The beat a frame of the server announces.
fn announced(frame: &Frame) -> Option<Coming> {
    match frame.data {
        Data::Beat { downbeat } => Some(Coming {
            at: frame
                .at
                .checked_sub(Duration::from_millis(BEAT_LEAD_MS))
                .unwrap_or(frame.at),
            downbeat,
        }),
        _ => None,
    }
}

/// Something struck, and how hard (0 to 1).
enum Struck {
    Peak(f32),
    Onset(f32, Band),
}

/// The hit in a frame: one of the server's peaks, or an onset strong enough to count.
fn hit(frame: &Frame) -> Option<Struck> {
    match frame.data {
        // The server's peaks are small numbers: half of those on a beat are below a fifth of the
        // range. The root spreads them out.
        Data::Peak(strength) => Some(Struck::Peak((f32::from(strength) / 255.0).sqrt())),
        Data::Onset { strength, band } if strength >= MIN_STRENGTH => {
            Some(Struck::Onset(strength, band))
        }
        _ => None,
    }
}

/// A level of the wire, 0 to 1.
fn share(level: u16) -> f32 {
    f32::from(level) / 65_535.0
}

/// The seconds from `from` to `to`, 0 if `to` is earlier.
fn secs(from: Instant, to: Instant) -> f32 {
    to.saturating_duration_since(from).as_secs_f32()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::react::LEAD;
    use crate::viz::Batch;

    const STEP_MS: u64 = 16;

    /// A beat that sounded, as seen from outside: when, and what the facts said of it.
    #[derive(Debug, Clone, Copy, PartialEq)]
    struct Heard {
        ms: f32,
        beat: Beat,
        source: Source,
    }

    /// `Music` behind a queue, as the screen feeds it, on a clock of its own.
    struct Rig {
        base: Instant,
        ms: u64,
        queue: Queue,
        music: Music,
        facts: Facts,
        heard: Vec<Heard>,
        /// The daemon's pulse: a beat of its grid (ms), its period and whether it is locked.
        pulse: Option<(u64, u64, bool)>,
        /// When `next` said the next beat would be, step by step: (ms of the step, ms of the beat).
        said: Vec<(f32, f32)>,
        playing: bool,
    }

    impl Rig {
        fn new() -> Self {
            let base = Instant::now() + Duration::from_secs(10);
            let queue = Queue::default();
            let mut music = Music::new(base);
            let facts = music.step(base, true, &queue);
            Self {
                base,
                ms: 0,
                queue,
                music,
                facts,
                heard: Vec::new(),
                pulse: None,
                said: Vec::new(),
                playing: true,
            }
        }

        /// An event that arrives now.
        fn send(&mut self, json: &str) {
            let at = self.base + Duration::from_millis(self.ms);
            self.queue
                .apply(Batch::parse(json, at).expect("a viz event"));
        }

        /// Beats heard at `at` (ms on the rig's clock), every `one`th from the first a one.
        fn beats(&mut self, at: &[u64], one: usize) {
            let list: Vec<String> = at
                .iter()
                .enumerate()
                .map(|(i, at)| {
                    let downbeat = one > 0 && i % one == 0;
                    let in_ms = *at as i64 - self.ms as i64;
                    format!(r#"{{"in_ms":{in_ms},"downbeat":{downbeat}}}"#)
                })
                .collect();
            self.send(&format!(r#"{{"beats":[{}]}}"#, list.join(",")));
        }

        /// The daemon's estimate as of now, if it has one: about four a second.
        fn send_pulse(&mut self) {
            let Some((on, period, locked)) = self.pulse else {
                return;
            };
            let ahead = period - (self.ms + period - on % period) % period;
            self.send(&format!(
                r#"{{"pulse":{{"period_ms":{period},"phase_in_ms":{ahead},"confidence":0.85,"locked":{locked}}}}}"#
            ));
        }

        /// The gaps between the beats heard from `from` on, in ms.
        fn gaps(&self, from: f32) -> Vec<f32> {
            let at: Vec<f32> = self.heard.iter().map(|h| h.ms).collect();
            at.windows(2)
                .filter(|pair| pair[0] >= from)
                .map(|pair| pair[1] - pair[0])
                .collect()
        }

        /// One step to `ms`.
        fn jump(&mut self, ms: u64) -> Facts {
            self.ms = ms;
            let now = self.base + Duration::from_millis(ms);
            self.music.push(self.queue.take_due(now + LEAD));
            // The facts before a beat name its source, those after it the source of the next.
            let source = self.facts.source;
            self.facts = self.music.step(now, self.playing, &self.queue);
            if let Some(next) = self.facts.next {
                self.said.push((ms as f32, ms as f32 + next.ahead * 1000.0));
            }
            let last = self.heard.last().map(|h| h.beat.id);
            for beat in self.facts.beats.iter().rev().flatten() {
                if last.is_none_or(|last| beat.id > last) {
                    self.heard.push(Heard {
                        ms: ms as f32 - beat.age * 1000.0,
                        beat: *beat,
                        source,
                    });
                }
            }
            self.facts
        }

        /// Steps as the screen does, up to `ms`.
        fn run_to(&mut self, ms: u64) -> Facts {
            while self.ms + STEP_MS < ms {
                self.jump(self.ms + STEP_MS);
                if self.ms % 256 < STEP_MS {
                    self.send_pulse();
                }
            }
            self.jump(ms)
        }
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.002
    }

    #[test]
    fn every_server_beat_appears_exactly_once() {
        let mut rig = Rig::new();
        let want: Vec<u64> = (1..=20).map(|k| k * 500).collect();
        // Sent in batches of a second, three seconds ahead.
        for second in 0..12 {
            let (from, to) = (second * 1_000, second * 1_000 + 1_000);
            let part: Vec<u64> = want
                .iter()
                .copied()
                .filter(|at| (from..to).contains(at))
                .collect();
            rig.beats(&part, 0);
            rig.run_to((second * 1_000).saturating_sub(2_000).max(rig.ms + 16));
        }
        rig.run_to(10_300);
        let got: Vec<u64> = rig.heard.iter().map(|h| h.ms.round() as u64).collect();
        assert_eq!(got, want);
        for pair in rig.heard.windows(2) {
            assert_eq!(pair[1].beat.id, pair[0].beat.id + 1);
        }
        assert!(rig.heard.iter().all(|h| h.source == Source::Server));
        assert_eq!(rig.facts.confidence, 1.0);
    }

    #[test]
    fn ages_only_grow() {
        let mut rig = Rig::new();
        rig.beats(&[500, 1_000, 1_500, 2_000], 0);
        let mut before = rig.facts;
        while rig.ms < 2_400 {
            let facts = rig.jump(rig.ms + STEP_MS);
            if let (Some(old), Some(new)) = (before.beats[0], facts.beats[0]) {
                if old.id == new.id {
                    assert!(new.age > old.age, "{old:?} {new:?}");
                } else {
                    assert_eq!(facts.beats[1].map(|b| b.id), Some(old.id));
                }
            }
            before = facts;
        }
        let ages = before.beats.map(|b| b.expect("three beats").age);
        assert!(near(ages[1], ages[0] + 0.5) && near(ages[2], ages[0] + 1.0));
    }

    #[test]
    fn the_next_beat_is_seen_from_the_queue_until_it_sounds() {
        let mut rig = Rig::new();
        rig.beats(&[2_900, 3_500], 1);
        rig.beats(&[3_200], 0);
        let next = rig.run_to(100).next.expect("a beat ahead");
        assert!(near(next.ahead, 2.8) && next.downbeat, "{next:?}");
        // 20 ms before it, it has left the queue.
        let next = rig.run_to(2_880).next.expect("still ahead");
        assert!(near(next.ahead, 0.02) && next.downbeat, "{next:?}");
        let facts = rig.run_to(2_900);
        let beat = facts.beats[0].expect("it sounds exactly at its time");
        assert!(near(beat.age, 0.0) && beat.downbeat, "{beat:?}");
        let next = facts.next.expect("the one after");
        assert!(near(next.ahead, 0.3) && !next.downbeat, "{next:?}");
    }

    #[test]
    fn two_server_beats_closer_than_a_quarter_second_are_one() {
        let mut rig = Rig::new();
        rig.beats(&[1_000, 1_249, 1_500, 1_750], 0);
        rig.run_to(2_000);
        let got: Vec<f32> = rig.heard.iter().map(|h| h.ms.round()).collect();
        assert_eq!(got, vec![1_000.0, 1_500.0, 1_750.0]);
    }

    #[test]
    fn a_stall_loses_no_server_beat() {
        let mut rig = Rig::new();
        let at: Vec<u64> = (1..=8).map(|k| k * 500).collect();
        rig.beats(&at, 0);
        let before = rig.run_to(1_100).beats[0].expect("a beat").id;
        let after = rig.jump(3_100).beats;
        assert_eq!(after[0].expect("a beat").id, before + 4);
        assert!(near(after[0].unwrap().age, 0.1) && near(after[2].unwrap().age, 1.1));
    }

    #[test]
    fn a_clear_from_a_moment_takes_the_beat_out_of_next() {
        let mut rig = Rig::new();
        rig.beats(&[500, 1_000], 0);
        assert!(rig.run_to(100).next.is_some());
        rig.send(r#"{"clear":{"from_in_ms":600}}"#);
        assert!(near(rig.run_to(200).next.expect("the kept one").ahead, 0.3));
        assert_eq!(rig.run_to(600).next, None);
        rig.run_to(1_600);
        assert_eq!(rig.heard.len(), 1);
    }

    #[test]
    fn without_downbeats_the_facts_say_so() {
        let layout = |downbeats: bool| {
            format!(
                r#"{{"stream":{{"beat":true,"downbeats":{downbeats},"loudness":false,"f_peak":false,"peak":false,"spectrum":0}}}}"#
            )
        };
        let mut rig = Rig::new();
        assert!(!rig.run_to(50).downbeats, "no stream yet");
        rig.send(&layout(false));
        assert!(!rig.run_to(100).downbeats);
        rig.send(&layout(true));
        assert!(rig.run_to(150).downbeats);
    }

    /// One beat at 1 s with `extra` frames, sent 900 ms ahead: its strength as `next` (300 ms
    /// before) and as it sounded.
    fn strength(extra: &str) -> (f32, f32) {
        let mut rig = Rig::new();
        rig.run_to(100);
        rig.beats(&[1_000], 0);
        rig.send(extra);
        let next = rig.run_to(700).next.expect("a beat ahead").strength;
        let sounded = rig.run_to(1_010).beats[0].expect("a beat").strength;
        (next, sounded)
    }

    #[test]
    fn the_peak_near_a_beat_is_its_strength() {
        assert_eq!(
            strength(r#"{"peaks":[{"in_ms":960,"strength":255}]}"#),
            (1.0, 1.0)
        );
        let (_, got) = strength(
            r#"{"peaks":[{"in_ms":850,"strength":64},{"in_ms":910,"strength":9}],
                "onsets":[{"in_ms":900,"strength":0.9,"band":"low"}]}"#,
        );
        let want = (64.0_f32 / 255.0).sqrt();
        assert!((got - want).abs() < 1e-6, "the stronger peak wins: {got}");
        // 61 ms off on either side is another hit.
        for in_ms in [839, 961] {
            let peak = format!(r#"{{"peaks":[{{"in_ms":{in_ms},"strength":255}}]}}"#);
            assert_eq!(strength(&peak).1, NO_STRENGTH, "{in_ms}");
        }
    }

    #[test]
    fn without_a_peak_the_low_onset_counts() {
        let onset = |in_ms: u32, strength: f32, band: &str| {
            format!(r#"{{"onsets":[{{"in_ms":{in_ms},"strength":{strength},"band":"{band}"}}]}}"#)
        };
        for in_ms in [840, 900, 960] {
            assert_eq!(strength(&onset(in_ms, 0.75, "low")), (0.75, 0.75));
        }
        for in_ms in [839, 961] {
            assert_eq!(strength(&onset(in_ms, 0.75, "low")).1, NO_STRENGTH);
        }
        assert_eq!(strength(&onset(900, 0.75, "mid")).1, NO_STRENGTH);
        assert_eq!(strength(&onset(900, 0.75, "high")).1, NO_STRENGTH);
        assert_eq!(strength(&onset(900, 0.2, "low")).1, NO_STRENGTH, "too weak");
        assert_eq!(strength(&onset(900, 0.3, "low")).1, 0.3);
    }

    #[test]
    fn without_both_it_is_half() {
        assert_eq!(strength("{}"), (NO_STRENGTH, NO_STRENGTH));
        assert_eq!(NO_STRENGTH, 0.5);
    }

    #[test]
    fn the_next_beats_strength_is_read_ahead() {
        let mut rig = Rig::new();
        rig.beats(&[2_000], 0);
        assert_eq!(rig.run_to(1_000).next.unwrap().strength, NO_STRENGTH);
        rig.run_to(1_600);
        rig.send(r#"{"onsets":[{"in_ms":390,"strength":0.8,"band":"low"}]}"#);
        assert_eq!(rig.run_to(1_616).next.unwrap().strength, 0.8, "queued");
        // The onset (1990 ms) has left the queue, then it has been heard, the beat has not.
        assert_eq!(rig.run_to(1_900).next.unwrap().strength, 0.8, "taken");
        assert_eq!(rig.run_to(1_995).next.unwrap().strength, 0.8, "heard");
        assert_eq!(rig.run_to(2_000).beats[0].unwrap().strength, 0.8);
    }

    #[test]
    fn a_sounded_strength_never_changes() {
        let mut rig = Rig::new();
        rig.beats(&[1_000], 0);
        assert_eq!(rig.run_to(1_010).beats[0].unwrap().strength, NO_STRENGTH);
        rig.send(r#"{"peaks":[{"in_ms":20,"strength":255}]}"#);
        assert_eq!(rig.run_to(1_100).beats[0].unwrap().strength, NO_STRENGTH);
    }

    #[test]
    fn a_beat_that_sounds_late_finds_its_peak() {
        let mut rig = Rig::new();
        rig.beats(&[1_000, 1_500], 0);
        rig.send(r#"{"peaks":[{"in_ms":1000,"strength":255}]}"#);
        rig.run_to(500);
        let beats = rig.jump(3_000).beats;
        assert_eq!(beats[1].unwrap().strength, 1.0);
        assert_eq!(beats[0].unwrap().strength, NO_STRENGTH);
    }

    #[test]
    fn hits_are_not_kept_for_long() {
        let mut rig = Rig::new();
        for _ in 0..40 {
            rig.send(r#"{"peaks":[{"in_ms":200,"strength":9}]}"#);
            rig.run_to(rig.ms + 250);
        }
        assert!(rig.music.hits.len() <= 6, "{}", rig.music.hits.len());
    }

    /// Every `gap` ms from `from` up to `to`.
    fn every(gap: u64, from: u64, to: u64) -> Vec<u64> {
        (0..)
            .map(|k| from + k * gap)
            .take_while(|at| *at < to)
            .collect()
    }

    /// Every gap lies between `low` and `high` ms, give or take one.
    fn assert_gaps(rig: &Rig, low: f32, high: f32, what: &str) {
        let gaps = rig.gaps(0.0);
        assert!(gaps.len() > 4, "{what}: {gaps:?}");
        let off: Vec<_> = rig
            .heard
            .windows(2)
            .filter(|p| !(low - 1.0..=high + 1.0).contains(&(p[1].ms - p[0].ms)))
            .collect();
        assert!(off.is_empty(), "{what}: {off:?}");
    }

    /// A pulse of 500 ms all the time; the server's beats at every offset to it.
    const OFFSETS: [u64; 8] = [0, 60, 120, 130, 170, 250, 400, 490];

    #[test]
    fn a_locked_pulse_gives_beats_on_its_grid() {
        let mut rig = Rig::new();
        rig.pulse = Some((300, 500, true));
        let facts = rig.run_to(5_000);
        assert_eq!(facts.source, Source::Pulse);
        assert_eq!(facts.confidence, 0.85);
        assert!(near(facts.next.expect("a next beat").ahead, 0.3));
        assert!(!facts.next.unwrap().downbeat);
        assert!(near(facts.beats[0].expect("a beat").age, 0.2));
        // Locked from its first message at 256 ms on: the beats of 300 to 4800 ms.
        let got: Vec<u64> = rig.heard.iter().map(|h| h.ms.round() as u64).collect();
        assert_eq!(got, every(500, 300, 5_000));
    }

    #[test]
    fn an_unlocked_pulse_leaves_the_onsets() {
        let mut rig = Rig::new();
        rig.pulse = Some((300, 500, false));
        for _ in 0..30 {
            rig.send(r#"{"onsets":[{"in_ms":400,"strength":0.8,"band":"mid"}]}"#);
            rig.run_to(rig.ms + 400);
        }
        assert_eq!(rig.facts.source, Source::Onsets);
        assert!(rig.facts.confidence > 0.8, "{}", rig.facts.confidence);
        assert_eq!((rig.facts.beats[0], rig.facts.next), (None, None));
        // Weak onsets are no music with a pulse.
        let mut rig = Rig::new();
        for _ in 0..30 {
            rig.send(r#"{"onsets":[{"in_ms":400,"strength":0.2,"band":"mid"}]}"#);
            rig.run_to(rig.ms + 400);
        }
        assert_eq!(rig.facts.confidence, 0.0);
    }

    #[test]
    fn a_lost_lock_ends_the_beats_and_keeps_those_that_sounded() {
        let mut rig = Rig::new();
        rig.pulse = Some((300, 500, true));
        let before = rig.run_to(3_000).beats[0].unwrap().id;
        rig.pulse = Some((300, 500, false));
        let facts = rig.run_to(5_000);
        assert_eq!((facts.source, facts.next), (Source::Onsets, None));
        assert_eq!(facts.beats[0].unwrap().id, before);
        rig.pulse = Some((300, 500, true));
        assert_eq!(rig.run_to(7_000).source, Source::Pulse);
        // The beats of the time without a lock do not come late.
        let late = rig
            .heard
            .iter()
            .find(|h| (2_900.0..5_000.0).contains(&h.ms));
        assert_eq!(late, None);
    }

    #[test]
    fn server_beats_that_start_double_and_lose_nothing() {
        for offset in OFFSETS {
            let mut rig = Rig::new();
            rig.pulse = Some((500, 500, true));
            rig.run_to(5_000);
            assert_eq!(rig.facts.source, Source::Pulse);
            let server = every(500, 7_900 + offset, 12_000);
            rig.beats(&server, 4);
            rig.run_to(11_000);
            assert_eq!(rig.facts.source, Source::Server);
            assert_gaps(&rig, 250.0, 750.0, &format!("offset {offset}"));
            // All of the server's beats sounded, with their ones.
            let first = (7_890 + offset) as f32;
            let got: Vec<_> = rig.heard.iter().filter(|h| h.ms > first).collect();
            let ones = got.iter().filter(|h| h.beat.downbeat).count();
            assert_eq!(got.len(), server.iter().filter(|at| **at <= 11_000).count());
            assert_eq!(ones, got.len().div_ceil(4), "offset {offset}");
        }
    }

    #[test]
    fn the_pulse_takes_over_when_the_server_beats_stop() {
        for offset in OFFSETS {
            let mut rig = Rig::new();
            rig.pulse = Some((500, 500, true));
            rig.beats(&every(500, 1_000 + offset, 4_000), 0);
            rig.run_to(3_000);
            assert_eq!(rig.facts.source, Source::Server);
            // Four bars without a beat of the server, then it goes on.
            rig.run_to(9_000);
            assert_eq!(rig.facts.source, Source::Pulse);
            rig.beats(&every(500, 11_900 + offset, 15_000), 0);
            rig.run_to(14_000);
            assert_eq!(rig.facts.source, Source::Server);
            assert_gaps(&rig, 250.0, 875.0, &format!("offset {offset}"));
            let handed = handed_over(&rig);
            assert!(
                handed.len() == 1 && handed[0] >= 374.0,
                "{offset}: {handed:?}"
            );
        }
    }

    /// The gaps from a beat of the server to the pulse's beat after it.
    fn handed_over(rig: &Rig) -> Vec<f32> {
        rig.heard
            .windows(2)
            .filter(|p| (p[0].source, p[1].source) == (Source::Server, Source::Pulse))
            .map(|p| p[1].ms - p[0].ms)
            .collect()
    }

    #[test]
    fn a_gap_of_the_server_in_the_queue_ahead_is_filled_by_the_pulse() {
        for offset in OFFSETS {
            let mut rig = Rig::new();
            rig.pulse = Some((500, 500, true));
            let mut server = every(500, 1_000 + offset, 3_000 + offset);
            server.extend(every(500, 5_000 + offset, 8_000));
            rig.beats(&server, 0);
            rig.run_to(7_000);
            assert_gaps(&rig, 250.0, 875.0, &format!("offset {offset}"));
            let handed = handed_over(&rig);
            assert!(
                handed.len() == 1 && handed[0] >= 374.0,
                "{offset}: {handed:?}"
            );
        }
    }

    #[test]
    fn the_wait_for_the_pulse_follows_the_servers_tempo() {
        // 400 ms after the last beat are 0.8 of the interval the module starts with, but not of
        // this one: the pulse waits for its next beat.
        let mut rig = Rig::new();
        rig.pulse = Some((400, 600, true));
        let server = every(600, 1_200, 5_000);
        rig.beats(&server, 0);
        rig.run_to(7_000);
        assert_eq!(handed_over(&rig), vec![1_000.0]);
        // Slow beats may miss one, too.
        let mut rig = Rig::new();
        rig.pulse = Some((600, 600, true));
        rig.beats(&[1_200, 2_400, 3_600], 0);
        rig.run_to(3_000);
        rig.beats(&[6_000, 7_200], 0);
        rig.run_to(7_000);
        assert_eq!(rig.gaps(3_500.0), vec![2_400.0]);
        // A break is no interval: after it the old one still counts.
        let mut rig = Rig::new();
        rig.beats(&[1_000, 1_500, 4_000], 0);
        rig.run_to(4_100);
        rig.pulse = Some((350, 500, true));
        assert_eq!(rig.run_to(5_500).source, Source::Pulse);
    }

    #[test]
    fn the_pulse_does_not_fill_slow_server_beats() {
        for offset in OFFSETS {
            let mut rig = Rig::new();
            rig.pulse = Some((500, 500, true));
            rig.run_to(2_000);
            rig.beats(&every(1_000, 4_500 + offset, 12_000), 0);
            rig.run_to(11_000);
            let gaps = rig.gaps(4_490.0 + offset as f32);
            let even = gaps.iter().all(|gap| near(*gap / 1_000.0, 1.0));
            assert!(gaps.len() > 4 && even, "{offset}: {gaps:?}");
        }
    }

    #[test]
    fn without_a_pulse_the_source_ends_soon_after_the_servers_last_beat() {
        let mut rig = Rig::new();
        rig.beats(&every(500, 1_000, 3_001), 0);
        assert_eq!(rig.run_to(3_350).source, Source::Server);
        assert_eq!(rig.run_to(3_400).source, Source::Onsets);
    }

    #[test]
    fn fast_server_beats_all_sound_whatever_the_pulse() {
        let mut rig = Rig::new();
        rig.pulse = Some((600, 600, true));
        rig.beats(&every(270, 1_200, 4_000), 0);
        rig.run_to(3_000);
        let gaps = rig.gaps(1_190.0);
        assert!(
            gaps.len() > 4 && gaps.iter().all(|gap| near(*gap / 1_000.0, 0.27)),
            "{gaps:?}"
        );
    }

    #[test]
    fn a_single_missing_server_beat_is_not_filled() {
        let mut rig = Rig::new();
        rig.pulse = Some((500, 500, true));
        rig.beats(&[1_000, 1_500, 2_000, 3_000, 3_500], 0);
        rig.run_to(3_200);
        let got: Vec<f32> = rig.gaps(900.0).iter().map(|gap| gap.round()).collect();
        assert_eq!(got, vec![500.0, 500.0, 1_000.0]);
    }

    #[test]
    fn a_late_server_beat_near_a_pulse_beat_is_the_same_beat() {
        let mut rig = Rig::new();
        rig.pulse = Some((500, 500, true));
        rig.run_to(5_050);
        let id = rig.facts.beats[0].unwrap().id;
        rig.beats(&every(500, 5_100, 8_000), 1);
        let facts = rig.run_to(5_300);
        assert_eq!(facts.beats[0].unwrap().id, id, "5000 and 5100 are one");
        assert!(!facts.beats[0].unwrap().downbeat, "it does not change");
        assert!(near(facts.next.unwrap().ahead, 0.3));
        assert_eq!(facts.source, Source::Server);
    }

    #[test]
    fn next_names_the_beat_that_sounds() {
        for offset in OFFSETS {
            let mut rig = Rig::new();
            rig.pulse = Some((500, 500, true));
            rig.run_to(1_000);
            rig.beats(&every(500, 3_900 + offset, 8_000), 0);
            rig.run_to(12_000);
            for beat in rig.heard.iter().filter(|h| h.ms > 1_000.0) {
                let &(_, said) = rig
                    .said
                    .iter()
                    .rev()
                    .find(|(ms, _)| *ms <= beat.ms - 100.0)
                    .expect("a word before it");
                assert!((said - beat.ms).abs() < 25.0, "{offset}: {said} {beat:?}");
            }
        }
    }

    #[test]
    fn a_change_of_source_never_moves_a_sounded_beat() {
        let mut rig = Rig::new();
        rig.pulse = Some((500, 500, true));
        rig.run_to(1_000);
        rig.beats(&every(500, 3_120, 6_000), 4);
        let mut known: Vec<(Beat, f32)> = Vec::new();
        while rig.ms < 8_000 {
            let facts = rig.run_to(rig.ms + STEP_MS + 1);
            for beat in facts.beats.iter().flatten() {
                let at = rig.ms as f32 - beat.age * 1000.0;
                match known.iter().find(|(old, _)| old.id == beat.id) {
                    Some((old, was)) => {
                        assert!((at - was).abs() < 0.1, "{old:?} {beat:?}");
                        assert_eq!((old.strength, old.downbeat), (beat.strength, beat.downbeat));
                    }
                    None => known.push((*beat, at)),
                }
            }
        }
        assert!(known.len() > 12);
    }

    #[test]
    fn a_stall_gives_one_pulse_beat_not_a_burst() {
        let mut rig = Rig::new();
        rig.pulse = Some((500, 500, true));
        let before = rig.run_to(2_100).beats[0].unwrap().id;
        let facts = rig.jump(4_100);
        let beat = facts.beats[0].unwrap();
        assert_eq!(beat.id, before + 1);
        assert!(near(beat.age, 0.1), "{beat:?}");
        assert!(near(facts.next.unwrap().ahead, 0.4));
    }

    /// Sends the same `frames` (their `in_ms` is 0) every 32 ms up to `ms`.
    fn stream(rig: &mut Rig, frames: &str, ms: u64) -> Facts {
        while rig.ms < ms {
            rig.send(frames);
            rig.run_to(rig.ms + 32);
        }
        rig.facts
    }

    fn loud(level: f32) -> String {
        let level = (level * 65_535.0) as u16;
        format!(r#"{{"loudness":[{{"in_ms":0,"level":{level}}}]}}"#)
    }

    #[test]
    fn each_band_keeps_its_last_onset_and_its_age() {
        let mut rig = Rig::new();
        rig.send(
            r#"{"onsets":[{"in_ms":400,"strength":0.9,"band":"low"},
                {"in_ms":600,"strength":0.5,"band":"low"},
                {"in_ms":700,"strength":0.7,"band":"high"},
                {"in_ms":800,"strength":0.1,"band":"mid"}]}"#,
        );
        assert_eq!(rig.run_to(399).onsets, [None; 3]);
        let low = rig.run_to(500).onsets[0].expect("a low one");
        assert!(near(low.age, 0.1) && low.strength == 0.9, "{low:?}");
        let [low, mid, high] = rig.run_to(1_000).onsets;
        assert!(near(low.unwrap().age, 0.4) && low.unwrap().strength == 0.5);
        assert_eq!(mid, None, "too weak");
        assert!(near(high.unwrap().age, 0.3) && high.unwrap().strength == 0.7);
    }

    #[test]
    fn the_levels_are_the_newest_spectrum_and_fall_when_it_stops() {
        let mut rig = Rig::new();
        let bins: Vec<String> = (0..BANDS).map(|b| (b * 3_000).to_string()).collect();
        let frame = format!(
            r#"{{"spectrum":[{{"in_ms":500,"bins":[{}]}}]}}"#,
            bins.join(",")
        );
        rig.send(&frame);
        assert_eq!(rig.run_to(499).levels, [0.0; BANDS], "not yet heard");
        let levels = rig.run_to(501).levels;
        for (band, level) in levels.iter().enumerate() {
            let want = band as f32 * 3_000.0 / 65_535.0;
            assert!((level - want).abs() < 0.001, "{band}: {level}");
        }
        assert_eq!(rig.run_to(800).levels, levels, "300 ms are no silence");
        assert_eq!(rig.run_to(801).levels, [0.0; BANDS]);
        // A server with half as many bins fills the bands in pairs, the top one never over 1.
        rig.send(r#"{"spectrum":[{"in_ms":0,"bins":[0,65535,0,0,0,0,0,65535]}]}"#);
        let levels = rig.run_to(820).levels;
        assert!(levels[2] > 0.9 && levels[3] > 0.9 && levels[4] == 0.0);
        assert!(levels[15] > 0.9 && levels.iter().all(|level| *level <= 1.0));
        // No bins at all are silence.
        rig.send(r#"{"spectrum":[{"in_ms":0,"bins":[]}]}"#);
        assert_eq!(rig.run_to(840).levels, [0.0; BANDS]);
    }

    #[test]
    fn a_server_that_is_too_loud_in_a_band_is_calibrated() {
        let mut rig = Rig::new();
        let frame = r#"{"spectrum":[{"in_ms":0,"bins":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,60000]}]}"#;
        let first = stream(&mut rig, frame, 64).levels[15];
        let later = stream(&mut rig, frame, 60_000).levels[15];
        assert!(later < first * 0.8, "{first} {later}");
    }

    #[test]
    fn the_dominant_frequency_is_heard_and_goes() {
        let mut rig = Rig::new();
        assert_eq!(rig.facts.f_peak.amplitude, 0.0);
        rig.send(r#"{"f_peak":[{"in_ms":100,"hz":440,"amp":32768}]}"#);
        let f_peak = rig.run_to(100).f_peak;
        assert_eq!(f_peak.hz, 440.0);
        assert!((f_peak.amplitude - 0.5).abs() < 0.001);
        assert_eq!(rig.run_to(400).f_peak, f_peak);
        // Its place stays, so what is drawn there can go where it is.
        let f_peak = rig.run_to(401).f_peak;
        assert_eq!((f_peak.hz, f_peak.amplitude), (440.0, 0.0));
        rig.send(r#"{"f_peak":[{"in_ms":0,"hz":0,"amp":32768}]}"#);
        let f_peak = rig.run_to(420).f_peak;
        assert_eq!((f_peak.hz, f_peak.amplitude), (440.0, 0.0), "none");
    }

    #[test]
    fn the_loudness_sits_in_the_streams_range() {
        let mut rig = Rig::new();
        let range = calib::Loudness::new();
        rig.send(&loud(0.63));
        let loudness = rig.run_to(16).loudness;
        assert!((loudness - range.level(0.63)).abs() < 0.01, "{loudness}");
        assert_eq!(rig.run_to(400).loudness, 0.0, "silent");
        // The range closes in on a stream that keeps one level, over minutes.
        let first = stream(&mut rig, &loud(0.75), 500).loudness;
        let later = stream(&mut rig, &loud(0.75), 120_000).loudness;
        assert!(later > first + 0.05, "{first} {later}");
    }

    #[test]
    fn a_second_of_quiet_closes_the_gate() {
        let mut rig = Rig::new();
        assert!(rig.facts.gate, "open before anything is known");
        assert!(stream(&mut rig, &loud(0.6), 1_000).gate);
        assert!(stream(&mut rig, &loud(0.1), 1_900).gate, "not yet");
        assert!(!stream(&mut rig, &loud(0.1), 2_200).gate);
        assert!(stream(&mut rig, &loud(0.6), 2_250).gate, "at once");
    }

    #[test]
    fn the_energy_rises_faster_than_it_falls() {
        let mut rig = Rig::new();
        let full = loud(1.0);
        let one = stream(&mut rig, &full, 1_000).energy;
        assert!((0.4..0.65).contains(&one), "{one}");
        let four = stream(&mut rig, &full, 4_000).energy;
        assert!((0.93..0.97).contains(&four), "{four}");
        let full = stream(&mut rig, &full, 12_000).energy;
        assert!(full > 0.99);
        let falling = rig.run_to(16_300).energy;
        assert!((0.3..0.45).contains(&falling), "{falling}");
        let gone = rig.run_to(24_300).energy;
        assert!((0.03..0.07).contains(&gone), "{gone}");
        // A frame that comes late does not make it jump.
        let before = stream(&mut rig, &loud(1.0), 24_400).energy;
        rig.send(&loud(1.0));
        let after = rig.jump(34_400).energy;
        assert!(after - before < 0.1, "{before} {after}");
    }

    /// A rig in the middle of a song with everything in it, at 5 s.
    fn in_full_swing() -> Rig {
        let mut rig = Rig::new();
        rig.pulse = Some((500, 500, true));
        rig.send(
            r#"{"stream":{"beat":true,"downbeats":true,"loudness":true,"f_peak":true,"peak":false,"spectrum":16}}"#,
        );
        rig.beats(&every(500, 1_000, 8_000), 4);
        while rig.ms < 5_000 {
            rig.send(&loud(0.7));
            rig.send(
                r#"{"spectrum":[{"in_ms":0,"bins":[40000]}],"f_peak":[{"in_ms":0,"hz":440,"amp":40000}],
                    "onsets":[{"in_ms":100,"strength":0.9,"band":"low"}]}"#,
            );
            rig.run_to(rig.ms + 40);
        }
        let f = rig.facts;
        assert!(f.beats[2].is_some() && f.next.is_some() && f.onsets[0].is_some());
        assert!(f.loudness > 0.0 && f.energy > 0.3 && f.levels[0] > 0.0);
        assert!(f.f_peak.amplitude > 0.0);
        rig
    }

    /// Nothing is known but what the stream says of itself.
    fn assert_forgotten(facts: Facts) {
        assert_eq!((facts.source, facts.confidence), (Source::Onsets, 0.0));
        assert_eq!((facts.beats, facts.next), ([None; 3], None));
        assert_eq!((facts.onsets, facts.levels), ([None; 3], [0.0; BANDS]));
        assert_eq!(facts.loudness, 0.0);
        assert_eq!(facts.f_peak.amplitude, 0.0);
        assert!(facts.gate && facts.downbeats);
    }

    #[test]
    fn a_pause_forgets_everything_but_the_ids() {
        let mut rig = in_full_swing();
        let id = rig.facts.beats[0].unwrap().id;
        // The queue still holds beats: none sounds while nothing plays.
        rig.playing = false;
        rig.pulse = None;
        assert_forgotten(rig.run_to(5_016));
        assert_forgotten(rig.run_to(6_100));
        rig.playing = true;
        let beat = rig.run_to(6_600).beats[0].expect("the beat of 6.5 s");
        assert_eq!(beat.id, id + 1, "ids go on");
        assert!(near(beat.age, 0.1));
        assert_eq!(rig.facts.beats[1], None);
    }

    #[test]
    fn a_clear_forgets_everything_but_the_ids_and_the_range() {
        let mut rig = in_full_swing();
        let id = rig.facts.beats[0].unwrap().id;
        let range = rig.music.calibration.range;
        assert_ne!(range, calib::Loudness::new());
        rig.pulse = None;
        rig.send(r#"{"clear":"all"}"#);
        rig.music.clear();
        assert_forgotten(rig.jump(5_056));
        assert_eq!(rig.music.calibration.range, range);
        rig.beats(&[5_600, 6_100], 0);
        let facts = rig.run_to(5_700);
        assert_eq!(facts.beats[0].unwrap().id, id + 1);
        assert_eq!(facts.beats[1], None);
    }

    #[test]
    fn the_slow_energy_goes_on_through_a_clear_and_a_pause() {
        // A seek clears the music; the hand's colour must not drop with it.
        let mut rig = in_full_swing();
        let before = rig.facts.energy;
        rig.send(r#"{"clear":"all"}"#);
        rig.music.clear();
        let after = rig.jump(5_056).energy;
        assert!((before - after).abs() < 0.05, "{before} {after}");
        // Paused, nothing is heard: it falls as the energy falls, over seconds.
        rig.playing = false;
        let paused = rig.run_to(6_056).energy;
        assert!(paused < after && paused > after * 0.7, "{after} {paused}");
    }

    #[test]
    fn a_new_connection_learns_the_range_anew() {
        let mut rig = in_full_swing();
        assert_ne!(rig.music.calibration.bands, calib::Bands::new());
        rig.music.reset_calibration();
        assert_eq!(rig.music.calibration.range, calib::Loudness::new());
        assert_eq!(rig.music.calibration.bands, calib::Bands::new());
    }

    #[test]
    fn the_quiet_before_a_clear_says_nothing_about_what_follows() {
        let mut rig = Rig::new();
        assert!(!stream(&mut rig, &loud(0.1), 2_000).gate);
        rig.music.clear();
        assert!(rig.run_to(rig.ms + 16).gate);
    }

    /// The made-up recording through the queue, with the clears of the screen; the facts every
    /// 4 ms, with their time.
    fn session() -> Vec<(u64, Facts)> {
        let text = include_str!("../fixtures/session/events.jsonl");
        let mut rig = Rig::new();
        let (mut out, mut title) = (Vec::new(), None);
        let mut lines = crate::session::lines(text).into_iter().peekable();
        while lines.peek().is_some() {
            while let Some(line) = lines.next_if(|line| line.t_ms <= rig.ms as f64) {
                if line.name == "status" {
                    let new = line.data["title"].as_str().map(str::to_owned);
                    if title.replace(new.clone()).is_some_and(|old| old != new) {
                        rig.music.clear();
                    }
                } else {
                    if line.data["clear"] == "all" {
                        rig.music.clear();
                    }
                    rig.send(&line.data.to_string());
                }
            }
            out.push((rig.ms, rig.jump(rig.ms + 4)));
        }
        out.iter().map(|(ms, facts)| (ms + 4, *facts)).collect()
    }

    #[test]
    fn the_made_up_session_gives_the_expected_facts() {
        let session = session();
        let at = |ms: u64| session.iter().find(|(at, _)| *at == ms).expect("a step").1;

        // A first play before the lock.
        let facts = at(3_000);
        assert_eq!(facts.source, Source::Onsets);
        assert_eq!((facts.beats, facts.next), ([None; 3], None));
        assert_eq!(facts.onsets[0].expect("a kick").strength, 0.8);
        assert!(facts.gate && !facts.downbeats && facts.levels[0] > facts.levels[15]);

        // The pulse has locked: 112 BPM from 0.4 s on, so 9.5071 s was beat 17.
        let facts = at(10_000);
        assert_eq!((facts.source, facts.confidence), (Source::Pulse, 0.85));
        let beats = facts.beats.map(|b| b.expect("three beats"));
        assert!((beats[0].age - 0.493).abs() < 0.01, "{beats:?}");
        assert!((beats[2].age - beats[0].age - 2.0 * 0.5357).abs() < 0.01);
        assert!(beats.iter().all(|b| b.strength == 0.8 && !b.downbeat));
        assert!((facts.next.unwrap().ahead - 0.043).abs() < 0.01);

        // The second track: nothing of the first one is left before its first beat.
        let facts = at(14_100);
        assert_eq!((facts.source, facts.beats), (Source::Server, [None; 3]));
        assert!(facts.downbeats && facts.next.unwrap().downbeat);

        // Its beats are known: every 0.6 s from 14.2 s on, every fourth a one.
        let facts = at(20_000);
        assert_eq!((facts.source, facts.confidence), (Source::Server, 1.0));
        let beats = facts.beats.map(|b| b.expect("three beats"));
        assert!(near(beats[0].age, 0.4) && near(beats[1].age, 1.0));
        assert_eq!(beats.map(|b| b.downbeat), [false, true, false]);
        let next = facts.next.expect("a beat ahead");
        assert!(near(next.ahead, 0.2) && !next.downbeat);
        assert_eq!((beats[0].strength, next.strength), (0.8, 0.8));
        assert!(facts.energy > 0.2 && facts.f_peak.hz > 70.0);
    }

    #[test]
    fn the_made_up_session_sounds_every_beat_once() {
        let mut heard: Vec<(u64, f32)> = Vec::new();
        for (ms, facts) in session() {
            for beat in facts.beats.iter().rev().flatten() {
                if heard.last().is_none_or(|(id, _)| beat.id > *id) {
                    heard.push((beat.id, ms as f32 - beat.age * 1_000.0));
                }
            }
        }
        let ids: Vec<u64> = heard.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, (0..heard.len() as u64).collect::<Vec<_>>());
        for (track, period) in [(0.0..14_000.0, 535.7), (14_000.0..30_000.0, 600.0)] {
            let at: Vec<f32> = heard
                .iter()
                .map(|(_, ms)| *ms)
                .filter(|ms| track.contains(ms))
                .collect();
            assert!(at.len() > 13, "{at:?}");
            for pair in at.windows(2) {
                assert!((pair[1] - pair[0] - period).abs() < 12.0, "{pair:?}");
            }
        }
    }
}
