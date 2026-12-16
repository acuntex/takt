//! The `viz` event of the daemon: beats, loudness, f_peak, spectrum and peaks, each dated by
//! "in how many milliseconds is it heard", counted from the moment the event was sent. Pure: the
//! client thread parses, the render loop takes what is due.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use serde::Deserialize;

/// How many frames of each type are kept; a daemon far ahead of its time cannot grow the queue.
const CAPACITY: usize = 256;

/// What the server streams right now (`stream` of the event; absent means unchanged).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub struct Stream {
    pub beat: bool,
    pub downbeats: bool,
    pub loudness: bool,
    pub f_peak: bool,
    pub peak: bool,
    /// Number of spectrum bins, 0 when none.
    pub spectrum: u32,
}

/// The band most of an onset's energy was in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Band {
    Low,
    Mid,
    High,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Data {
    Beat {
        downbeat: bool,
    },
    /// 0 is -60 dB or less, 65535 is 0 dB.
    Loudness(u16),
    /// The dominant frequency in hertz (0 for none) and its level.
    FPeak {
        hz: u16,
        amp: u16,
    },
    /// The levels of the display bins, low to high frequency.
    Spectrum(Vec<u16>),
    /// An onset and its strength.
    Peak(u8),
    /// An onset the daemon found in the audio itself (not the server's `Peak`): strength 0 to 1.
    Onset {
        strength: f32,
        band: Band,
    },
    /// The daemon's estimate of the music's pulse, as of the frame's time: when the next beat is
    /// heard, the beat period, how far to believe it (0 to 1) and whether the estimator locked.
    Pulse {
        beat: Instant,
        period_ms: u32,
        confidence: f32,
        locked: bool,
    },
}

impl Data {
    fn kind(&self) -> usize {
        match self {
            Data::Beat { .. } => 0,
            Data::Loudness(_) => 1,
            Data::FPeak { .. } => 2,
            Data::Spectrum(_) => 3,
            Data::Peak(_) => 4,
            Data::Onset { .. } => 5,
            Data::Pulse { .. } => 6,
        }
    }
}

/// A frame and the moment it is heard.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub at: Instant,
    pub data: Data,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clear {
    /// Everything buffered is void.
    All,
    /// Everything due at or after this moment is void.
    From(Instant),
}

/// One `viz` event, read: applied in this order, clear first.
#[derive(Debug, Default, PartialEq)]
pub struct Batch {
    /// `Some(None)` is a stream that ended.
    pub stream: Option<Option<Stream>>,
    pub clear: Option<Clear>,
    pub frames: Vec<Frame>,
}

#[derive(Deserialize)]
struct Raw {
    #[serde(default, deserialize_with = "present")]
    stream: Option<Option<Stream>>,
    clear: Option<RawClear>,
    #[serde(default)]
    beats: Vec<RawBeat>,
    #[serde(default)]
    loudness: Vec<RawLoudness>,
    #[serde(default)]
    f_peak: Vec<RawFPeak>,
    #[serde(default)]
    spectrum: Vec<RawSpectrum>,
    #[serde(default)]
    peaks: Vec<RawPeak>,
    #[serde(default)]
    onsets: Vec<RawOnset>,
    #[serde(default)]
    pulse: Option<RawPulse>,
}

/// Tells an absent field (`None`) from a `null` one (`Some(None)`).
fn present<'de, D>(d: D) -> Result<Option<Option<Stream>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<Stream>::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawClear {
    All(String),
    From { from_in_ms: i64 },
}

#[derive(Deserialize)]
struct RawBeat {
    in_ms: i64,
    downbeat: bool,
}

#[derive(Deserialize)]
struct RawLoudness {
    in_ms: i64,
    level: u16,
}

#[derive(Deserialize)]
struct RawFPeak {
    in_ms: i64,
    hz: u16,
    amp: u16,
}

#[derive(Deserialize)]
struct RawSpectrum {
    in_ms: i64,
    bins: Vec<u16>,
}

