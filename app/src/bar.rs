//! The place in the bar: for every beat that sounds, which beat of its bar it is, how many beats the
//! pattern has, whether the metre is set, how far to trust the bar and whether the next beat is a
//! one. A metre is set by equal bars between flagged ones; a bar without flags is guessed in four.
//! Pure: it reads beats one by one.

use crate::music::{Facts, Source};

/// Where one beat stands in its bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    /// Beat of the bar, from 1; above `count` in a long bar.
    pub beat: u32,
    /// How many beats the pattern has: the metre, else [`GUESS`].
    pub count: u32,
    /// The metre once equal bars set it; `None` before.
    pub metre: Option<u32>,
    /// Trust in the bar, [`W_GUESSED`] to 1.
    pub w: f32,
    /// The count comes from flagged ones; false while guessed (none yet, or lost).
    pub known: bool,
    /// The next beat is a one: this beat rises to the top.
    pub last: bool,
}

/// The pattern while no metre is set.
pub const GUESS: u32 = 4;
/// The largest count of a bar that can set a metre; the smallest is 1.
pub const MAX_METRE: u32 = 7;
/// Equal bars in a row that set a metre.
const RUN: u32 = 2;
/// Equal bars in a row that set a metre whose count is a multiple of the current one: more likely
/// a missed downbeat, so it needs more proof.
const RUN_MULTIPLE: u32 = 4;
/// Bars' worth of beats without a flagged one after which the bar counts as guessed.
const LOST_BARS: u32 = 2;
/// The trust in a guessed bar, or after a bar with another count than the metre's.
pub const W_GUESSED: f32 = 0.5;
/// The trust in a bar with the metre's count.
const W_KNOWN: f32 = 1.0;
/// How far the trust moves per beat.
const W_STEP: f32 = 0.25;

pub struct Bar {
    metre: Option<u32>,
    /// A count seen in the last bars that may become the metre, and how often in a row.
    candidate: Option<u32>,
    run: u32,
    /// Beats since the last flagged one; `None` before the first.
    since: Option<u32>,
    /// `since` where the count last began at 1: 0 at a flagged one, later after an expected one
    /// that was not flagged.
    from: u32,
    /// The last beat rose to the top: the next one was expected to be a one.
    last: bool,
    /// Beats since the title began: the count before the first flagged one.
    beats: u64,
    w: f32,
    target: f32,
    /// The id of the newest beat fed from the facts; kept by `clear`, as ids never come twice.
    seen: Option<u64>,
    /// The place of that beat.
    place: Option<Place>,
}

impl Bar {
    pub fn new() -> Self {
        Self {
            metre: None,
            candidate: None,
            run: 0,
            since: None,
            from: 0,
            last: false,
            beats: 0,
            w: W_GUESSED,
            target: W_GUESSED,
            seen: None,
            place: None,
        }
    }

    /// A new title: everything from zero.
    pub fn clear(&mut self) {
        *self = Self {
            seen: self.seen,
            ..Self::new()
        };
    }

    /// A beat has sounded. `one`: it is flagged. `next_one`: the next beat's flag if it is queued,
    /// `None` if not queued in time.
    pub fn beat(&mut self, one: bool, next_one: Option<bool>) -> Place {
        if one {
            if let Some(since) = self.since {
                self.bar_ends(since + 1);
            }
            self.since = Some(0);
            self.from = 0;
        } else if let Some(since) = &mut self.since {
            *since = since.saturating_add(1);
        }
        let count = self.metre.unwrap_or(GUESS);
        let known = self.since.is_some_and(|since| since < LOST_BARS * count);
        if let Some(since) = self.since.filter(|_| self.last) {
            // The one was expected and did not come: the hand has fallen, so the count begins anew.
            // On a flagged one `since` is 0 already.
            self.from = since;
        }
        let beat = match self.since {
            Some(since) if known => since - self.from + 1,
            // Lost: the count goes on in the pattern from where it last began, without a jump.
            Some(since) => (since - self.from) % count + 1,
            None => (self.beats % u64::from(count)) as u32 + 1,
        };
        if !known {
            self.target = W_GUESSED;
        }
        self.w += (self.target - self.w).clamp(-W_STEP, W_STEP);
        self.beats = self.beats.saturating_add(1);
        // A flag that is queued decides; else the count does, and a guessed bar ends on its count.
        let by_count = beat == count;
        self.last = if known {
            next_one.unwrap_or(by_count)
        } else {
            next_one.unwrap_or(false) || by_count
        };
        Place {
            beat,
            count,
            metre: self.metre,
            w: self.w,
            known,
            last: self.last,
        }
    }

