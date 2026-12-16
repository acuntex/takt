//! The knowledge line: what is known about the beat, in words, under the time. New words show
//! bright for a while and then settle; a new number alone is no news.

use crate::bar::Place;
use crate::music::{Facts, Source};
use crate::screen::Mode;

/// New words stay bright this long, then settle over this long (s).
pub const FRESH: f32 = 8.0;
pub const SETTLE: f32 = 1.0;
/// The shown BPM follow the tempo only when it is more than this far off for this long (s).
pub const BPM_SLACK: f32 = 1.0;
pub const BPM_HOLD: f32 = 4.0;

/// What the line says, without its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Words {
    Listening,
    Pulse,
    /// Beats from the server with a set metre.
    Metre(u32),
    /// Beats with downbeats, no metre yet.
    Known,
    /// Beats without downbeats, or downbeats lost.
    Guessed,
    Paused,
    Offline,
}

pub struct Knowledge {
    words: Words,
    /// The number shown, and how long the tempo has been off it.
    bpm: Option<u32>,
    off: f32,
    /// Seconds since the words changed.
    since: f32,
    text: String,
}

impl Knowledge {
    pub fn new() -> Self {
        let mut knowledge = Self {
            words: Words::Listening,
            bpm: None,
            off: 0.0,
            since: 0.0,
            text: String::new(),
        };
        knowledge.write();
        knowledge
    }

    /// `dt` s on, in `mode`, with what is known about the music. The words and how far they have
    /// settled: 0 fresh, 1 at rest.
    pub fn step(
        &mut self,
        dt: f32,
        mode: Mode,
        facts: Option<&(Facts, Option<Place>)>,
    ) -> (&str, f32) {
        let words = words(mode, facts);
        let number = self.bpm;
        match facts.and_then(|(f, _)| tempo(f)) {
            Some(tempo) => self.follow(dt, tempo),
            None if words == Words::Listening => (self.bpm, self.off) = (None, 0.0),
            None => {}
        }
        let changed = words != self.words;
        if changed {
            (self.words, self.since) = (words, 0.0);
        } else {
            self.since += dt;
        }
        if changed || number != self.bpm {
            self.write();
        }
        let t = ((self.since - FRESH) / SETTLE).clamp(0.0, 1.0);
        (&self.text, t * t * (3.0 - 2.0 * t))
    }

    /// The words show bright again, as if they were new.
    pub fn renew(&mut self) {
        self.since = 0.0;
    }

    /// The words as of the last step.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The shown number follows `tempo` once it has been off long enough.
    fn follow(&mut self, dt: f32, tempo: f32) {
        let Some(shown) = self.bpm else {
            self.bpm = Some(tempo.round() as u32);
            return;
        };
        if (tempo - shown as f32).abs() <= BPM_SLACK {
            self.off = 0.0;
            return;
        }
        self.off += dt;
        if self.off >= BPM_HOLD {
            (self.bpm, self.off) = (Some(tempo.round() as u32), 0.0);
        }
    }

    fn write(&mut self) {
        use std::fmt::Write;
        self.text.clear();
        let bpm = |text: &mut String| {
            if let Some(n) = self.bpm {
                let _ = write!(text, " · {n} BPM");
            }
        };
        let text = &mut self.text;
        match self.words {
            Words::Listening => text.push_str("FIRST PLAY · LISTENING"),
            Words::Pulse => {
                text.push_str("FIRST PLAY · PULSE");
                if let Some(n) = self.bpm {
                    let _ = write!(text, " {n}");
                }
            }
            Words::Metre(m) => {
                text.push_str("BEATS KNOWN · ");
                match m {
                    1 => text.push_str("IN ONE"),
                    6 => text.push_str("6/8"),
                    m => {
                        let _ = write!(text, "{m}/4");
                    }
                }
                bpm(text);
            }
            Words::Known => {
                text.push_str("BEATS KNOWN");
                bpm(text);
            }
            Words::Guessed => {
                text.push_str("BEATS KNOWN · BAR GUESSED");
                bpm(text);
            }
            Words::Paused => text.push_str("PAUSED"),
            Words::Offline => text.push_str("OFFLINE · RECONNECTING"),
        }
    }
}

/// What the line says in `mode` with what is known.
fn words(mode: Mode, facts: Option<&(Facts, Option<Place>)>) -> Words {
    match mode {
        Mode::Paused => return Words::Paused,
        Mode::Offline => return Words::Offline,
        Mode::Playing | Mode::Brand(_) => {}
    }
    let Some((facts, place)) = facts else {
        return Words::Listening;
    };
    match facts.source {
        Source::Onsets => Words::Listening,
        Source::Pulse => Words::Pulse,
        Source::Server if !facts.downbeats => Words::Guessed,
        Source::Server => match place.map(|p| (p.metre, p.known)) {
            Some((Some(m), true)) => Words::Metre(m),
            Some((Some(_), false)) => Words::Guessed,
            _ => Words::Known,
        },
    }
}

