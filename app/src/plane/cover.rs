//! The cover: a square standing on the plane at the left. Without artwork a sleeve stands there:
//! a flat field with a wedge rising to the right and the artist's initials.

use super::layout::Layout;
use crate::bar::Place;
use crate::batch::{Batch, Ink};
use crate::draw::Rect;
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
/// The initials' size, and their left edge and baseline in the sleeve.
pub const INITIALS_SIZE: i32 = 250;
pub const INITIALS_AT: (f32, f32) = (40.0, 400.0);

/// Where the cover stands.
pub fn rect(layout: Layout) -> Rect {
    Rect {
        x: layout.x(X),
        y: layout.plane() - SIDE,
        w: SIDE,
        h: SIDE,
    }
}

/// Where the cover stands as it moves: its rectangle (grown by the pop about its bottom centre,
/// down by the knees and as far as the stage sinks it), the corner it turns about and how far,
/// clockwise.
pub fn placed(layout: Layout, moves: &Moves) -> (Rect, (f32, f32), f32) {
    let rest = rect(layout);
    let side = SIDE * (1.0 + moves.pop);
    let r = Rect {
        x: rest.x + (SIDE - side) / 2.0,
        y: rest.y + SIDE - side + moves.knees + moves.sink,
        w: side,
        h: side,
    };
    let bottom = r.y + r.h;
    let pivot = if moves.degrees > 0.0 {
        (r.x + r.w, bottom)
    } else {
        (r.x, bottom)
    };
    (r, pivot, moves.degrees)
}

/// `p` turned clockwise by `degrees` about `pivot`, as `tilt::quad` turns.
fn turn(p: (f32, f32), pivot: (f32, f32), degrees: f32) -> (f32, f32) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (dx, dy) = (p.0 - pivot.0, p.1 - pivot.1);
    (pivot.0 + dx * cos - dy * sin, pivot.1 + dx * sin + dy * cos)
}

/// The moved cover's corners: top left, top right, bottom right, bottom left.
pub fn corners(layout: Layout, moves: &Moves) -> [(f32, f32); 4] {
    let (r, pivot, degrees) = placed(layout, moves);
    let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.w, r.y + r.h);
    [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|p| turn(p, pivot, degrees))
}

/// Clears the sky's dots from around the moved cover, in the sky's colour.
pub fn cut_out(batch: &mut Batch, layout: Layout, moves: &Moves, sky: impl Into<Ink>) {
    batch.polygon(&corners(layout, moves), CLEAR, sky);
}

/// The band's width at the top and how far its bottom lies to the left, as shares of the side.
pub const BAND_WIDTH: f32 = 0.2;
pub const BAND_SLANT: f32 = 0.25;

/// The hat's band on the moved cover: a slanted parallelogram cut to the cover, at most six
/// corners.
#[derive(Debug, Clone, Copy)]
pub struct Band {
    corners: [(f32, f32); 6],
    len: usize,
}

impl Band {
    pub fn points(&self) -> &[(f32, f32)] {
        &self.corners[..self.len]
    }
}

/// The band of `moves`, if a hat lit one.
pub fn band(layout: Layout, moves: &Moves) -> Option<Band> {
    let left = moves.band?;
    // In the cover's own shares: x from its left, y from its top.
    let shape = [
        (left, 0.0),
        (left + BAND_WIDTH, 0.0),
        (left + BAND_WIDTH - BAND_SLANT, 1.0),
        (left - BAND_SLANT, 1.0),
    ];
    let mut cut = Band {
        corners: [(0.0, 0.0); 6],
        len: 0,
    };
    // Cut to 0 <= x <= 1, one side after the other (y lies within the cover already).
    let mut kept = [(0.0, 0.0); 6];
    let mut n = 0;
    clip(&shape, &mut kept, &mut n, |p| p.0, 0.0);
    let once = kept;
    clip(&once[..n], &mut cut.corners, &mut cut.len, |p| -p.0, -1.0);
    let (r, pivot, degrees) = placed(layout, moves);
    for p in &mut cut.corners[..cut.len] {
        *p = turn((r.x + p.0 * r.w, r.y + p.1 * r.h), pivot, degrees);
    }
    (cut.len >= 3).then_some(cut)
}

