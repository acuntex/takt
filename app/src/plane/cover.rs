//! The cover: a square standing on the plane at the left. Without artwork a sleeve stands there:
//! a flat field with a wedge rising to the right (the initials come with the track change).

use super::layout::Layout;
use crate::bar::Place;
use crate::batch::Batch;
use crate::draw::{tint, Rect};
use crate::music::{Beat, Facts, Hit, Source};

pub const SIDE: f32 = 560.0;
/// The cover's left edge at rest.
pub const X: f32 = 96.0;
/// How far the sky's dots keep from the cover.
const CLEAR: f32 = 8.0;
/// The sleeve's wedge rises to this share of its height at the right.
pub const WEDGE: f32 = 0.65;
/// The sleeve's field and wedge, as brightness Y.
pub const SLEEVE_Y: f32 = 62.0;
pub const WEDGE_Y: f32 = 90.0;

/// Where the cover stands.
pub fn rect(layout: Layout) -> Rect {
    Rect {
        x: layout.x(X),
        y: layout.plane() - SIDE,
        w: SIDE,
        h: SIDE,
    }
}

/// Clears the sky's dots from around the cover, in the sky's colour.
pub fn cut_out(batch: &mut Batch, layout: Layout, sky: [u8; 3]) {
    batch.rect(rect(layout), CLEAR, tint(sky, 1.0));
}

/// The sleeve: its field and the wedge's corners.
pub fn sleeve(layout: Layout) -> (Rect, [(f32, f32); 3]) {
    let r = rect(layout);
    let (left, right, bottom) = (r.x, r.x + r.w, r.y + r.h);
    (
        r,
        [
            (left, bottom),
            (right, bottom),
            (right, bottom - WEDGE * r.h),
        ],
    )
}

/// The sway: degrees at its widest, one side in two beats or one bar (design S 5.4).
pub const SWAY: f32 = 3.6;
/// The knees: px into the floor on a known one; other beats sink by this share plus the rest times
/// their strength; the curve's power.
pub const KNEES: f32 = 22.0;
pub const KNEES_SHARE: f32 = 0.55;
const KNEES_POWER: f32 = 1.25;
/// Before the lock the knees answer a low onset: px at full strength, rise and decay in seconds.
pub const KNEES_ONSET: f32 = 12.0;
pub const ONSET_RISE: f32 = 0.03;
pub const ONSET_DECAY: f32 = 0.12;
/// An onset older than this moves nothing any more.
const ONSET_GONE: f32 = 0.8;
/// Both movements grow over this many beats at the lock and shrink over as many at its loss.
pub const RAMP_BEATS: f32 = 2.0;
/// The beat interval assumed before any is known.
const INTERVAL: f32 = 0.5;
/// The snare's pop: the share the cover grows by, its decay and when it is over.
pub const POP: f32 = 0.02;
pub const POP_DECAY: f32 = 0.12;
const POP_GONE: f32 = 0.6;
/// The hat's band: how much brighter, how long, and where its left top edge may lie as a share of
/// the side.
pub const BAND_LIGHT: f32 = 0.16;
pub const BAND_TIME: f32 = 0.08;
pub const BAND_LEFT: (f32, f32) = (0.1, 0.75);
/// The strength a coming beat has while none is heard yet.
const UNHEARD: f32 = 0.5;

/// How the cover stands in one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moves {
    /// Turned clockwise, about the lower corner of the side it leans to.
    pub degrees: f32,
    /// Px into the floor.
    pub sink: f32,
    /// The share it is grown by.
    pub pop: f32,
    /// The hat's band: its left top edge as a share of the side.
    pub band: Option<f32>,
}

impl Moves {
    pub const REST: Self = Self {
        degrees: 0.0,
        sink: 0.0,
        pop: 0.0,
        band: None,
    };
}

