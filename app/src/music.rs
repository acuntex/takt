//! The music as facts: the only place that knows where a beat comes from. It picks the source
//! (Music Assistant's beats, else the daemon's locked pulse, else onsets only) and says for a
//! moment what has sounded, what comes next and what is heard. No look, no setting and no ramp:
//! each element of the screen decides what it makes of the facts. Pure: it reads dated frames and
//! the clock.

// The first element that reads the facts is the new figure.
#![cfg_attr(not(test), allow(dead_code))]

use std::time::{Duration, Instant};

use crate::onsets::MIN_STRENGTH;
use crate::react::{BANDS, BEAT_LEAD_MS};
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

/// Two beats of the server closer than this are one.
const BEAT_APART: Duration = Duration::from_millis(250);

/// A peak or an onset this close to a beat is its hit.
const HIT_NEAR: Duration = Duration::from_millis(60);
/// The strength of a beat nobody heard a hit at.
const NO_STRENGTH: f32 = 0.5;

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
}

impl Music {
    pub fn new(_now: Instant) -> Self {
        Self {
            held: Vec::new(),
            beats: [None; 3],
            next_id: 0,
            hits: Vec::new(),
        }
    }

    /// New frames from the queue, taken [`crate::react::LEAD`] early.
    pub fn push(&mut self, frames: Vec<Frame>) {
        for frame in frames {
            self.held.extend(server_beat(&frame));
            if hit(&frame).is_some() {
                self.hits.push(frame);
            }
        }
    }

    /// The facts at `now`; `queue` is looked at for what is further ahead.
    pub fn step(&mut self, now: Instant, _playing: bool, queue: &Queue) -> Facts {
        let (source, next) = loop {
            let (source, next) = self.coming(queue);
            match next {
                Some(beat) if beat.at <= now => {
                    let strength = self.strength(beat.at, queue);
                    self.sound(beat, strength);
                }
                _ => break (source, next),
            }
        };
        self.held.retain(|beat| beat.at > now);
        // Every beat up to now has sounded.
        self.hits.retain(|frame| frame.at + HIT_NEAR >= now);
        Facts {
            source,
            confidence: match source {
                Source::Server => 1.0,
                Source::Pulse | Source::Onsets => 0.0,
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
            onsets: [None; 3],
            levels: [0.0; BANDS],
            f_peak: FPeak {
                hz: 0.0,
                amplitude: 0.0,
            },
            loudness: 0.0,
            gate: true,
            energy: 0.0,
        }
    }

    /// The beat that sounds next, and by that where the beats come from.
    fn coming(&self, queue: &Queue) -> (Source, Option<Coming>) {
        let last = self.beats[0];
        let server = self
            .held
            .iter()
            .copied()
            .chain(queue.ahead().filter_map(server_beat))
            .filter(|beat| last.is_none_or(|last| beat.at >= last.at + BEAT_APART))
            .min_by_key(|beat| beat.at);
        let source = if server.is_some() || last.is_some() {
            Source::Server
        } else {
            Source::Onsets
        };
        (source, server)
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

    fn sound(&mut self, beat: Coming, strength: f32) {
        let sounded = Sounded {
            id: self.next_id,
            at: beat.at,
            strength,
            downbeat: beat.downbeat,
        };
        self.next_id += 1;
        self.beats = [Some(sounded), self.beats[0], self.beats[1]];
    }
}

/// The beat a frame of the server announces.
fn server_beat(frame: &Frame) -> Option<Coming> {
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

        /// One step to `ms`.
        fn jump(&mut self, ms: u64) -> Facts {
            self.ms = ms;
            let now = self.base + Duration::from_millis(ms);
            self.music.push(self.queue.take_due(now + LEAD));
            self.facts = self.music.step(now, true, &self.queue);
            let last = self.heard.last().map(|h| h.beat.id);
            for beat in self.facts.beats.iter().rev().flatten() {
                if last.is_none_or(|last| beat.id > last) {
                    self.heard.push(Heard {
                        ms: ms as f32 - beat.age * 1000.0,
                        beat: *beat,
                        source: self.facts.source,
                    });
                }
            }
            self.facts
        }

        /// Steps as the screen does, up to `ms`.
        fn run_to(&mut self, ms: u64) -> Facts {
            while self.ms + STEP_MS < ms {
                self.jump(self.ms + STEP_MS);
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
        rig.run_to(10_400);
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
}