/// Keeps the part of the convex outline `from` where `side(p) >= at`, into `into`.
fn clip(
    from: &[(f32, f32)],
    into: &mut [(f32, f32); 6],
    len: &mut usize,
    side: impl Fn((f32, f32)) -> f32,
    at: f32,
) {
    *len = 0;
    for (i, &a) in from.iter().enumerate() {
        let b = from[(i + 1) % from.len()];
        let (da, db) = (side(a) - at, side(b) - at);
        if da >= 0.0 {
            into[*len] = a;
            *len += 1;
        }
        if (da >= 0.0) != (db >= 0.0) {
            let k = da / (da - db);
            into[*len] = (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k);
            *len += 1;
        }
    }
}

/// Corners of a flat shape on the screen.
pub type Outline<const N: usize> = [(f32, f32); N];

/// The sleeve as the cover moves: its field (as `corners`) and the wedge's corners.
pub fn sleeve(layout: Layout, moves: &Moves) -> (Outline<4>, Outline<3>) {
    let (r, pivot, degrees) = placed(layout, moves);
    let (left, right, bottom) = (r.x, r.x + r.w, r.y + r.h);
    let wedge = [
        (left, bottom),
        (right, bottom),
        (right, bottom - WEDGE * r.h),
    ];
    (
        corners(layout, moves),
        wedge.map(|p| turn(p, pivot, degrees)),
    )
}

/// The first letters or digits of the first two words of `artist`, in upper case; a sign such as
/// "&" is no word.
pub fn initials(artist: &str) -> String {
    let first = |word: &str| word.chars().find(|c| c.is_alphanumeric());
    artist
        .split_whitespace()
        .filter_map(first)
        .take(2)
        .filter_map(|c| c.to_uppercase().next())
        .collect()
}

/// Where the initials' picture of `size`, whose baseline lies `ascent` below its top, stands on the
/// moved sleeve; it turns with it about the corner of `placed`.
pub fn letters(layout: Layout, moves: &Moves, size: (f32, f32), ascent: f32) -> Rect {
    let (r, ..) = placed(layout, moves);
    let scale = r.w / SIDE;
    let (left, baseline) = INITIALS_AT;
    Rect {
        x: r.x + left * scale,
        y: r.y + (baseline - ascent) * scale,
        w: size.0 * scale,
        h: size.1 * scale,
    }
}

/// The sway: degrees at its widest, one side in two beats or one bar (design S 5.4).
pub const SWAY: f32 = 3.6;
/// The knees: px the cover goes down on a known one; other beats take this share plus the rest times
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
    /// The knees: px the cover is down on the beat, before the floor and whole.
    pub knees: f32,
    /// Px the whole cover is down, behind the floor: a change of the stage, never the dance.
    pub sink: f32,
    /// The share it is grown by.
    pub pop: f32,
    /// The hat's band: its left top edge as a share of the side.
    pub band: Option<f32>,
}

impl Moves {
    pub const REST: Self = Self {
        degrees: 0.0,
        knees: 0.0,
        sink: 0.0,
        pop: 0.0,
        band: None,
    };