#[derive(Deserialize)]
struct RawOnset {
    in_ms: i64,
    strength: f32,
    band: Band,
}

#[derive(Deserialize)]
struct RawPulse {
    period_ms: u32,
    phase_in_ms: i64,
    confidence: f32,
    locked: bool,
}

#[derive(Deserialize)]
struct RawPeak {
    in_ms: i64,
    strength: u8,
}

/// `received` plus `in_ms`, which may be negative (already heard).
fn dated(received: Instant, in_ms: i64) -> Option<Instant> {
    let span = Duration::from_millis(in_ms.unsigned_abs());
    if in_ms >= 0 {
        received.checked_add(span)
    } else {
        received.checked_sub(span)
    }
}

impl Batch {
    /// Reads the data of a `viz` event received at `received`. A frame whose time cannot be
    /// represented is dropped.
    pub fn parse(json: &str, received: Instant) -> Result<Self, String> {
        let raw: Raw = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let clear = match raw.clear {
            None => None,
            Some(RawClear::All(word)) if word == "all" => Some(Clear::All),
            Some(RawClear::All(word)) => return Err(format!("unknown clear {word:?}")),
            Some(RawClear::From { from_in_ms }) => dated(received, from_in_ms).map(Clear::From),
        };
        let mut frames = Vec::new();
        let mut add = |in_ms, data| {
            if let Some(at) = dated(received, in_ms) {
                frames.push(Frame { at, data });
            }
        };
        for b in raw.beats {
            add(
                b.in_ms,
                Data::Beat {
                    downbeat: b.downbeat,
                },
            );
        }
        for l in raw.loudness {
            add(l.in_ms, Data::Loudness(l.level));
        }
        for f in raw.f_peak {
            add(
                f.in_ms,
                Data::FPeak {
                    hz: f.hz,
                    amp: f.amp,
                },
            );
        }
        for s in raw.spectrum {
            add(s.in_ms, Data::Spectrum(s.bins));
        }
        for p in raw.peaks {
            add(p.in_ms, Data::Peak(p.strength));
        }
        for o in raw.onsets {
            // A strength outside 0 to 1 (or not a number) is the daemon's bug: clamp, never trust.
            let strength = if o.strength.is_finite() {
                o.strength.clamp(0.0, 1.0)
            } else {
                0.0
            };
            add(
                o.in_ms,
                Data::Onset {
                    strength,
                    band: o.band,
                },
            );
        }
        if let Some(p) = raw.pulse {
            // Dated now: a pulse has no moment of its own, it says where the beats are.
            if let Some(beat) = dated(received, p.phase_in_ms) {
                add(
                    0,
                    Data::Pulse {
                        beat,
                        period_ms: p.period_ms,
                        confidence: p.confidence,
                        locked: p.locked,
                    },
                );
            }
        }
        Ok(Self {
            stream: raw.stream,
            clear,
            frames,
        })
    }
}

/// The frames that are not yet due, and what the server streams.
#[derive(Default)]
pub struct Queue {
    frames: VecDeque<Frame>,
    stream: Option<Stream>,
}

impl Queue {
    pub fn stream(&self) -> Option<Stream> {
        self.stream
    }

    /// The frames that still wait, in no order.
    pub fn ahead(&self) -> impl Iterator<Item = &Frame> {
        self.frames.iter()
    }

    /// Applies one event: the stream change, then the clear, then its frames.
    pub fn apply(&mut self, batch: Batch) {
        if let Some(stream) = batch.stream {
            self.stream = stream;
        }
        match batch.clear {
            Some(Clear::All) => self.frames.clear(),
            Some(Clear::From(from)) => self.frames.retain(|f| f.at < from),
            None => {}
        }
        for frame in batch.frames {
            let kind = frame.data.kind();
            self.frames.push_back(frame);
            let held = self.frames.iter().filter(|f| f.data.kind() == kind).count();
            if held > CAPACITY {
                if let Some(oldest) = self.frames.iter().position(|f| f.data.kind() == kind) {
                    self.frames.remove(oldest);
                }
            }
        }
    }