/// The cover's dance on the spot: knees on every beat and a slow sway, both led by the beat and
/// never by a spring; a snare pops it and a hat lights a band. Pure.
pub struct Groove {
    /// How far the movements have grown, 0 to 1 (drawn smoothed).
    ramp: f32,
    /// Seconds between the last two beats.
    interval: f32,
    /// The newest beat's id.
    beat: Option<u64>,
    /// The sway's phase at the newest beat, its step per beat, and how far into the beat it is
    /// (only forwards; past 1 once the beats stop).
    phi: f32,
    step: f32,
    u: f32,
    /// Knees: the newest beat's depth, and the coming one's once fixed.
    depth: f32,
    coming: Option<f32>,
    /// Hats heard, and the age of the last one a frame ago.
    hats: u32,
    hat_age: Option<f32>,
}

impl Groove {
    pub fn new() -> Self {
        Self {
            ramp: 0.0,
            interval: INTERVAL,
            beat: None,
            phi: 0.0,
            step: std::f32::consts::FRAC_PI_2,
            u: 0.0,
            depth: 0.0,
            coming: None,
            hats: 0,
            hat_age: None,
        }
    }

    /// Whether the next beat is known and the music may move the cover.
    pub fn locked(facts: &Facts, playing: bool) -> bool {
        playing && facts.gate && facts.source != Source::Onsets && facts.next.is_some()
    }

    /// The share of the movements drawn, 0 to 1.
    pub fn share(&self) -> f32 {
        super::hand::smooth(self.ramp)
    }

    /// The sway's phase now.
    pub(crate) fn phase(&self) -> f32 {
        self.phi + self.step * self.u
    }

    /// On by `dt` seconds to the moment of `facts`; `place` is that of their newest beat.
    pub fn step(
        &mut self,
        dt: f32,
        facts: &Facts,
        place: Option<Place>,
        gain: f32,
        playing: bool,
    ) -> Moves {
        let locked = Self::locked(facts, playing);
        let newest = facts.beats[0];
        if let (Some(beat), Some(next), true) = (newest, facts.next, locked) {
            self.interval = (beat.age + next.ahead).max(FRAME_LEAST);
        }
        if let Some(beat) = newest.filter(|b| self.beat != Some(b.id)) {
            self.sounded(beat, place);
        }
        if let Some(beat) = newest {
            self.u = self.u.max(beat.age / self.interval);
        }
        let reach = dt / (RAMP_BEATS * self.interval);
        self.ramp += (f32::from(u8::from(locked)) - self.ramp).clamp(-reach, reach);
        let share = self.share() * gain;
        let phase = self.u.fract();
        let depth = if phase < 0.5 {
            self.depth
        } else {
            *self.coming.get_or_insert_with(|| {
                facts.next.map_or(depth(UNHEARD, false), |next| {
                    depth(next.strength, next.downbeat)
                })
            })
        };
        let curve = ((1.0 + (std::f32::consts::TAU * phase).cos()) / 2.0).powf(KNEES_POWER);
        let mut sink = depth * curve * share;
        let heard = if facts.gate { gain } else { 0.0 };
        if !locked {
            if let Some(low) = facts.onsets[0].filter(|o| o.age < ONSET_GONE) {
                let rise = (low.age / ONSET_RISE).min(1.0);
                let knees = KNEES_ONSET * low.strength.min(1.0) * rise;
                sink = sink.max(knees * (-low.age / ONSET_DECAY).exp() * heard);
            }
        }
        let pop = facts.onsets[1]
            .filter(|o| o.age < POP_GONE)
            .map_or(0.0, |mid| {
                POP * mid.strength.min(1.0) * (-mid.age / POP_DECAY).exp() * heard
            });
        Moves {
            degrees: SWAY * self.phase().cos() * share,
            sink,
            pop,
            band: self.hat(facts.onsets[2]).filter(|_| heard > 0.0),
        }
    }

    /// A new beat: the phase goes on from where it is and is pulled to the beat's place.
    fn sounded(&mut self, beat: Beat, place: Option<Place>) {
        if self.beat.is_some() {
            self.phi += self.step * self.u;
        }
        self.beat = Some(beat.id);
        self.u = 0.0;
        self.depth = self
            .coming
            .take()
            .unwrap_or_else(|| depth(beat.strength, beat.downbeat));
        self.step = place.map_or(std::f32::consts::FRAC_PI_2, |p| step(self.phi, p));
    }