    /// Feeds every beat of `facts` not fed yet, oldest first; the place of the newest beat, `None`
    /// before the first one since `new` or `clear`.
    pub fn step(&mut self, facts: &Facts) -> Option<Place> {
        let fresh: Vec<_> = (facts.beats.iter().rev().flatten())
            .filter(|beat| self.seen.is_none_or(|seen| beat.id > seen))
            .copied()
            .collect();
        // Only Music Assistant queues flags; the pulse names no one.
        let queued = (facts.next)
            .filter(|_| facts.source == Source::Server)
            .map(|next| next.downbeat);
        for (i, beat) in fresh.iter().enumerate() {
            let next_one = fresh.get(i + 1).map_or(queued, |next| Some(next.downbeat));
            self.seen = Some(beat.id);
            self.place = Some(self.beat(beat.downbeat, next_one));
        }
        self.place
    }

    /// A flagged one ends a bar of `beats` beats: it may set the metre, and it sets the trust.
    fn bar_ends(&mut self, beats: u32) {
        if Some(beats) == self.metre {
            self.candidate = None;
            self.run = 0;
        } else if (1..=MAX_METRE).contains(&beats) {
            self.run = if self.candidate == Some(beats) {
                self.run + 1
            } else {
                1
            };
            self.candidate = Some(beats);
            let needed = if self.metre.is_some_and(|metre| beats.is_multiple_of(metre)) {
                RUN_MULTIPLE
            } else {
                RUN
            };
            if self.run >= needed {
                self.metre = Some(beats);
                self.candidate = None;
                self.run = 0;
            }
        } else {
            self.candidate = None;
            self.run = 0;
        }
        self.target = if Some(beats) == self.metre {
            W_KNOWN
        } else {
            W_GUESSED
        };
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::music::{Beat, FPeak, Next, Source};
    use crate::react::BANDS;

    /// One sequence of beats and the places the figure's reference `plan()` gives for it, beat by
    /// beat (`.` is false or `None`; `w4` is `w` times four).
    struct Row {
        ones: &'static str,
        beat: &'static str,
        count: &'static str,
        metre: &'static str,
        known: &'static str,
        last: &'static str,
        w4: &'static str,
    }

    fn flags(text: &str) -> Vec<bool> {
        text.chars().map(|c| c != '.').collect()
    }

    fn digits(text: &str) -> Vec<Option<u32>> {
        text.chars().map(|c| c.to_digit(10)).collect()
    }

    /// Feeds the row with every flag queued a beat ahead, as `plan()` assumes.
    fn feed(bar: &mut Bar, ones: &[bool]) -> Vec<Place> {
        (0..ones.len())
            .map(|i| bar.beat(ones[i], Some(ones.get(i + 1).copied().unwrap_or(false))))
            .collect()
    }

    fn check(row: Row) {
        let places = feed(&mut Bar::new(), &flags(row.ones));
        let got = |f: &dyn Fn(&Place) -> String| places.iter().map(f).collect::<String>();
        let digit = |n: u32| char::from_digit(n, 10).unwrap_or('?').to_string();
        assert_eq!(got(&|p| digit(p.beat)), row.beat, "beat");
        assert_eq!(got(&|p| digit(p.count)), row.count, "count");
        assert_eq!(
            got(&|p| p.metre.map_or(".".into(), digit)),
            row.metre,
            "metre"
        );
        assert_eq!(
            got(&|p| if p.known { "y" } else { "." }.into()),
            row.known,
            "known"
        );
        assert_eq!(
            got(&|p| if p.last { "L" } else { "." }.into()),
            row.last,
            "last"
        );
        let w4: Vec<Option<u32>> = places
            .iter()
            .map(|p| Some((p.w * 4.0).round() as u32))
            .collect();
        assert_eq!(w4, digits(row.w4), "w times four");
        for p in &places {
            assert!(
                (p.w * 4.0 - (p.w * 4.0).round()).abs() < 1e-6,
                "w in quarters"
            );
        }
    }

    macro_rules! rows {
        ($($name:ident: $ones:literal $beat:literal $count:literal $metre:literal $known:literal $last:literal $w4:literal;)*) => {
            $(
                #[test]
                fn $name() {
                    check(Row {
                        ones: $ones,
                        beat: $beat,
                        count: $count,
                        metre: $metre,
                        known: $known,
                        last: $last,
                        w4: $w4,
                    });
                }
            )*

            /// Every row's name and its flagged ones, for other tests that play them.
            pub(crate) const SEQUENCES: &[(&str, &str)] = &[$((stringify!($name), $ones)),*];
        };
    }

    // Generated by the beat figure's reference model (kept outside this repository).
    rows! {
        four: "1...1...1...1...1...1...1." "12341234123412341234123412" "44444444444444444444444444" "........444444444444444444" "yyyyyyyyyyyyyyyyyyyyyyyyyy" "...L...L...L...L...L...L.." "22222222344444444444444444";
        two_then_four: "1.1.1.1...1...1...1...1." "121212123412341234123412" "444422222222222222222244" "....22222222222222222244" "yyyyyyyyyyyyyyyyyyyyyyyy" ".L.L.L...L...L...L...L.." "222234444432222222222234";
        one_odd_bar: "1...1...1...1....1...1...1." "123412341234123451234123412" "444444444444444444444444444" "........4444444444444444444" "yyyyyyyyyyyyyyyyyyyyyyyyyyy" "...L...L...L....L...L...L.." "222222223444444443222344444";
        four_to_three_and_back: "1...1...1...1..1..1..1..1...1...1...1." "12341234123412312312312312341234123412" "44444444444444444433333333333333444444" "........444444444433333333333333444444" "yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy" "...L...L...L..L..L..L..L...L...L...L.." "22222222344444432234444444443222344444";
        three_nine_three_in_four: "1...1...1...1..1........1..1...1...1." "1234123412341231234567811231234123412" "4444444444444444444444444444444444444" "........44444444444444444444444444444" "yyyyyyyyyyyyyyyyyyyyyyy.yyyyyyyyyyyyy" "...L...L...L..L........L..L...L...L.." "2222222234444443222222222222222344444";
        pickup: "..1...1...1...1." "1212341234123412" "4444444444444444" "..........444444" "..yyyyyyyyyyyyyy" ".L...L...L...L.." "2222222222344444";
        one: "11111." "111112" "441111" "..1111" "yyyyyy" "LLLL.." "223444";
        two: "1.1.1.1.1." "1212121212" "4444222222" "....222222" "yyyyyyyyyy" ".L.L.L.L.." "2222344444";
        five: "1....1....1....1....1." "1234512345123451234512" "4444444444555555555555" "..........555555555555" "yyyyyyyyyyyyyyyyyyyyyy" "....L....L....L....L.." "2222222222344444444444";
        six: "1.....1.....1.....1.....1." "12345612345612345612345612" "44444444444466666666666666" "............66666666666666" "yyyyyyyyyyyyyyyyyyyyyyyyyy" ".....L.....L.....L.....L.." "22222222222234444444444444";
        seven: "1......1......1......1......1." "123456712345671234567123456712" "444444444444447777777777777777" "..............7777777777777777" "yyyyyyyyyyyyyyyyyyyyyyyyyyyyyy" "......L......L......L......L.." "222222222222223444444444444444";
        one_then_four: "1111...1...1...1...1...1." "1111211121112111211123412" "4411111111111111111444444" "..11111111111111111444444" "yyyyy..yy..yy..yy..yyyyyy" "LLL..LL..LL..LL..LL...L.." "2234432222222222222344444";
        lost_downbeats: "1...1...1................1...1...1." "12341234123456781234123411234123412" "44444444444444444444444444444444444" "........444444444444444444444444444" "yyyyyyyyyyyyyyyy.........yyyyyyyyyy" "...L...L...........L...LL...L...L.." "22222222344444443222222222222344444";
        no_downbeats: "................" "1234123412341234" "4444444444444444" "................" "................" "...L...L...L...L" "2222222222222222";
    }

    #[test]
    fn a_new_title_starts_from_zero() {
        let four = flags("1...1...1...1...1...1...1.");
        let mut bar = Bar::new();
        feed(&mut bar, &flags("1..1..1..1..1..1.."));
        bar.clear();
        assert_eq!(feed(&mut bar, &four), feed(&mut Bar::new(), &four));
    }

    /// Four bars of four, so the metre is set and the bar is trusted fully.
    fn in_four() -> Bar {
        let mut bar = Bar::new();
        feed(&mut bar, &flags("1...1...1...1..."));
        bar
    }

    /// Feeds `(one, next_one)` pairs and returns the places.
    fn play(bar: &mut Bar, beats: &[(bool, Option<bool>)]) -> Vec<Place> {
        beats
            .iter()
            .map(|&(one, next)| bar.beat(one, next))
            .collect()
    }

    fn numbers(places: &[Place]) -> Vec<u32> {
        places.iter().map(|p| p.beat).collect()
    }

    #[test]
    fn a_flag_not_queued_in_time_lets_the_count_decide() {
        let mut bar = in_four();
        let bar_of_four = play(
            &mut bar,
            &[(true, None), (false, None), (false, None), (false, None)],
        );
        assert_eq!(numbers(&bar_of_four), [1, 2, 3, 4]);
        assert!(bar_of_four.iter().all(|p| p.known && p.metre == Some(4)));
        let lasts: Vec<bool> = bar_of_four.iter().map(|p| p.last).collect();
        assert_eq!(lasts, [false, false, false, true]);
    }

    #[test]
    fn an_expected_one_that_is_not_flagged_counts_on_from_one() {
        let mut bar = in_four();
        let before = play(
            &mut bar,
            &[
                (true, Some(false)),
                (false, Some(false)),
                (false, Some(false)),
                (false, None),
            ],
        );
        assert_eq!(before[3].w, W_KNOWN);
        let after = play(
            &mut bar,
            &[
                (false, Some(false)),
                (false, Some(false)),
                (false, Some(false)),
                (false, Some(true)),
                (true, Some(false)),
            ],
        );
        assert_eq!(numbers(&after), [1, 2, 3, 4, 1]);
        assert!(after.iter().all(|p| p.known && p.metre == Some(4)));
        assert_eq!(after[0].w, W_KNOWN, "no dip at the missing one");
        assert!(after[3].last);
        // From flagged one to flagged one the bar had eight beats: a single odd bar.
        assert_eq!(after[4].w, W_KNOWN - W_STEP);
    }

    #[test]
    fn a_one_nobody_expected_restarts_the_count() {
        let mut bar = in_four();
        let places = play(
            &mut bar,
            &[
                (true, Some(false)),
                (false, Some(false)),
                (true, Some(false)),
                (false, Some(false)),
                (false, Some(false)),
                (false, Some(false)),
            ],
        );
        assert_eq!(numbers(&places), [1, 2, 1, 2, 3, 4]);
        assert!(!places[1].last);
        assert!(places.iter().all(|p| p.known && p.metre == Some(4)));
        assert_eq!(places[2].w, W_KNOWN - W_STEP);
    }

    #[test]
    fn while_guessed_the_count_decides_without_flags() {
        let none: Vec<(bool, Option<bool>)> = (0..16).map(|_| (false, None)).collect();
        let queued: Vec<(bool, Option<bool>)> = (0..16).map(|_| (false, Some(false))).collect();
        assert_eq!(play(&mut Bar::new(), &none), play(&mut Bar::new(), &queued));
    }

    /// The facts of a moment: `beats` as `(id, downbeat)`, the newest first, and the next beat's
    /// flag.
    fn facts(source: Source, beats: &[(u64, bool)], next: Option<bool>) -> Facts {
        let mut list = [None; 3];
        for (slot, &(id, downbeat)) in list.iter_mut().zip(beats) {
            *slot = Some(Beat {
                id,
                age: 0.0,
                strength: 0.5,
                downbeat,
            });
        }
        Facts {
            source,
            confidence: 1.0,
            downbeats: true,
            beats: list,
            next: next.map(|downbeat| Next {
                ahead: 0.5,
                strength: 0.5,
                downbeat,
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

    /// Steps through `ones` one beat per moment, ids from `first`, every flag queued.
    fn step_through(bar: &mut Bar, first: u64, ones: &[bool]) -> Vec<Option<Place>> {
        (0..ones.len())
            .map(|i| {
                let next = Some(ones.get(i + 1).copied().unwrap_or(false));
                bar.step(&facts(Source::Server, &[(first + i as u64, ones[i])], next))
            })
            .collect()
    }

    #[test]
    fn none_before_the_first_beat() {
        assert_eq!(
            Bar::new().step(&facts(Source::Server, &[], Some(true))),
            None
        );
    }

    #[test]
    fn the_facts_give_the_places_of_the_beats() {
        let ones = flags("1...1...1...1...1.");
        let stepped = step_through(&mut Bar::new(), 3, &ones);
        let fed: Vec<Option<Place>> = feed(&mut Bar::new(), &ones).into_iter().map(Some).collect();
        assert_eq!(stepped, fed);
    }

    #[test]
    fn each_beat_is_fed_once() {
        let mut bar = in_four();
        let beat = |bar: &mut Bar, beats: &[(u64, bool)]| {
            bar.step(&facts(Source::Server, beats, Some(false)))
                .map(|p| p.beat)
        };
        assert_eq!(beat(&mut bar, &[(7, true)]), Some(1));
        assert_eq!(beat(&mut bar, &[(8, false), (7, true)]), Some(2));
        assert_eq!(beat(&mut bar, &[(8, false), (7, true)]), Some(2));
        assert_eq!(
            beat(&mut bar, &[(9, false), (8, false), (7, true)]),
            Some(3)
        );
    }

    #[test]
    fn beats_of_a_stall_are_fed_oldest_first() {
        let mut stalled = in_four();
        let place = stalled.step(&facts(
            Source::Server,
            &[(7, false), (6, true), (5, false)],
            Some(false),
        ));
        let mut one_by_one = in_four();
        let places = play(
            &mut one_by_one,
            &[
                (false, Some(true)),
                (true, Some(false)),
                (false, Some(false)),
            ],
        );
        assert_eq!(place, Some(places[2]));
        assert_eq!(stalled.beat(false, None), one_by_one.beat(false, None));
    }

    #[test]
    fn the_pulse_queues_no_flag() {
        let mut pulse = in_four();
        let mut fed = in_four();
        for (id, one) in [(1, true), (2, false), (3, false), (4, false)] {
            let place = pulse.step(&facts(Source::Pulse, &[(id, one)], Some(false)));
            assert_eq!(place, Some(fed.beat(one, None)));
        }
        assert!(pulse.beat(false, None).beat == 1, "the count decided");
    }

    #[test]
    fn a_pause_keeps_the_metre() {
        let mut bar = Bar::new();
        let before = step_through(&mut bar, 0, &flags("1...1...1...1..."));
        let paused = bar.step(&facts(Source::Onsets, &[], None));
        assert_eq!(paused, before[15]);
        let after = bar.step(&facts(Source::Server, &[(16, true)], Some(false)));
        assert_eq!(after.map(|p| (p.beat, p.metre)), Some((1, Some(4))));
    }

    #[test]
    fn a_beat_before_a_clear_is_not_fed_again() {
        let mut bar = Bar::new();
        bar.step(&facts(Source::Server, &[(9, true)], Some(false)));
        bar.clear();
        assert_eq!(
            bar.step(&facts(Source::Server, &[(9, true)], Some(false))),
            None
        );
    }

    #[test]
    fn a_long_bar_without_a_queued_flag_goes_on() {
        let mut bar = in_four();
        let places = play(
            &mut bar,
            &[
                (true, Some(false)),
                (false, Some(false)),
                (false, Some(false)),
                (false, Some(false)),
                (false, None),
            ],
        );
        assert_eq!(numbers(&places), [1, 2, 3, 4, 5]);
        assert!(!places[4].last, "beat five of four is past the count");
    }

    #[test]
    fn a_bar_lost_after_a_missing_one_counts_on_without_a_jump() {
        let mut bar = in_four();
        let mut beats = vec![
            (true, Some(false)),
            (false, Some(false)),
            (false, Some(true)),
        ];
        beats.extend([(false, None); 9]);
        let places = play(&mut bar, &beats);
        assert_eq!(numbers(&places), [1, 2, 3, 1, 2, 3, 4, 1, 2, 3, 4, 1]);
        let known: Vec<bool> = places.iter().map(|p| p.known).collect();
        assert_eq!(
            known,
            [true, true, true, true, true, true, true, true, false, false, false, false]
        );
    }
}