    /// Whether the cover is drawn before the floor: it dances on it, whole, and goes behind it only
    /// while the stage sinks it (a track change, a lost link).
    pub fn before_the_floor(&self) -> bool {
        self.sink <= 0.0
    }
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
            let before = self.u.floor();
            self.u = self.u.max(beat.age / self.interval);
            // Once the beats stop the knees go on in beats of their own: each takes the depth it
            // was falling into, as a beat that sounds does.
            if self.u.floor() > before {
                self.depth = self.coming.take().unwrap_or(self.depth);
            }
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
        let mut knees = depth * curve * share;
        let heard = if facts.gate { gain } else { 0.0 };
        if !locked {
            if let Some(low) = facts.onsets[0].filter(|o| o.age < ONSET_GONE) {
                let rise = (low.age / ONSET_RISE).min(1.0);
                let bent = KNEES_ONSET * low.strength.min(1.0) * rise;
                knees = knees.max(bent * (-low.age / ONSET_DECAY).exp() * heard);
            }
        }
        let pop = facts.onsets[1]
            .filter(|o| o.age < POP_GONE)
            .map_or(0.0, |mid| {
                POP * mid.strength.min(1.0) * (-mid.age / POP_DECAY).exp() * heard
            });
        Moves {
            degrees: SWAY * self.phase().cos() * share,
            knees,
            sink: 0.0,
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
        if self.hat_age.is_none_or(|before| high.age < before) {
            self.hats = self.hats.wrapping_add(1);
        }
        self.hat_age = Some(high.age);
        let spread = (self.hats.wrapping_mul(2_654_435_761) >> 16) as f32 / 65_535.0;
        let (from, to) = BAND_LEFT;
        (high.age < BAND_TIME).then_some(from + (to - from) * spread)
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
    // How far off its place, in sides: the nearest way round, -0.5 to 0.5.
    let off = phi / PI - at;
    let err = off - off.round();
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
        let layout = Layout { dx: 0.0, dy: 0.0 };
        let (field, [a, b, c]) = sleeve(layout, &Moves::REST);
        let r = rect(layout);
        assert_eq!(field, corners(layout, &Moves::REST));
        let inside = |(x, y): (f32, f32)| x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h;
        assert!([a, b, c].into_iter().all(inside));
        // Flat at the bottom, high at the right.
        assert_eq!(a.1, b.1);
        assert!(c.1 < b.1 && c.0 == b.0);
        assert!(c.1 > r.y, "the wedge does not reach the top");
        assert_eq!(b.1 - c.1, WEDGE * SIDE);
    }

    #[test]
    fn the_sleeve_turns_and_sinks_with_the_cover() {
        let layout = Layout { dx: 3.0, dy: 2.0 };
        let moves = Moves {
            degrees: -SWAY,
            knees: 11.0,
            sink: 4.0,
            pop: POP,
            band: None,
        };
        let (field, [a, b, _]) = sleeve(layout, &moves);
        let c = corners(layout, &moves);
        assert_eq!(field, c);
        let near =
            |p: (f32, f32), q: (f32, f32)| (p.0 - q.0).abs() < 1e-3 && (p.1 - q.1).abs() < 1e-3;
        assert!(near(a, c[3]) && near(b, c[2]), "{a:?} {b:?} {c:?}");
    }

    #[test]
    fn the_initials_are_those_of_the_first_two_words() {
        for (artist, expected) in [
            ("Mara Vell", "MV"),
            ("mono", "M"),
            ("a b c", "AB"),
            ("Okonkwo & The Tides", "OT"),
            ("(The) 5th", "T5"),
            ("!!!", ""),
            ("  ", ""),
            ("", ""),
            ("\u{e9}lan vital", "\u{c9}V"),
            ("\u{df}a", "S"),
        ] {
            assert_eq!(initials(artist), expected, "{artist:?}");
        }
    }

    #[test]
    fn the_initials_lie_in_the_sleeve_as_it_moves() {
        let layout = Layout { dx: 5.0, dy: -3.0 };
        let (size, ascent) = ((300.0, 280.0), 240.0);
        let rest = letters(layout, &Moves::REST, size, ascent);
        let r = rect(layout);
        assert_eq!(
            (rest.x, rest.w, rest.h),
            (r.x + INITIALS_AT.0, 300.0, 280.0)
        );
        assert_eq!(rest.y + ascent, r.y + INITIALS_AT.1);
        for moves in [
            Moves::REST,
            Moves {
                knees: KNEES,
                sink: 300.0,
                pop: POP,
                ..Moves::REST
            },
        ] {
            let (r, ..) = placed(layout, &moves);
            let l = letters(layout, &moves, size, ascent);
            assert!(l.x > r.x && l.y > r.y && l.x + l.w < r.x + r.w && l.y + l.h < r.y + r.h);
            // At the same place and size in the sleeve's own shares.
            let share = |v: f32, side: f32| v / side;
            assert!((share(l.w, r.w) - 300.0 / SIDE).abs() < 1e-5);
            assert!((share(l.h, r.h) - 280.0 / SIDE).abs() < 1e-5);
            assert!((share(l.x - r.x, r.w) - INITIALS_AT.0 / SIDE).abs() < 1e-5);
            assert!((share(l.y - r.y, r.h) - (INITIALS_AT.1 - ascent) / SIDE).abs() < 1e-5);
        }
    }