    /// The band's left top edge while the last hat is fresh; each new hat has its own place.
    fn hat(&mut self, high: Option<Hit>) -> Option<f32> {
        let high = high?;
        if self.hat_age.is_none_or(|before| high.age + 1e-4 < before) {
            self.hats = self.hats.wrapping_add(1);
        }
        self.hat_age = Some(high.age);
        let spread = (self.hats.wrapping_mul(2_654_435_761) >> 16) as f32 / 65_535.0;
        let (from, to) = BAND_LEFT;
        (high.age < BAND_TIME).then(|| from + (to - from) * spread)
    }
}

/// The shortest beat interval believed, so that nothing divides by zero.
const FRAME_LEAST: f32 = 0.05;

/// The knees' depth for a beat of `strength`; full on a known one.
fn depth(strength: f32, one: bool) -> f32 {
    if one {
        KNEES
    } else {
        KNEES * (KNEES_SHARE + (1.0 - KNEES_SHARE) * strength.clamp(0.0, 1.0))
    }
}

/// The sway's step for the beat at `place` while its phase is `phi`: half a turn per side, a side
/// being two beats in an even metre and one bar in an odd one; off its place it runs between 0.5
/// and 1.5 times as fast until it fits.
fn step(phi: f32, place: Place) -> f32 {
    use std::f32::consts::PI;
    let sides = if place.count % 2 == 1 { place.count } else { 2 } as f32;
    let at = (place.beat.saturating_sub(1) as f32) % sides / sides;
    let err = (phi / PI - at + 0.5).rem_euclid(1.0) - 0.5;
    PI / sides * (1.0 - (err * sides).clamp(-0.5, 0.5))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cover_stands_on_the_plane() {
        let layout = Layout { dx: 12.0, dy: -5.0 };
        let r = rect(layout);
        assert_eq!(r.y + r.h, layout.plane());
        assert_eq!(r.x, X + 12.0);
        assert_eq!((r.w, r.h), (SIDE, SIDE));
    }

    #[test]
    fn the_wedge_rises_to_the_right_within_the_sleeve() {
        let (field, [a, b, c]) = sleeve(Layout { dx: 0.0, dy: 0.0 });
        let inside = |(x, y): (f32, f32)| {
            x >= field.x && x <= field.x + field.w && y >= field.y && y <= field.y + field.h
        };
        assert!([a, b, c].into_iter().all(inside));
        // Flat at the bottom, high at the right.
        assert_eq!(a.1, b.1);
        assert!(c.1 < b.1 && c.0 == b.0);
        assert!(c.1 > field.y, "the wedge does not reach the top");
        assert_eq!(b.1 - c.1, WEDGE * SIDE);
    }

    #[test]
    fn the_cut_out_keeps_its_distance_around_the_cover() {
        use crate::batch::tests::{coverage, top};
        let layout = Layout { dx: -9.0, dy: 4.0 };
        let mut batch = Batch::default();
        cut_out(&mut batch, layout, [10, 20, 30]);
        let r = rect(layout);
        let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        for (by, share) in [(CLEAR - 1.0, 1.0), (CLEAR + 1.0, 0.0)] {
            let reach = SIDE / 2.0 + by;
            for at in [
                (x - reach, y),
                (x + reach, y),
                (x, y - reach),
                (x - reach, r.y),
                (r.x + r.w, y - reach),
            ] {
                assert_eq!(coverage(&batch, at), share, "{at:?} by {by}");
            }
        }
        assert_eq!(top(&batch, (x, y)), Some([10, 20, 30, 255]));
    }

    mod groove {
        use super::super::*;
        use crate::bar::{tests::SEQUENCES, Bar};
        use crate::music::{Beat, FPeak, Hit, Next, Source};
        use crate::react::BANDS;
        use std::f32::consts::PI;

        const FRAME: f32 = 0.02;
        /// The first beat sounds here.
        const START: f32 = 1.0;

        /// Beats with flagged ones as `ones` says, played to a groove at 50 frames a second.
        struct Dance {
            groove: Groove,
            bar: Bar,
            frame: u32,
            period: f32,
            ones: Vec<bool>,
            /// Where beat `i` really sounds, in periods off the one announced.
            off: fn(usize) -> f32,
            strength: f32,
            source: Source,
            gain: f32,
            gate: bool,
            playing: bool,
            /// Onsets (low, mid, high) at these seconds, with strength 1.
            onsets: [Vec<f32>; 3],
            moves: Moves,
        }

        fn on_time(_: usize) -> f32 {
            0.0
        }

        impl Dance {
            fn new(bpm: f32, ones: &str) -> Self {
                Self {
                    groove: Groove::new(),
                    bar: Bar::new(),
                    frame: 0,
                    period: 60.0 / bpm,
                    ones: ones.chars().map(|c| c == '1').collect(),
                    off: on_time,
                    strength: 1.0,
                    source: Source::Server,
                    gain: 1.0,
                    gate: true,
                    playing: true,
                    onsets: Default::default(),
                    moves: Moves::REST,
                }
            }

            fn steady(bpm: f32, metre: usize, beats: usize) -> Self {
                let ones: String = (0..beats)
                    .map(|i| if i % metre == 0 { '1' } else { '.' })
                    .collect();
                Self::new(bpm, &ones)
            }

            fn t(&self) -> f32 {
                self.frame as f32 * FRAME
            }

            /// When beat `i` sounds, and when it was announced.
            fn sounds(&self, i: usize) -> f32 {
                START + (i as f32 + (self.off)(i)) * self.period
            }

            fn announced(&self, i: usize) -> f32 {
                START + i as f32 * self.period
            }

            fn facts(&self) -> Facts {
                let t = self.t();
                let n = self.ones.len();
                let sounded = (0..n).filter(|&i| self.sounds(i) <= t + 1e-4).count();
                let beats = [1, 2, 3].map(|back| {
                    let i = sounded.checked_sub(back)?;
                    Some(Beat {
                        id: i as u64,
                        age: t - self.sounds(i),
                        strength: self.strength,
                        downbeat: self.ones[i],
                    })
                });
                let beating = self.source != Source::Onsets;
                let next = (beating && sounded < n).then(|| Next {
                    ahead: (self.announced(sounded) - t).max(0.0),
                    strength: self.strength,
                    downbeat: self.ones[sounded],
                });
                let onsets = [0, 1, 2].map(|band| {
                    let at = self.onsets[band].iter().rev().find(|&&at| at <= t + 1e-4)?;
                    Some(Hit {
                        age: t - at,
                        strength: 1.0,
                    })
                });
                Facts {
                    source: self.source,
                    confidence: 1.0,
                    downbeats: true,
                    beats: if beating { beats } else { [None; 3] },
                    next,
                    onsets,
                    levels: [0.0; BANDS],
                    f_peak: FPeak {
                        hz: 0.0,
                        amplitude: 0.0,
                    },
                    loudness: 0.5,
                    gate: self.gate,
                    energy: 0.5,
                }
            }

            fn step(&mut self) -> Moves {
                self.frame += 1;
                let facts = self.facts();
                let place = self.bar.step(&facts);
                self.moves = self
                    .groove
                    .step(FRAME, &facts, place, self.gain, self.playing);
                self.moves
            }

            /// On to `after` seconds after beat `i` was announced.
            fn to(&mut self, i: usize, after: f32) -> Moves {
                while self.t() + FRAME / 2.0 < self.announced(i) + after {
                    self.step();
                }
                self.moves
            }
        }

        fn near(a: f32, b: f32, by: f32) -> bool {
            (a - b).abs() <= by
        }

        #[test]
        fn deepest_exactly_on_the_beat() {
            let mut dance = Dance::steady(100.0, 4, 40);
            dance.ones = vec![false; 40];
            let at = dance.to(20, 0.0).sink;
            assert!(near(at, KNEES, 1e-3), "{at}");
            let half = dance.to(20, dance.period / 2.0).sink;
            assert!(near(half, 0.0, 1e-3), "{half}");
            let mut deepest: f32 = 0.0;
            while dance.t() < dance.announced(30) {
                deepest = deepest.max(dance.step().sink);
            }
            assert!(deepest <= KNEES + 1e-3, "{deepest}");
        }

        #[test]
        fn a_known_one_sinks_full_depth_a_plain_beat_less() {
            let mut dance = Dance::steady(100.0, 4, 40);
            dance.strength = 0.0;
            let one = dance.to(20, 0.0).sink;
            let plain = dance.to(21, 0.0).sink;
            assert!(near(one, KNEES, 1e-3), "{one}");
            assert!(near(plain, KNEES * KNEES_SHARE, 1e-3), "{plain}");
        }

        /// The largest change of the angle in one frame that the phase and the ramp allow.
        fn allowed(period: f32) -> f32 {
            SWAY * (1.5 * PI * FRAME / period + 1.5 * FRAME / (RAMP_BEATS * period)) + 1e-3
        }

        fn early_and_late(i: usize) -> f32 {
            [0.0, 0.15, -0.15, 0.08, -0.1][i % 5]
        }

        #[test]
        fn the_sway_never_jumps() {
            for (name, ones) in SEQUENCES {
                for bpm in [60.0, 100.0, 170.0] {
                    for off in [on_time as fn(usize) -> f32, early_and_late] {
                        let mut dance = Dance::new(bpm, ones);
                        dance.off = off;
                        let (mut angle, mut phase) = (0.0, 0.0);
                        let end = dance.announced(ones.len()) + 3.0 * dance.period;
                        while dance.t() < end {
                            let now = dance.step().degrees;
                            let turned = dance.groove.phase();
                            assert!(
                                (now - angle).abs() <= allowed(dance.period),
                                "{name} at {bpm}: {angle} to {now} at {}",
                                dance.t()
                            );
                            assert!(turned >= phase, "{name} at {bpm}: phase back");
                            (angle, phase) = (now, turned);
                        }
                    }
                }
            }
        }

        #[test]
        fn outermost_on_the_first_beat_of_a_side() {
            let mut four = Dance::steady(100.0, 4, 60);
            let (one, three) = (four.to(40, 0.0).degrees, four.to(42, 0.0).degrees);
            assert!(near(one.abs(), SWAY, 0.05 * SWAY), "{one}");
            assert!(near(three, -one, 0.05 * SWAY), "{one} {three}");
            let mut three = Dance::steady(100.0, 3, 60);
            let (a, b) = (three.to(39, 0.0).degrees, three.to(42, 0.0).degrees);
            assert!(near(a.abs(), SWAY, 0.05 * SWAY), "{a}");
            assert!(near(b, -a, 0.05 * SWAY), "{a} {b}");
        }

        #[test]
        fn grows_over_two_beats_and_shrinks_over_two() {
            let mut dance = Dance::steady(100.0, 4, 20);
            // The pulse locks at beat 0.
            dance.source = Source::Onsets;
            dance.to(0, -FRAME);
            dance.source = Source::Server;
            assert!(dance.to(0, 0.0).degrees.abs() < 0.01);
            assert!(dance.groove.share() < 0.01);
            dance.to(1, 0.0);
            let one = dance.groove.share();
            assert!(one > 0.2 && one < 0.8, "{one}");
            dance.to(2, FRAME);
            assert!(near(dance.groove.share(), 1.0, 1e-3));
            // The beats end: no next one is known from beat 20 on.
            dance.to(19, 0.0);
            dance.to(20, 2.0 * dance.period + FRAME);
            assert_eq!(dance.groove.share(), 0.0);
            assert_eq!(dance.moves.degrees, 0.0);
        }

        #[test]
        fn upright_without_a_known_next_beat() {
            let mut dance = Dance::steady(100.0, 4, 20);
            dance.source = Source::Onsets;
            for _ in 0..500 {
                assert_eq!(dance.step().degrees, 0.0);
            }
        }

        #[test]
        fn before_the_lock_the_knees_answer_a_low_onset() {
            let mut dance = Dance::steady(100.0, 4, 20);
            dance.source = Source::Onsets;
            // Heard a rise before a frame, so that frame sees it at its top.
            dance.onsets[0] = vec![2.0 - ONSET_RISE];
            while dance.t() + FRAME / 2.0 < 2.0 {
                dance.step();
            }
            assert!(near(
                dance.moves.sink,
                KNEES_ONSET * (-ONSET_RISE / ONSET_DECAY).exp(),
                1e-2
            ));
            while dance.t() + FRAME / 2.0 < 2.0 + ONSET_DECAY {
                dance.step();
            }
            let later = KNEES_ONSET * (-(ONSET_RISE + ONSET_DECAY) / ONSET_DECAY).exp();
            assert!(near(dance.moves.sink, later, 1e-2), "{}", dance.moves.sink);
            // Locked: a low onset leaves the knees to the beats.
            let mut locked = Dance::steady(100.0, 4, 40);
            locked.onsets[0] = vec![locked.announced(20) + locked.period / 2.0];
            let quiet = locked.to(20, locked.period / 2.0 + ONSET_RISE).sink;
            assert!(quiet < 1.0, "{quiet}");
        }

        #[test]
        fn the_snare_pops_the_cover() {
            let mut dance = Dance::steady(100.0, 4, 20);
            dance.onsets[1] = vec![2.0];
            while dance.t() + FRAME / 2.0 < 2.0 {
                dance.step();
            }
            assert!(near(dance.moves.pop, POP, 1e-5), "{}", dance.moves.pop);
            while dance.t() + FRAME / 2.0 < 2.0 + POP_DECAY {
                dance.step();
            }
            assert!(near(dance.moves.pop, POP * (-1.0f32).exp(), 1e-4));
        }

        #[test]
        fn the_hat_lights_a_band_for_a_moment_and_the_same_each_time() {
            let bands = || {
                let mut dance = Dance::steady(100.0, 4, 20);
                dance.onsets[2] = (0..12).map(|i| 1.0 + i as f32 * 0.3).collect();
                let mut seen = Vec::new();
                while dance.t() < 5.0 {
                    let moves = dance.step();
                    let since = dance.onsets[2]
                        .iter()
                        .rev()
                        .find(|&&at| at <= dance.t() + 1e-4)
                        .map(|at| dance.t() - at);
                    let lit = since.is_some_and(|s| s < BAND_TIME);
                    // At the very end of a band a frame may round either way.
                    if since.is_none_or(|s| (s - BAND_TIME).abs() > 1e-3) {
                        assert_eq!(moves.band.is_some(), lit, "at {}", dance.t());
                    }
                    if let Some(edge) = moves.band {
                        assert!((BAND_LEFT.0..=BAND_LEFT.1).contains(&edge));
                        if since.is_some_and(|s| s < 1e-4) {
                            seen.push(edge);
                        }
                    }
                }
                seen
            };
            let first = bands();
            assert_eq!(first.len(), 12);
            assert_eq!(first, bands());
            assert!(first.windows(2).any(|w| w[0] != w[1]), "{first:?}");
        }

        #[test]
        fn still_with_the_setting_off() {
            let mut dance = Dance::steady(100.0, 4, 40);
            dance.gain = 0.0;
            dance.onsets = [vec![0.5, 1.5, 2.5], vec![1.0, 2.0], vec![1.2, 2.2]];
            for _ in 0..1500 {
                assert_eq!(dance.step(), Moves::REST, "at {}", dance.t());
            }
        }

        #[test]
        fn the_gate_and_a_pause_ease_it_upright() {
            for quiet in [true, false] {
                let mut dance = Dance::steady(100.0, 4, 60);
                dance.to(20, 0.0);
                assert!(near(dance.moves.degrees.abs(), SWAY, 0.05 * SWAY));
                if quiet {
                    dance.gate = false;
                } else {
                    dance.playing = false;
                }
                let mut angle = dance.moves.degrees;
                while dance.t() < dance.announced(22) + FRAME {
                    let now = dance.step().degrees;
                    assert!((now - angle).abs() <= allowed(dance.period));
                    angle = now;
                }
                assert_eq!(dance.moves.degrees, 0.0);
                assert_eq!(dance.moves.sink, 0.0);
            }
        }
    }
}