    /// Drops the frames still to come; the stream layout stays.
    pub fn flush(&mut self) {
        self.frames.clear();
    }

    /// A new connection: nothing from the old one is valid.
    pub fn reset(&mut self) {
        self.frames.clear();
        self.stream = None;
    }

    /// The frames due at `now`, oldest first, removed from the queue.
    pub fn take_due(&mut self, now: Instant) -> Vec<Frame> {
        let mut due: Vec<Frame> = Vec::new();
        let mut keep = VecDeque::with_capacity(self.frames.len());
        for frame in self.frames.drain(..) {
            if frame.at <= now {
                due.push(frame);
            } else {
                keep.push_back(frame);
            }
        }
        self.frames = keep;
        due.sort_by_key(|f| f.at);
        due
    }

    /// How many frames wait.
    #[cfg(test)]
    fn len(&self) -> usize {
        self.frames.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    #[test]
    fn an_event_is_read_into_dated_frames() {
        let t0 = Instant::now() + Duration::from_secs(10);
        let json = r#"{"beats":[{"in_ms":120,"downbeat":true}],
            "loudness":[{"in_ms":40,"level":30000}],
            "f_peak":[{"in_ms":-30,"hz":440,"amp":900}],
            "spectrum":[{"in_ms":0,"bins":[1,2,3]}],
            "peaks":[{"in_ms":70,"strength":200}]}"#;
        let batch = Batch::parse(json, t0).unwrap();
        assert_eq!(batch.stream, None);
        assert_eq!(batch.clear, None);
        let mut frames = batch.frames;
        frames.sort_by_key(|f| f.at);
        let got: Vec<(Instant, Data)> = frames.into_iter().map(|f| (f.at, f.data)).collect();
        assert_eq!(
            got,
            vec![
                (
                    t0 - Duration::from_millis(30),
                    Data::FPeak { hz: 440, amp: 900 }
                ),
                (at(t0, 0), Data::Spectrum(vec![1, 2, 3])),
                (at(t0, 40), Data::Loudness(30000)),
                (at(t0, 70), Data::Peak(200)),
                (at(t0, 120), Data::Beat { downbeat: true }),
            ]
        );
    }