    #[test]
    fn the_cut_out_keeps_its_distance_around_the_cover() {
        use crate::batch::tests::{coverage, top};
        use crate::draw::tint;
        let layout = Layout { dx: -9.0, dy: 4.0 };
        let mut batch = Batch::default();
        cut_out(&mut batch, layout, &Moves::REST, tint([10, 20, 30], 1.0));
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

    mod moved {
        use super::super::*;
        use crate::batch::tests::coverage;
        use crate::draw::tint;

        const AT: Layout = Layout { dx: 7.0, dy: -3.0 };

        fn turned(degrees: f32) -> Moves {
            Moves {
                degrees,
                ..Moves::REST
            }
        }

        fn near(a: (f32, f32), b: (f32, f32)) -> bool {
            (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
        }

        #[test]
        fn at_rest_it_stands_where_it_stood() {
            let (r, _, degrees) = placed(AT, &Moves::REST);
            let rest = rect(AT);
            assert_eq!((r.x, r.y, r.w, r.h), (rest.x, rest.y, rest.w, rest.h));
            assert_eq!(degrees, 0.0);
        }

        #[test]
        fn the_cover_turns_about_the_corner_it_leans_to() {
            let r = rect(AT);
            let (right, left) = ((r.x + r.w, r.y + r.h), (r.x, r.y + r.h));
            // Corners: top left, top right, bottom right, bottom left.
            let leans_right = corners(AT, &turned(SWAY));
            assert!(near(leans_right[2], right), "{leans_right:?}");
            assert!(leans_right[3].1 < left.1, "the other corner lifts");
            assert!(leans_right[0].0 > r.x, "the top goes right");
            let leans_left = corners(AT, &turned(-SWAY));
            assert!(near(leans_left[3], left), "{leans_left:?}");
            assert!(leans_left[2].1 < right.1);
            let (_, pivot, _) = placed(AT, &turned(-SWAY));
            assert!(near(pivot, left));
        }

        #[test]
        fn clip_keeps_the_side_it_is_asked_for() {
            // A unit square cut at x = 0.25: the right part stays, corner for corner, with the
            // two new points where the cut crosses the edges.
            let square = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
            let mut into = [(9.0, 9.0); 6];
            let mut len = 0;
            clip(&square, &mut into, &mut len, |p| p.0, 0.25);
            let want = [(0.25, 0.0), (1.0, 0.0), (1.0, 1.0), (0.25, 1.0)];
            assert_eq!(len, 4, "{:?}", &into[..len]);
            for (got, want) in into[..len].iter().zip(want) {
                assert!(near(*got, want), "{:?} against {want:?}", &into[..len]);
            }
        }

        #[test]
        fn the_corners_are_those_the_picture_is_drawn_in() {
            // Far turns too, where a cosine is far from 1: the cut-out, the sleeve and the band must
            // lie exactly on the picture `draw_tilted` puts there.
            for degrees in [-SWAY, SWAY, -30.0, 30.0, 60.0] {
                let moves = Moves {
                    degrees,
                    knees: KNEES,
                    sink: 6.0,
                    pop: POP,
                    band: None,
                };
                let (r, pivot, turned) = placed(AT, &moves);
                let q = crate::tilt::quad(r, pivot, turned, 0.0);
                let c = corners(AT, &moves);
                // `quad` lists top left, top right, bottom left, bottom right.
                for (corner, [x, y, _, _]) in [c[0], c[1], c[3], c[2]].into_iter().zip(q) {
                    assert!(
                        near(corner, (x, y)),
                        "{degrees}: {corner:?} against {x} {y}"
                    );
                }
            }
        }

        #[test]
        fn the_raised_corner_lifts_by_its_side_times_the_sine() {
            let r = rect(AT);
            let c = corners(AT, &turned(SWAY));
            let lift = r.y + r.h - c[3].1;
            assert!(
                (lift - SIDE * SWAY.to_radians().sin()).abs() < 1e-2,
                "{lift}"
            );
            assert!(lift > 34.0 && lift < 36.0, "{lift}");
        }

        #[test]
        fn the_pop_grows_about_the_bottom_centre() {
            let moves = Moves {
                pop: POP,
                ..Moves::REST
            };
            let (r, _, _) = placed(AT, &moves);
            let rest = rect(AT);
            assert!((r.w - SIDE * (1.0 + POP)).abs() < 1e-3 && r.w == r.h);
            assert!((r.x + r.w / 2.0 - (rest.x + rest.w / 2.0)).abs() < 1e-3);
            assert!((r.y + r.h - (rest.y + rest.h)).abs() < 1e-3);
        }

        #[test]
        fn the_knees_move_the_whole_cover_down_and_keep_its_shape() {
            for degrees in [-SWAY, 0.0, SWAY] {
                let moves = Moves {
                    knees: KNEES,
                    ..turned(degrees)
                };
                let (r, _, _) = placed(AT, &moves);
                assert_eq!((r.w, r.h), (SIDE, SIDE));
                let (bent, up) = (corners(AT, &moves), corners(AT, &turned(degrees)));
                for (a, b) in bent.iter().zip(up) {
                    assert!(near(*a, (b.0, b.1 + KNEES)), "{a:?} {b:?}");
                }
            }
        }

        #[test]
        fn the_dance_is_before_the_floor_and_only_the_stage_puts_it_behind() {
            let dancing = Moves {
                degrees: SWAY,
                knees: KNEES,
                pop: POP,
                ..Moves::REST
            };
            assert!(Moves::REST.before_the_floor() && dancing.before_the_floor());
            for sink in [0.1, SIDE] {
                assert!(!Moves { sink, ..dancing }.before_the_floor());
            }
        }

        #[test]
        fn sinking_moves_the_whole_cover_down() {
            let moves = Moves {
                sink: 40.0,
                degrees: SWAY,
                ..Moves::REST
            };
            let (sunk, up) = (corners(AT, &moves), corners(AT, &turned(SWAY)));
            for (a, b) in sunk.iter().zip(up) {
                assert!(near(*a, (b.0, b.1 + 40.0)), "{a:?} {b:?}");
            }
        }

        #[test]
        fn the_cut_out_follows_the_turned_cover() {
            let moves = Moves {
                degrees: -SWAY,
                knees: KNEES,
                ..Moves::REST
            };
            let mut batch = Batch::default();
            cut_out(&mut batch, AT, &moves, tint([1, 2, 3], 1.0));
            let c = corners(AT, &moves);
            for i in 0..4 {
                let (a, b) = (c[i], c[(i + 1) % 4]);
                let mid = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
                let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
                // Outward normal of a clockwise outline on a y-down screen.
                let out = ((b.1 - a.1) / len, -(b.0 - a.0) / len);
                for (by, share) in [(CLEAR - 1.0, 1.0), (CLEAR + 1.0, 0.0)] {
                    let at = (mid.0 + out.0 * by, mid.1 + out.1 * by);
                    assert_eq!(coverage(&batch, at), share, "edge {i} by {by}");
                }
            }
        }

        #[test]
        fn the_band_stays_inside_the_cover() {
            for degrees in [-SWAY, 0.0, SWAY] {
                for i in 0..=20 {
                    let left = i as f32 / 20.0;
                    let moves = Moves {
                        degrees,
                        knees: KNEES,
                        sink: 5.0,
                        pop: POP,
                        band: Some(left),
                    };
                    let band = band(AT, &moves).expect("a band");
                    let c = corners(AT, &moves);
                    assert!(band.points().len() >= 3);
                    for p in band.points() {
                        for k in 0..4 {
                            let (a, b) = (c[k], c[(k + 1) % 4]);
                            let cross = (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
                            let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
                            assert!(cross / len >= -1e-3, "{p:?} outside edge {k} at {left}");
                        }
                    }
                }
            }
            assert!(band(AT, &Moves::REST).is_none());
        }

        #[test]
        fn the_band_slants_from_its_left_top_edge() {
            let moves = Moves {
                band: Some(0.5),
                ..Moves::REST
            };
            let r = rect(AT);
            let band = band(AT, &moves).unwrap();
            let p = band.points();
            assert!(near(p[0], (r.x + 0.5 * SIDE, r.y)), "{p:?}");
            assert!(near(p[1], (r.x + (0.5 + BAND_WIDTH) * SIDE, r.y)));
            assert!(near(
                p[2],
                (r.x + (0.5 + BAND_WIDTH - BAND_SLANT) * SIDE, r.y + SIDE)
            ));
            assert!(near(p[3], (r.x + (0.5 - BAND_SLANT) * SIDE, r.y + SIDE)));
        }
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
            let at = dance.to(20, 0.0).knees;
            assert!(near(at, KNEES, 1e-3), "{at}");
            let half = dance.to(20, dance.period / 2.0).knees;
            assert!(near(half, 0.0, 1e-3), "{half}");
            let mut deepest: f32 = 0.0;
            while dance.t() < dance.announced(30) {
                deepest = deepest.max(dance.step().knees);
            }
            assert!(deepest <= KNEES + 1e-3, "{deepest}");
        }

        #[test]
        fn a_known_one_bends_the_knees_fully_a_plain_beat_less() {
            let mut dance = Dance::steady(100.0, 4, 40);
            dance.strength = 0.0;
            let one = dance.to(20, 0.0).knees;
            let plain = dance.to(21, 0.0).knees;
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
            // Half way after one beat: the ramp spans two.
            let one = dance.groove.share();
            assert!((one - 0.5).abs() < 0.05, "{one}");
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
                dance.moves.knees,
                KNEES_ONSET * (-ONSET_RISE / ONSET_DECAY).exp(),
                1e-2
            ));
            while dance.t() + FRAME / 2.0 < 2.0 + ONSET_DECAY {
                dance.step();
            }
            let later = KNEES_ONSET * (-(ONSET_RISE + ONSET_DECAY) / ONSET_DECAY).exp();
            assert!(
                near(dance.moves.knees, later, 1e-2),
                "{}",
                dance.moves.knees
            );
            // Locked: a low onset leaves the knees to the beats.
            let mut locked = Dance::steady(100.0, 4, 40);
            locked.onsets[0] = vec![locked.announced(20) + locked.period / 2.0];
            let quiet = locked.to(20, locked.period / 2.0 + ONSET_RISE).knees;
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
        fn a_hat_keeps_its_place_while_it_lights() {
            let mut dance = Dance::steady(100.0, 4, 20);
            dance.onsets[2] = vec![2.0, 2.5];
            let mut lit = Vec::new();
            while dance.t() < 2.4 {
                if let Some(edge) = dance.step().band {
                    lit.push(edge);
                }
            }
            assert!(lit.len() >= 3, "{lit:?}");
            assert!(lit.windows(2).all(|w| w[0] == w[1]), "{lit:?}");
            // A frame that repeats the moment is no new hat either.
            let facts = dance.facts();
            let place = dance.bar.step(&facts);
            let again = dance.groove.step(0.0, &facts, place, 1.0, true);
            let twice = dance.groove.step(0.0, &facts, place, 1.0, true);
            assert_eq!(again.band, twice.band);
            dance.onsets[2] = vec![2.0, dance.t()];
            let fresh = dance.facts();
            let first = dance.groove.step(0.0, &fresh, place, 1.0, true).band;
            let repeated = dance.groove.step(0.0, &fresh, place, 1.0, true).band;
            assert!(
                first.is_some() && first == repeated,
                "{first:?} {repeated:?}"
            );
            assert_ne!(first, lit.first().copied(), "a new hat, a new place");
        }

        #[test]
        fn the_band_goes_out_at_its_time() {
            let hit = |age| Some(Hit { age, strength: 1.0 });
            let mut groove = Groove::new();
            assert!(groove.hat(hit(BAND_TIME - 1e-3)).is_some());
            assert!(groove.hat(hit(BAND_TIME)).is_none());
        }

        fn at(beat: u32, count: u32) -> Place {
            Place {
                beat,
                count,
                metre: Some(count),
                w: 1.0,
                known: true,
                last: false,
            }
        }

        #[test]
        fn the_sway_steps_half_a_turn_per_side() {
            for count in 1..=7u32 {
                let sides = if count % 2 == 1 { count } else { 2 } as f32;
                // On its place every beat of the bar, and the extra beats of a long bar, take one
                // share of the side.
                for beat in 1..=count + 2 {
                    let phi = (beat - 1) as f32 * PI / sides;
                    let s = step(phi, at(beat, count));
                    assert!((s - PI / sides).abs() < 1e-4, "{beat} of {count}: {s}");
                }
            }
            // A fifth of a side behind, a side of two beats runs 1.2 times as fast; ahead, 0.8.
            let late = step(-0.1 * PI, at(1, 4));
            let early = step(0.1 * PI, at(1, 4));
            assert!((late - 0.6 * PI).abs() < 1e-4, "{late}");
            assert!((early - 0.4 * PI).abs() < 1e-4, "{early}");
            // Far off it runs at most 1.5 and at least 0.5 times as fast.
            assert!((step(-0.4 * PI, at(1, 4)) - 0.75 * PI).abs() < 1e-4);
            assert!((step(0.4 * PI, at(1, 4)) - 0.25 * PI).abs() < 1e-4);
        }

        #[test]
        fn the_coming_depth_is_fixed_when_the_knees_go_down() {
            // The next beat sounds weak when the knees start down; heard louder later, it keeps
            // the depth it had, so the way down never bends.
            let mut dance = Dance::steady(100.0, 4, 40);
            dance.ones = vec![false; 40];
            dance.strength = 0.0;
            dance.to(20, 0.6 * dance.period);
            dance.strength = 1.0;
            let knees = dance.to(20, 0.75 * dance.period).knees;
            let u = (dance.t() - dance.sounds(20)) / dance.period;
            let curve = ((1.0 + (std::f32::consts::TAU * u).cos()) / 2.0).powf(KNEES_POWER);
            let want = KNEES * KNEES_SHARE * curve;
            assert!(near(knees, want, 1e-2), "{knees} against {want}");
            let at = dance.to(21, 0.0).knees;
            assert!(near(at, KNEES * KNEES_SHARE, 1e-2), "{at}");
        }

        #[test]
        fn onsets_scale_by_their_strength_and_the_gain_and_end_in_time() {
            let quiet = |low: f32, mid: f32| {
                let mut facts = Dance::steady(100.0, 4, 20).facts();
                facts.source = Source::Onsets;
                (facts.beats, facts.next) = ([None; 3], None);
                let hit = |age| Some(Hit { age, strength: 0.5 });
                facts.onsets = [hit(low), hit(mid), None];
                Groove::new().step(FRAME, &facts, None, 0.5, true)
            };
            let age = ONSET_RISE / 2.0;
            let moves = quiet(age, age);
            let knees = KNEES_ONSET * 0.5 * 0.5 * (-age / ONSET_DECAY).exp() * 0.5;
            assert!(
                near(moves.knees, knees, 1e-4),
                "{} against {knees}",
                moves.knees
            );
            let pop = POP * 0.5 * (-age / POP_DECAY).exp() * 0.5;
            assert!(near(moves.pop, pop, 1e-6), "{} against {pop}", moves.pop);
            let gone = quiet(ONSET_GONE, POP_GONE);
            assert_eq!((gone.knees, gone.pop), (0.0, 0.0));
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
        fn the_knees_ease_out_without_a_step_when_the_lock_is_lost() {
            // Strong beats go deeper than an unheard coming one: lost early in a beat, the
            // knees go on with the depth they hold, never back to the last beat's.
            // The beats end after beat 20: no next one is known from then on.
            let mut dance = Dance::steady(60.0, 4, 21);
            dance.ones = vec![false; 21];
            dance.to(20, 0.0);
            let slope = 3.4 * KNEES * FRAME / dance.period;
            let ramp = 1.5 * KNEES * FRAME / (RAMP_BEATS * dance.period);
            let mut knees = dance.moves.knees;
            while dance.t() < dance.announced(23) {
                let now = dance.step().knees;
                assert!(
                    (now - knees).abs() <= slope + ramp + 1e-3,
                    "{knees} to {now} at {}",
                    dance.t()
                );
                knees = now;
            }
            assert_eq!(dance.moves.knees, 0.0);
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
                assert_eq!(dance.moves.knees, 0.0);
            }
        }
    }
}