/// Beats a minute from the last beat to the next one.
fn tempo(facts: &Facts) -> Option<f32> {
    let interval = facts.next?.ahead + facts.beats[0]?.age;
    (interval > 0.0).then(|| 60.0 / interval)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::music::{Beat, FPeak, Next};
    use crate::react::BANDS;

    /// Facts of `source` at `bpm`, half way between two beats.
    fn facts(source: Source, bpm: f32, downbeats: bool) -> Facts {
        let period = 60.0 / bpm;
        let beat = Beat {
            id: 1,
            age: period / 2.0,
            strength: 0.5,
            downbeat: false,
        };
        let beats = match source {
            Source::Onsets => [None; 3],
            Source::Pulse | Source::Server => [Some(beat), None, None],
        };
        Facts {
            source,
            confidence: 1.0,
            downbeats,
            beats,
            next: beats[0].map(|_| Next {
                ahead: period / 2.0,
                strength: 0.5,
                downbeat: false,
            }),
            onsets: [None; 3],
            levels: [0.0; BANDS],
            f_peak: FPeak {
                hz: 0.0,
                amplitude: 0.0,
            },
            loudness: 0.5,
            gate: true,
            energy: 0.5,
        }
    }

    #[test]
    fn a_beat_on_this_very_moment_gives_no_tempo() {
        let mut f = facts(Source::Server, 120.0, true);
        assert_eq!(tempo(&f), Some(120.0));
        f.beats[0].as_mut().unwrap().age = 0.0;
        f.next.as_mut().unwrap().ahead = 0.0;
        assert_eq!(tempo(&f), None);
    }

    fn place(metre: Option<u32>, known: bool) -> Option<Place> {
        Some(Place {
            beat: 1,
            count: metre.unwrap_or(4),
            metre,
            w: 1.0,
            known,
            last: false,
        })
    }

    fn line(source: Source, bpm: f32, downbeats: bool, at: Option<Place>) -> String {
        let mut k = Knowledge::new();
        k.step(
            0.02,
            Mode::Playing,
            Some(&(facts(source, bpm, downbeats), at)),
        )
        .0
        .to_owned()
    }

    #[test]
    fn first_play_says_listening_and_then_the_pulse() {
        assert_eq!(
            line(Source::Onsets, 120.0, false, None),
            "FIRST PLAY · LISTENING"
        );
        assert_eq!(
            line(Source::Pulse, 120.0, false, place(None, false)),
            "FIRST PLAY · PULSE 120"
        );
        let mut k = Knowledge::new();
        assert_eq!(
            k.step(0.02, Mode::Playing, None).0,
            "FIRST PLAY · LISTENING"
        );
    }

    #[test]
    fn known_beats_name_their_metre() {
        let known = |m| line(Source::Server, 100.0, true, place(Some(m), true));
        assert_eq!(known(4), "BEATS KNOWN · 4/4 · 100 BPM");
        for m in [2, 3, 5, 7] {
            assert_eq!(known(m), format!("BEATS KNOWN · {m}/4 · 100 BPM"));
        }
        assert_eq!(known(6), "BEATS KNOWN · 6/8 · 100 BPM");
        assert_eq!(known(1), "BEATS KNOWN · IN ONE · 100 BPM");
    }

    #[test]
    fn known_beats_without_a_metre_or_without_downbeats() {
        assert_eq!(
            line(Source::Server, 100.0, true, place(None, true)),
            "BEATS KNOWN · 100 BPM"
        );
        assert_eq!(
            line(Source::Server, 100.0, false, place(None, false)),
            "BEATS KNOWN · BAR GUESSED · 100 BPM"
        );
        // A metre whose ones are lost.
        assert_eq!(
            line(Source::Server, 100.0, true, place(Some(4), false)),
            "BEATS KNOWN · BAR GUESSED · 100 BPM"
        );
    }

    #[test]
    fn paused_and_offline_name_the_state() {
        let f = (facts(Source::Server, 100.0, true), place(Some(4), true));
        let mut k = Knowledge::new();
        assert_eq!(k.step(0.02, Mode::Paused, Some(&f)).0, "PAUSED");
        assert_eq!(
            k.step(0.02, Mode::Offline, Some(&f)).0,
            "OFFLINE · RECONNECTING"
        );
        assert_eq!(
            k.step(0.02, Mode::Playing, Some(&f)).0,
            "BEATS KNOWN · 4/4 · 100 BPM"
        );
    }

    #[test]
    fn the_number_follows_only_a_held_change() {
        let mut k = Knowledge::new();
        let at = |bpm| (facts(Source::Pulse, bpm, false), place(None, false));
        let step = |k: &mut Knowledge, bpm: f32, s: f32| {
            let mut out = String::new();
            for _ in 0..(s / 0.1).round() as usize {
                out = k.step(0.1, Mode::Playing, Some(&at(bpm))).0.to_owned();
            }
            out
        };
        assert_eq!(step(&mut k, 120.0, 1.0), "FIRST PLAY · PULSE 120");
        // Within a BPM: never.
        assert_eq!(step(&mut k, 120.9, 10.0), "FIRST PLAY · PULSE 120");
        // Further off, but not for long enough.
        assert_eq!(
            step(&mut k, 123.0, BPM_HOLD - 1.0),
            "FIRST PLAY · PULSE 120"
        );
        assert_eq!(step(&mut k, 120.0, 0.5), "FIRST PLAY · PULSE 120");
        assert_eq!(
            step(&mut k, 123.0, BPM_HOLD - 0.5),
            "FIRST PLAY · PULSE 120"
        );
        assert_eq!(step(&mut k, 123.0, 1.0), "FIRST PLAY · PULSE 123");
    }

    #[test]
    fn listening_forgets_the_number_and_a_pause_keeps_it() {
        let pulse = |bpm| (facts(Source::Pulse, bpm, false), place(None, false));
        let listening = (facts(Source::Onsets, 120.0, false), place(None, false));
        let mut k = Knowledge::new();
        k.step(0.1, Mode::Playing, Some(&pulse(120.0)));
        k.step(0.1, Mode::Playing, Some(&listening));
        // A new pulse after listening is shown at once, without the hold.
        assert_eq!(
            k.step(0.1, Mode::Playing, Some(&pulse(100.0))).0,
            "FIRST PLAY · PULSE 100"
        );
        // A pause without facts keeps it, so the old number is held after the pause.
        k.step(0.1, Mode::Paused, None);
        assert_eq!(
            k.step(0.1, Mode::Playing, Some(&pulse(103.0))).0,
            "FIRST PLAY · PULSE 100"
        );
    }

    #[test]
    fn the_new_number_shows_on_the_step_it_is_taken() {
        let fast = (facts(Source::Pulse, 123.0, false), place(None, false));
        let mut k = Knowledge::new();
        k.step(
            0.1,
            Mode::Playing,
            Some(&(facts(Source::Pulse, 120.0, false), None)),
        );
        // Bounded, so a broken hold ends the test instead of looping for ever.
        let steps = (BPM_HOLD / 0.1) as usize + 10;
        let mut text = None;
        for _ in 0..steps {
            let line = k.step(0.1, Mode::Playing, Some(&fast)).0.to_owned();
            if k.bpm == Some(123) {
                text = Some(line);
                break;
            }
        }
        assert_eq!(text.as_deref(), Some("FIRST PLAY · PULSE 123"));
    }

    #[test]
    fn the_words_settle_on_a_smooth_curve() {
        let pulse = (facts(Source::Pulse, 120.0, false), place(None, false));
        let mut k = Knowledge::new();
        k.step(0.1, Mode::Playing, Some(&pulse));
        assert_eq!(
            k.step(FRESH + SETTLE / 2.0, Mode::Playing, Some(&pulse)).1,
            0.5
        );
    }

    #[test]
    fn new_words_are_fresh_for_a_while_then_settle() {
        let mut k = Knowledge::new();
        let pulse = (facts(Source::Pulse, 120.0, false), place(None, false));
        let settled = |k: &mut Knowledge, s: f32, f: &(Facts, Option<Place>)| {
            let mut last = 0.0;
            for _ in 0..(s / 0.1).round() as usize {
                last = k.step(0.1, Mode::Playing, Some(f)).1;
            }
            last
        };
        assert_eq!(settled(&mut k, 1.0, &pulse), 0.0);
        assert_eq!(settled(&mut k, FRESH - 1.5, &pulse), 0.0);
        let half = settled(&mut k, 1.0, &pulse);
        assert!(half > 0.0 && half < 1.0, "{half}");
        assert_eq!(settled(&mut k, SETTLE, &pulse), 1.0);
        // A new number is no news.
        let faster = (facts(Source::Pulse, 130.0, false), place(None, false));
        assert_eq!(settled(&mut k, BPM_HOLD + 1.0, &faster), 1.0);
        // New words are.
        let known = (facts(Source::Server, 130.0, true), place(Some(3), true));
        assert_eq!(settled(&mut k, 0.1, &known), 0.0);
    }
}