    #[test]
    fn onsets_are_their_own_frame_type_apart_from_the_servers_peaks() {
        let t0 = Instant::now() + Duration::from_secs(10);
        let json = r#"{"peaks":[{"in_ms":10,"strength":200}],
            "onsets":[{"in_ms":20,"strength":0.75,"band":"low"},
                      {"in_ms":30,"strength":7.0,"band":"high"},
                      {"in_ms":40,"strength":0.1,"band":"mid"}]}"#;
        let mut frames = Batch::parse(json, t0).unwrap().frames;
        frames.sort_by_key(|f| f.at);
        let got: Vec<Data> = frames.into_iter().map(|f| f.data).collect();
        assert_eq!(
            got,
            vec![
                Data::Peak(200),
                Data::Onset {
                    strength: 0.75,
                    band: Band::Low
                },
                Data::Onset {
                    strength: 1.0,
                    band: Band::High
                },
                Data::Onset {
                    strength: 0.1,
                    band: Band::Mid
                },
            ]
        );
        assert!(Batch::parse(
            r#"{"onsets":[{"in_ms":1,"strength":0.5,"band":"sub"}]}"#,
            t0
        )
        .is_err());
    }

    #[test]
    fn a_pulse_is_one_frame_dated_now_that_names_the_next_beat() {
        let t0 = Instant::now() + Duration::from_secs(10);
        let json =
            r#"{"pulse":{"period_ms":500,"phase_in_ms":-120,"confidence":0.85,"locked":true}}"#;
        let frames = Batch::parse(json, t0).unwrap().frames;
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].at, t0);
        assert_eq!(
            frames[0].data,
            Data::Pulse {
                beat: t0 - Duration::from_millis(120),
                period_ms: 500,
                confidence: 0.85,
                locked: true
            }
        );
        assert!(Batch::parse(r#"{"pulse":{"period_ms":500}}"#, t0).is_err());
    }

    #[test]
    fn a_flood_of_onsets_is_bounded_and_does_not_push_out_beats() {
        let t0 = Instant::now();
        let mut queue = Queue::default();
        let beat = Frame {
            at: at(t0, 5_000),
            data: Data::Beat { downbeat: false },
        };
        let onsets = (0..1_000).map(|i| Frame {
            at: at(t0, 1_000 + i),
            data: Data::Onset {
                strength: 0.5,
                band: Band::Mid,
            },
        });
        queue.apply(Batch {
            frames: std::iter::once(beat).chain(onsets).collect(),
            ..Batch::default()
        });
        assert_eq!(queue.len(), CAPACITY + 1);
    }

    #[test]
    fn the_stream_is_absent_null_or_a_layout() {
        let t0 = Instant::now();
        assert_eq!(Batch::parse("{}", t0).unwrap().stream, None);
        assert_eq!(
            Batch::parse(r#"{"stream":null}"#, t0).unwrap().stream,
            Some(None)
        );
        let layout = r#"{"stream":{"beat":true,"downbeats":false,"loudness":true,
            "f_peak":false,"peak":true,"spectrum":16}}"#;
        assert_eq!(
            Batch::parse(layout, t0).unwrap().stream,
            Some(Some(Stream {
                beat: true,
                downbeats: false,
                loudness: true,
                f_peak: false,
                peak: true,
                spectrum: 16,
            }))
        );
    }

    #[test]
    fn a_clear_is_all_or_from_a_moment() {
        let t0 = Instant::now() + Duration::from_secs(10);
        assert_eq!(
            Batch::parse(r#"{"clear":"all"}"#, t0).unwrap().clear,
            Some(Clear::All)
        );
        assert_eq!(
            Batch::parse(r#"{"clear":{"from_in_ms":250}}"#, t0)
                .unwrap()
                .clear,
            Some(Clear::From(at(t0, 250)))
        );
        assert!(Batch::parse(r#"{"clear":"some"}"#, t0).is_err());
        assert!(Batch::parse("not json", t0).is_err());
    }

    #[test]
    fn a_clear_comes_before_the_frames_of_its_event_and_removes_later_ones() {
        let t0 = Instant::now() + Duration::from_secs(10);
        let mut queue = Queue::default();
        let beats = |list: &[i64]| {
            let items: Vec<String> = list
                .iter()
                .map(|ms| format!(r#"{{"in_ms":{ms},"downbeat":false}}"#))
                .collect();
            format!(r#"{{"beats":[{}]}}"#, items.join(","))
        };
        queue.apply(Batch::parse(&beats(&[100, 400, 700]), t0).unwrap());
        assert_eq!(queue.len(), 3);
        let event = r#"{"clear":{"from_in_ms":300},"beats":[{"in_ms":350,"downbeat":true}]}"#;
        queue.apply(Batch::parse(event, t0).unwrap());
        let due = queue.take_due(at(t0, 1_000));
        let times: Vec<Instant> = due.iter().map(|f| f.at).collect();
        assert_eq!(
            times,
            vec![at(t0, 100), at(t0, 350)],
            "400 and 700 were void"
        );
        queue.apply(Batch::parse(&beats(&[900]), t0).unwrap());
        queue.apply(Batch::parse(r#"{"clear":"all"}"#, t0).unwrap());
        assert_eq!(queue.len(), 0);
    }

    #[test]
    fn a_clear_from_a_moment_also_removes_the_frame_exactly_there() {
        let t0 = Instant::now() + Duration::from_secs(10);
        let mut queue = Queue::default();
        let json = r#"{"beats":[{"in_ms":299,"downbeat":false},{"in_ms":300,"downbeat":false}]}"#;
        queue.apply(Batch::parse(json, t0).unwrap());
        queue.apply(Batch::parse(r#"{"clear":{"from_in_ms":300}}"#, t0).unwrap());
        let times: Vec<Instant> = queue.take_due(at(t0, 1_000)).iter().map(|f| f.at).collect();
        assert_eq!(times, vec![at(t0, 299)]);
    }

    #[test]
    fn only_what_is_due_is_taken_and_in_time_order() {
        let t0 = Instant::now() + Duration::from_secs(10);
        let mut queue = Queue::default();
        let json = r#"{"loudness":[{"in_ms":200,"level":5}],
            "beats":[{"in_ms":100,"downbeat":false},{"in_ms":500,"downbeat":false}]}"#;
        queue.apply(Batch::parse(json, t0).unwrap());
        assert!(queue.take_due(at(t0, 99)).is_empty());
        let due = queue.take_due(at(t0, 200));
        assert_eq!(due.len(), 2);
        assert!(due[0].at < due[1].at);
        assert_eq!(queue.len(), 1, "the one at 500 waits");
        assert_eq!(queue.take_due(at(t0, 500)).len(), 1);
    }

    #[test]
    fn a_flush_drops_the_frames_to_come_and_keeps_the_stream() {
        let t0 = Instant::now();
        let mut queue = Queue::default();
        let json = r#"{"stream":{"beat":true,"downbeats":false,"loudness":false,"f_peak":false,"peak":false,"spectrum":0},"beats":[{"in_ms":500,"downbeat":false}]}"#;
        queue.apply(Batch::parse(json, t0).unwrap());
        assert_eq!(queue.len(), 1);
        queue.flush();
        assert_eq!(queue.len(), 0);
        assert!(queue.stream().is_some_and(|s| s.beat), "the layout stays");
    }

    #[test]
    fn each_type_is_bounded_on_its_own() {
        let t0 = Instant::now() + Duration::from_secs(10);
        let mut queue = Queue::default();
        let loud: Vec<String> = (0..CAPACITY + 10)
            .map(|i| format!(r#"{{"in_ms":{i},"level":1}}"#))
            .collect();
        let json = format!(
            r#"{{"beats":[{{"in_ms":5000,"downbeat":false}}],"loudness":[{}]}}"#,
            loud.join(",")
        );
        queue.apply(Batch::parse(&json, t0).unwrap());
        assert_eq!(queue.len(), CAPACITY + 1, "the beat is not pushed out");
        let due = queue.take_due(at(t0, 10_000));
        assert_eq!(
            due.first().map(|f| f.at),
            Some(at(t0, 10)),
            "the oldest went"
        );
    }

    #[test]
    fn the_stream_changes_with_events_and_a_new_connection_forgets_everything() {
        let t0 = Instant::now();
        let mut queue = Queue::default();
        queue.apply(Batch::parse(r#"{"stream":{"beat":true,"downbeats":false,"loudness":false,"f_peak":false,"peak":false,"spectrum":0}}"#, t0).unwrap());
        assert!(queue.stream().is_some_and(|s| s.beat));
        queue.apply(Batch::parse(r#"{"beats":[{"in_ms":1,"downbeat":false}]}"#, t0).unwrap());
        assert!(queue.stream().is_some(), "no stream field: unchanged");
        queue.apply(Batch::parse(r#"{"stream":null}"#, t0).unwrap());
        assert_eq!(queue.stream(), None, "the stream ended");
        queue.reset();
        assert_eq!(queue.len(), 0);
    }
    /// The daemon serialises exactly this file (`daemon/src/viz.rs`): every key of it must be read,
    /// or the app would drop a whole event on a renamed key.
    #[test]
    fn the_fixture_the_daemon_sends_is_read_whole() {
        let t0 = Instant::now() + Duration::from_secs(10);
        let batch = Batch::parse(
            include_str!("../../daemon/tests/fixtures/viz_event.json"),
            t0,
        )
        .expect("the daemon's event parses");
        assert!(batch
            .stream
            .is_some_and(|s| s.is_some_and(|s| s.spectrum == 16)));
        assert!(matches!(batch.clear, Some(Clear::From(_))));
        // beat, loudness, f_peak, spectrum, peak, onset and pulse: one frame each
        assert_eq!(batch.frames.len(), 7);
    }
}
