//! Where the figure's hand is: it conducts from landing to landing above the T, circles at the top
//! while no beat is known and goes into the T's crossing at rest. It keeps the way it has really
//! flown, which is the ribbon behind it. Pure; everything in units of the logo's 100 x 100 frame,
//! y pointing down.
//!
//! The hand never jumps, whatever is learnt in mid-air: within a beat its progress follows the time
//! left to the next one, so a beat that is moved still meets it on the plane, and what cannot be
//! met that way (a beat out of turn, a lost pulse) it flies after at a limited speed.

use std::collections::VecDeque;

use super::splash;
use crate::bar::{Place, GUESS, W_GUESSED};
use crate::music::Facts;

pub type Point = (f32, f32);

/// The T's axis, on which the hand falls into the one.
pub const AXIS: f32 = 50.0;
/// Where bar and stem cross; the hand rests in there.
pub const CROSSING: Point = (AXIS, 32.0);
/// The hand's centre when it touches the plane.
pub const ICTUS: f32 = 19.5;
/// The highest point, where the hand hangs before the one.
pub const TOP: f32 = -27.0;
/// The hand's radius.
pub const RADIUS: f32 = 5.5;

/// Where the beats of a bar land, for bars of one to seven beats: one, two (down, up), three (down,
/// out, up), four (down, in, out, up), five (four and an extra beat), six (down, in, in, out, out,
/// up) and seven (six and an extra beat).
const FOUR: &[f32] = &[AXIS, 32.0, 74.0, 63.0];
const SIX: &[f32] = &[AXIS, 41.0, 32.0, 68.0, 77.0, 59.0];
const PATTERNS: [&[f32]; 7] = [
    &[AXIS],
    &[AXIS, 66.0],
    &[AXIS, 74.0, 63.0],
    FOUR,
    FOUR,
    SIX,
    SIX,
];
/// Beats beyond a pattern alternate between its last place and this much further out.
const EXTRA: f32 = 11.0;
/// The share of a beat that the rebound takes; the fall has the rest.
const REBOUND: f32 = 0.46;
/// How sharply the hand leaves and meets the plane, and how it falls into the one.
const ARTICULATION: f32 = 1.5;
const FREE_FALL: f32 = 2.0;
/// The apex over the plane between two landings far apart and near each other, and its limits.
const APEX_FAR: f32 = 21.0;
const APEX_NEAR: f32 = 15.0;
const FAR: f32 = 30.0;
const APEX: (f32, f32) = (12.0, 21.0);
/// The size of the gesture from no to full energy, and of the rebound from a soft to a hard beat.
const SIZE: (f32, f32) = (0.7, 1.0);
const LIFT: (f32, f32) = (0.85, 1.15);

/// The waiting circle: it begins at its top point, just under [`TOP`].
const CIRCLE_RADIUS: f32 = 6.0;
const CIRCLE_SECS: f32 = 4.0;
/// Up to the circle, into the crossing, and how long the hand takes to its size out of it.
const RISE_SECS: f32 = 0.6;
const MERGE_SECS: f32 = 0.4;
const GROW_SECS: f32 = 0.15;

/// How far ahead, in beats, the first beat must be for the hand to leave the circle for it. Nearer
/// ones are left out: the fall would be a drop.
const LEAVE: (f32, f32) = (0.4, 1.0 - REBOUND);
/// A next beat further away than this many beats, and than this many seconds, is a break.
const BREAK_BEATS: f32 = 2.5;
const BREAK_SECS: f32 = 1.5;
/// The beat's length until two have sounded, and what is believed, in seconds.
const PERIOD: f32 = 0.5;
const PERIODS: (f32, f32) = (0.2, 1.5);

/// The hand's fastest moment, the end of the fall into the one, in units a beat.
pub const FASTEST: f32 = 172.0;
/// The speed it never passes, as a multiple of that; at a slow tempo at least this many units a
/// second, so that rising and merging fit in their times.
const HURRY: f32 = 1.5;
const HURRY_SECS: f32 = 230.0;

/// The ribbon's length in beats from no to full energy, in seconds while the hand waits, and the
/// time constant with which it changes.
const SPAN: (f32, f32) = (0.5, 0.75);
const SPAN_WAITING: f32 = 0.9;
/// The ribbon's length in the splash, in seconds of the way flown.
const SPAN_SPLASH: f32 = 0.3;
const SPAN_TAU: f32 = 0.1;
/// The way flown is kept in steps of at most this many seconds, and so many of them.
const STEP: f32 = 0.004;
const KEPT: usize = 512;
/// After a longer stall only this much is flown.
const STALL: f32 = 1.0;
/// Over which share of a beat the speed is measured.
const SPEED_OVER: f32 = 0.02;
/// A beat that comes much too early finds the hand in the air: this close to the plane it is down.
const DOWN: f32 = 1.0;

/// A beat has sounded for the hand.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Landing {
    /// Where the hand was then, and where it goes on from.
    pub x: f32,
    /// Seconds since then.
    pub age: f32,
    /// It was down on the plane.
    pub touched: bool,
}

/// A point of the way flown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub at: Point,
    /// Seconds since the hand was there.
    pub age: f32,
    /// It was falling into a known one.
    pub known: bool,
}

/// The way from one landing to the next, fixed when it begins.
#[derive(Debug, Clone, Copy)]
struct Flight {
    from: f32,
    to: f32,
    /// The next beat is a one: up to the top and down the axis.
    last: bool,
    w: f32,
    size: f32,
    lift: f32,
}

#[derive(Debug, Clone, Copy)]
enum State {
    /// The start's way (see `splash`): seconds since the logo started to move.
    Splash { u: f32 },
    /// Into the crossing and in it.
    Merge { from: Point, v: f32 },
    /// Up to the circle.
    Rise { from: Point, v: f32 },
    /// Round and round: seconds since the top point.
    Circle { s: f32 },
    /// Out of the circle into the first beat.
    Leave { from: Point, u: f32 },
    /// From beat to beat.
    Beat { flight: Flight, u: f32 },
}

pub struct Hand {
    state: State,
    at: Point,
    grown: f32,
    period: f32,
    /// The newest beat that has sounded.
    seen: Option<u64>,
    /// The beat flown to is flagged as a one.
    to_known: bool,
    span: f32,
    /// Seconds since it began; a double, as it runs for hours.
    clock: f64,
    /// The way flown, newest first: when, where and whether falling into a known one.
    way: VecDeque<(f64, Point, bool)>,
}

/// Where beat `beat` (from 1) of a bar in the pattern of `count` lands when the bar is fully
/// trusted.
fn slot(count: u32, beat: u32) -> f32 {
    let xs = PATTERNS[count.clamp(1, PATTERNS.len() as u32) as usize - 1];
    let (beat, last) = (beat.max(1) as usize, xs[xs.len() - 1]);
    match beat.checked_sub(xs.len()) {
        None => xs[beat - 1],
        Some(beyond) if beyond % 2 == 1 => last + EXTRA,
        Some(_) => last,
    }
}

/// How far the nearest other landing of the bar so far lies from that of beat `beat`.
pub fn neighbour(count: u32, beat: u32, w: f32) -> f32 {
    let x = slot(count, beat);
    let others = (1..=count.max(beat)).map(|other| slot(count, other));
    let others = others.filter(|other| *other != x);
    others.fold(f32::INFINITY, |least, other| least.min((other - x).abs())) * w
}

/// The speed the hand never passes, in units a second, at a beat of `period` seconds.
fn limit(period: f32) -> f32 {
    (HURRY * FASTEST / period).max(HURRY_SECS)
}

/// From 0 to 1 with no speed at either end.
pub fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn between(range: (f32, f32), share: f32) -> f32 {
    range.0 + (range.1 - range.0) * share.clamp(0.0, 1.0)
}

fn towards(a: Point, b: Point, x: f32, y: f32) -> Point {
    (a.0 + (b.0 - a.0) * x, a.1 + (b.1 - a.1) * y)
}

fn bezier([a, b, c, d]: [Point; 4], t: f32) -> Point {
    let s = 1.0 - t;
    let k = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
    (
        k[0] * a.0 + k[1] * b.0 + k[2] * c.0 + k[3] * d.0,
        k[0] * a.1 + k[1] * b.1 + k[2] * c.1 + k[3] * d.1,
    )
}

impl Flight {
    /// The hand at the fraction `u` of the beat: it rebounds fast and slows to the apex, then falls.
    fn at(&self, u: f32) -> Point {
        let Self { from, to, w, .. } = *self;
        let up = 1.0 - (1.0 - (u / REBOUND).min(1.0)).powf(ARTICULATION);
        let down = ((u - REBOUND) / (1.0 - REBOUND)).clamp(0.0, 1.0);
        if self.last {
            let top = ICTUS - (ICTUS - TOP) * self.size;
            if u >= REBOUND {
                return (AXIS, top + (ICTUS - top) * down.powf(FREE_FALL));
            }
            let mid = (from + 13.0 * (0.4 + 0.6 * w), (ICTUS + top) / 2.0 + 4.0);
            return if up < 0.5 {
                let first = [(from, ICTUS), (from + 4.0, ICTUS - 9.0)];
                bezier([first[0], first[1], (mid.0, mid.1 + 10.0), mid], up * 2.0)
            } else {
                let second = [(66.0, top), (AXIS, top)];
                let out = (mid.0, mid.1 - 14.0);
                bezier([mid, out, second[0], second[1]], up * 2.0 - 1.0)
            };
        }
        let gap = to - from;
        let apex = if gap.abs() > FAR { APEX_FAR } else { APEX_NEAR };
        let high = ICTUS - (apex * self.size * self.lift).clamp(APEX.0, APEX.1);
        let low = ICTUS + (high - ICTUS) * 0.75;
        // Two beats on the same spot still swing out a little.
        let out = if gap.abs() > 0.5 { gap * 0.45 } else { 3.0 };
        let (x, back) = (from + out, gap - out);
        if u < REBOUND {
            let turn = (x - 0.5 * out, high);
            bezier(
                [(from, ICTUS), (from + 0.1 * out, low), turn, (x, high)],
                up,
            )
        } else {
            let turn = (x + 0.5 * back, high);
            let end = [(to - 0.1 * back, low), (to, ICTUS)];
            bezier([(x, high), turn, end[0], end[1]], down.powf(ARTICULATION))
        }
    }
}

impl Hand {
    /// In the crossing.
    pub fn new() -> Self {
        Self {
            state: State::Merge {
                from: CROSSING,
                v: 1.0,
            },
            at: CROSSING,
            grown: 0.0,
            period: PERIOD,
            seen: None,
            to_known: false,
            span: SPAN_WAITING,
            clock: 0.0,
            way: VecDeque::with_capacity(KEPT),
        }
    }

    /// In the crossing, about to fly the splash.
    pub fn splash() -> Self {
        Self {
            state: State::Splash { u: 0.0 },
            ..Self::new()
        }
    }

    /// A splash still on its way ends at once: the hand stands at the top of its circle.
    pub fn skip(&mut self) {
        if self.splash_at().is_some() {
            self.state = State::Circle { s: 0.0 };
            self.at = around(0.0);
            self.grown = 1.0;
            self.way.clear();
        }
    }

    /// The splash's seconds while the hand flies it.
    pub fn splash_at(&self) -> Option<f32> {
        match self.state {
            State::Splash { u } => Some(u),
            _ => None,
        }
    }

    /// `dt` seconds on, to the moment of `facts`; `place` is that of the newest beat. While not
    /// `shown` the hand goes into the crossing and stays there; in the splash only once it has
    /// landed. The landing, if there was one.
    pub fn step(
        &mut self,
        dt: f32,
        facts: &Facts,
        place: Option<Place>,
        shown: bool,
    ) -> Option<Landing> {
        let dt = dt.max(0.0);
        let splashing = self.splash_at();
        // The splash keeps to its clock however long a frame is: it ends in its place.
        let flown = if splashing.is_some() {
            dt
        } else {
            dt.min(STALL)
        };
        self.clock += f64::from(dt - flown);
        let sounded = facts.beats[0].filter(|beat| self.seen.is_none_or(|seen| beat.id > seen));
        if let Some(beat) = sounded {
            self.seen = Some(beat.id);
            let gap = facts.beats[1].map(|before| before.age - beat.age);
            if let Some(gap) = gap.filter(|gap| (PERIODS.0..=PERIODS.1).contains(gap)) {
                self.period = gap;
            }
        }
        let merging = matches!(self.state, State::Merge { .. });
        let before_landing = splashing.is_some_and(|u| u < splash::LANDS);
        if merging == shown && !before_landing {
            let (from, v) = (self.at, 0.0);
            self.state = if shown {
                State::Rise { from, v }
            } else {
                State::Merge { from, v }
            };
        }
        let within = (BREAK_BEATS * self.period).max(BREAK_SECS);
        let next = facts.next.filter(|next| next.ahead <= within);
        let mut left = flown;
        let splash_landing = splashing
            .filter(|u| *u < splash::LANDS && u + flown >= splash::LANDS)
            .map(|u| Landing {
                x: AXIS,
                age: u + flown - splash::LANDS,
                touched: true,
            });
        let flying = matches!(self.state, State::Beat { .. } | State::Leave { .. });
        let landing = sounded.filter(|_| flying).map(|beat| {
            let age = beat.age.min(flown);
            self.to_known = beat.downbeat;
            self.fly(flown - age, 0.0, facts);
            let (x, y) = self.at;
            left = age;
            self.state = match next {
                Some(_) => State::Beat {
                    flight: flight(x, beat.strength, place, facts.energy),
                    u: 0.0,
                },
                None => State::Rise {
                    from: self.at,
                    v: 0.0,
                },
            };
            Landing {
                x,
                age,
                touched: ICTUS - y < DOWN,
            }
        });
        self.to_known = next.is_some_and(|next| next.downbeat);
        let flying = matches!(self.state, State::Beat { .. } | State::Leave { .. });
        if flying && next.is_none() {
            let (from, v) = (self.at, 0.0);
            self.state = State::Rise { from, v };
        }
        self.fly(left, next.map_or(0.0, |next| next.ahead), facts);
        if let (State::Circle { .. }, Some(next)) = (self.state, next) {
            let beats = next.ahead / self.period;
            if (LEAVE.0..=LEAVE.1).contains(&beats) {
                let (from, u) = (self.at, 0.0);
                self.state = State::Leave { from, u };
            }
        }
        landing.or(splash_landing)
    }

    /// `secs` on, in small steps; at their end the next beat is `ahead` seconds away.
    fn fly(&mut self, secs: f32, ahead: f32, facts: &Facts) {
        let steps = (secs / STEP).ceil().max(1.0);
        let h = secs / steps;
        for i in 1..=steps as u32 {
            self.small_step(h, ahead + secs - i as f32 * h, facts);
        }
    }

    fn small_step(&mut self, h: f32, ahead: f32, facts: &Facts) {
        self.clock += f64::from(h);
        // Progress follows the time left, so it is complete exactly on the beat, wherever that is
        // moved to; while the beat stays, this is the plain fraction of the time between.
        let on = |u: f32| {
            if ahead <= 0.0 {
                1.0
            } else {
                u + (1.0 - u) * h / (ahead + h)
            }
        };
        let mut falls = false;
        let mut known = None;
        let target = match &mut self.state {
            State::Splash { u } => {
                *u += h;
                let (at, now) = (splash::path(*u), *u);
                known = Some(splash::falls(now));
                if now >= splash::ENDS {
                    self.state = State::Circle { s: 0.0 };
                }
                at
            }
            State::Merge { from, v } => {
                *v = (*v + h / MERGE_SECS).min(1.0);
                let v = smooth(*v);
                towards(*from, CROSSING, v, v)
            }
            State::Rise { from, v } => {
                *v = (*v + h / RISE_SECS).min(1.0);
                let up = 1.0 - (1.0 - *v) * (1.0 - *v);
                let to = towards(*from, around(0.0), smooth(*v), up);
                if *v >= 1.0 {
                    self.state = State::Circle { s: 0.0 };
                }
                to
            }
            State::Circle { s } => {
                *s = (*s + h) % CIRCLE_SECS;
                around(*s)
            }
            State::Leave { from, u } => {
                *u = on(*u);
                falls = true;
                towards(*from, (AXIS, ICTUS), smooth(2.5 * *u), u.powf(FREE_FALL))
            }
            State::Beat { flight, u } => {
                *u = on(*u);
                falls = flight.last && *u >= REBOUND;
                flight.at(*u)
            }
        };
        self.at = reach(self.at, target, limit(self.period) * h);
        let merging = matches!(self.state, State::Merge { .. });
        let grows = if merging {
            -h / MERGE_SECS
        } else {
            h / GROW_SECS
        };
        self.grown = (self.grown + grows).clamp(0.0, 1.0);
        let span = match self.state {
            State::Beat { .. } | State::Leave { .. } => between(SPAN, facts.energy) * self.period,
            State::Splash { .. } => SPAN_SPLASH,
            _ => SPAN_WAITING,
        };
        self.span += (span - self.span) * (1.0 - (-h / SPAN_TAU).exp());
        if self.way.len() == KEPT {
            self.way.pop_back();
        }
        let known = known.unwrap_or(falls && self.to_known);
        self.way.push_front((self.clock, self.at, known));
    }

    pub fn at(&self) -> Point {
        self.at
    }

    /// How large the hand is: 0 in the crossing, else 1.
    pub fn size(&self) -> f32 {
        smooth(self.grown)
    }

    /// Whether it goes from beat to beat.
    pub fn conducting(&self) -> bool {
        matches!(self.state, State::Beat { .. })
    }

    /// The direction it flies in and how fast, in units a beat.
    pub fn speed(&self) -> (Point, f32) {
        let since = SPEED_OVER * self.period;
        let mut before = (0.0, self.at);
        for sample in self.trail() {
            if sample.age >= since {
                // The one before was younger than `since`, so the two ages differ.
                let share = (since - before.0) / (sample.age - before.0);
                before.1 = towards(before.1, sample.at, share, share);
                break;
            }
            before = (sample.age, sample.at);
        }
        let (x, y) = (self.at.0 - before.1 .0, self.at.1 - before.1 .1);
        let way = x.hypot(y);
        if way == 0.0 {
            return ((1.0, 0.0), 0.0);
        }
        ((x / way, y / way), way / SPEED_OVER)
    }

    /// How long the ribbon is, in seconds of the way flown.
    pub fn span(&self) -> f32 {
        self.span
    }

    /// The way flown, newest first.
    pub fn trail(&self) -> impl DoubleEndedIterator<Item = Sample> + '_ {
        self.way.iter().map(|&(when, at, known)| Sample {
            at,
            age: (self.clock - when) as f32,
            known,
        })
    }
}

/// The way that begins with a beat landed at `from`.
fn flight(from: f32, strength: f32, place: Option<Place>, energy: f32) -> Flight {
    let (beat, count, w, last) = place.map_or((1, GUESS, W_GUESSED, false), |p| {
        (p.beat, p.count, p.w, p.last)
    });
    Flight {
        from,
        to: if last {
            AXIS
        } else {
            AXIS + (slot(count, beat + 1) - AXIS) * w
        },
        last,
        w,
        size: between(SIZE, energy),
        lift: between(LIFT, strength),
    }
}

/// The point of the waiting circle `s` seconds after its top.
fn around(s: f32) -> Point {
    let (sin, cos) = (s / CIRCLE_SECS * std::f32::consts::TAU).sin_cos();
    (
        AXIS + CIRCLE_RADIUS * sin,
        TOP + 1.0 + CIRCLE_RADIUS * (1.0 - cos),
    )
}

/// From `a` to `b`, at most `most` of the way there.
fn reach(a: Point, b: Point, most: f32) -> Point {
    let way = (b.0 - a.0).hypot(b.1 - a.1);
    if way <= most {
        return b;
    }
    towards(a, b, most / way, most / way)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bar::Bar;
    use crate::music::{Beat, FPeak, Next, Source};
    use crate::plane::splash;
    use crate::react::BANDS;

    fn no_facts() -> Facts {
        Facts {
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
            gate: true,
            energy: 1.0,
        }
    }

    /// Plays beats to a hand: they are known from `heard` on, in seconds.
    struct Play {
        beats: Vec<f32>,
        heard: f32,
        /// Which beats are flagged as ones; those past its end are not.
        ones: Vec<bool>,
        hand: Hand,
        bar: Bar,
        t: f32,
        /// The furthest the hand went in a step, as a share of what the limit allows.
        worst: f32,
    }

    impl Play {
        fn new(beats: Vec<f32>) -> Self {
            Self {
                ones: (0..beats.len()).map(|i| i.is_multiple_of(4)).collect(),
                beats,
                heard: 0.0,
                hand: Hand::new(),
                bar: Bar::new(),
                t: 0.0,
                worst: 0.0,
            }
        }

        fn facts(&self) -> Facts {
            let one = |i: usize| self.ones.get(i).copied().unwrap_or(false);
            if self.t < self.heard {
                return no_facts();
            }
            let sounded = self.beats.partition_point(|b| *b <= self.t);
            let missed = self.beats.partition_point(|b| *b <= self.heard);
            let beat = |back: usize| {
                let i = sounded.checked_sub(back + 1).filter(|i| *i >= missed)?;
                Some(Beat {
                    id: i as u64,
                    age: self.t - self.beats[i],
                    strength: 0.5,
                    downbeat: one(i),
                })
            };
            Facts {
                source: Source::Server,
                beats: [0, 1, 2].map(beat),
                next: self.beats.get(sounded).map(|at| Next {
                    ahead: at - self.t,
                    strength: 0.5,
                    downbeat: one(sounded),
                }),
                ..no_facts()
            }
        }

        fn step(&mut self, dt: f32, shown: bool) -> Option<Landing> {
            self.t += dt;
            let facts = self.facts();
            let place = self.bar.step(&facts);
            let before = self.hand.at();
            let landing = self.hand.step(dt, &facts, place, shown);
            let allowed = limit(self.hand.period) * dt;
            self.worst = self.worst.max(way(before, self.hand.at()) / allowed);
            landing
        }

        fn until(&mut self, to: f32, dt: f32) -> Vec<f32> {
            let mut landed = Vec::new();
            while self.t + dt <= to {
                if let Some(l) = self.step(dt, true) {
                    landed.push(self.t - l.age);
                }
            }
            landed
        }
    }

    fn way(a: Point, b: Point) -> f32 {
        (a.0 - b.0).hypot(a.1 - b.1)
    }

    fn steady(first: f32, period: f32, n: usize) -> Vec<f32> {
        (0..n).map(|i| first + i as f32 * period).collect()
    }

    fn near(a: f32, b: f32, by: f32) -> bool {
        (a - b).abs() <= by
    }

    /// Points of the reference script's `hand()`: beat, u, w, size, lift, x, y.
    #[test]
    fn the_curves_match_the_script() {
        let points = [
            (0, 0.1, 1.0, 1.0, 1.0, 48.610, 11.137),
            (0, 0.46, 1.0, 1.0, 1.0, 41.900, 4.500),
            (0, 0.95, 1.0, 1.0, 1.0, 32.562, 15.327),
            (1, 0.0, 1.0, 1.0, 1.0, 32.000, 19.500),
            (1, 0.1, 1.0, 1.0, 1.0, 35.244, 7.792),
            (1, 0.3, 1.0, 1.0, 1.0, 45.356, -0.792),
            (1, 0.46, 1.0, 1.0, 1.0, 50.900, -1.500),
            (1, 0.7, 1.0, 1.0, 1.0, 60.438, 0.019),
            (2, 0.3, 1.0, 1.0, 1.0, 70.502, 5.006),
            (2, 0.7, 1.0, 1.0, 1.0, 66.552, 5.585),
            (3, 0.1, 1.0, 1.0, 1.0, 72.802, 8.515),
            (3, 0.3, 1.0, 1.0, 1.0, 66.387, -21.172),
            (3, 0.46, 1.0, 1.0, 1.0, 50.000, -27.000),
            (3, 0.7, 1.0, 1.0, 1.0, 50.000, -17.815),
            (3, 0.95, 1.0, 1.0, 1.0, 50.000, 11.288),
            (0, 0.3, 0.5, 0.8, 0.9, 47.138, 7.905),
            (1, 0.1, 0.5, 0.8, 0.9, 42.622, 12.810),
            (2, 0.95, 0.5, 0.8, 0.9, 56.672, 16.162),
            (3, 0.1, 0.5, 0.8, 0.9, 63.689, 11.630),
            (3, 0.3, 0.5, 0.8, 0.9, 62.572, -13.578),
            (3, 0.7, 0.5, 0.8, 0.9, 50.000, -10.352),
        ];
        for (beat, u, w, size, lift, x, y) in points {
            let opened = |beat: u32| AXIS + (slot(4, beat) - AXIS) * w;
            let flight = Flight {
                from: opened(beat + 1),
                to: if beat == 3 { AXIS } else { opened(beat + 2) },
                last: beat == 3,
                w,
                size,
                lift,
            };
            let got = flight.at(u);
            assert!(way(got, (x, y)) < 0.01, "{beat} {u} {w}: {got:?}");
        }
    }

    #[test]
    fn the_gap_between_two_landings_decides_the_apex_and_the_swing() {
        let apex = |from: f32, to: f32| {
            let flight = Flight {
                from,
                to,
                last: false,
                w: 1.0,
                size: 1.0,
                lift: 1.0,
            };
            flight.at(REBOUND)
        };
        // Exactly at the border it is still the near one; beyond it the high arc.
        assert!(way(apex(20.0, 50.0), (33.5, 4.5)) < 1e-3);
        assert!(way(apex(20.0, 51.0), (33.95, -1.5)) < 1e-3);
        // So close that it counts as the same spot, and just not.
        assert!(way(apex(50.0, 50.5), (53.0, 4.5)) < 1e-3);
        assert!(way(apex(50.0, 51.0), (50.45, 4.5)) < 1e-3);
        assert_eq!([0.0, 0.25, 0.5, 1.0].map(smooth), [0.0, 0.15625, 0.5, 1.0]);
    }

    #[test]
    fn it_lands_on_the_plane_exactly_on_the_beat() {
        for bpm in [60.0, 100.0, 170.0] {
            for dt in [1.0 / 50.0, 1.0 / 60.0] {
                let beats = steady(2.0, 60.0 / bpm, 12);
                let mut play = Play::new(beats.clone());
                let mut landed = Vec::new();
                while play.t < 2.0 + 11.2 * 60.0 / bpm {
                    let Some(l) = play.step(dt, true) else {
                        continue;
                    };
                    assert!(l.touched);
                    landed.push(play.t - l.age);
                    let met =
                        |s: &Sample| near(s.age, l.age, 1e-4) && way(s.at, (l.x, ICTUS)) < 1e-3;
                    assert!(play.hand.trail().any(|s| met(&s)), "{bpm}: {l:?}");
                }
                assert_eq!(landed.len(), 12, "{bpm} {dt}");
                assert!(landed.iter().zip(&beats).all(|(a, b)| near(*a, *b, 1e-4)));
            }
        }
    }

    #[test]
    fn the_hand_lands_in_four_and_falls_into_the_one_on_the_axis() {
        let mut play = Play::new(steady(2.0, 0.5, 21));
        let mut xs = Vec::new();
        while play.t < 11.9 {
            if let Some(l) = play.step(0.02, true) {
                xs.push(l.x);
            }
            if let State::Beat { flight, u } = play.hand.state {
                if flight.last && u >= REBOUND {
                    assert_eq!(play.hand.at().0, AXIS);
                }
            }
        }
        assert_eq!(xs.len(), 20);
        assert_eq!(xs[16..], *FOUR, "the metre is set");
        assert!(near(xs[1], 41.0, 0.01), "half open at first: {xs:?}");
    }

    #[test]
    fn steady_beats_never_touch_the_limit() {
        for period in [0.35, 0.6, 1.0] {
            let mut play = Play::new(steady(2.0, period, 24));
            play.until(2.0 + 20.0 * period, 0.02);
            assert!(play.worst < 0.99, "{period}: {}", play.worst);
        }
    }

    #[test]
    fn it_never_outruns_its_path_when_the_knowledge_changes() {
        for dt in [0.02, 1.0 / 60.0] {
            for i in 0..20 {
                let at = 4.0 + i as f32 * 0.03;
                // The beats from then on lie elsewhere: a corrected pulse, another source.
                for by in [-0.25, -0.08, 0.08, 0.25] {
                    let mut play = Play::new(steady(2.0, 0.5, 30));
                    play.until(at, dt);
                    let t = play.t;
                    play.beats
                        .iter_mut()
                        .filter(|b| **b > t)
                        .for_each(|b| *b += by);
                    play.beats.sort_by(f32::total_cmp);
                    play.until(8.0, dt);
                    assert!(play.worst <= 1.001, "{at} {by}: {}", play.worst);
                }
                // They end, and the hand is hidden and shown again in mid-air.
                let mut play = Play::new(steady(2.0, 0.5, 5));
                play.until(at, dt);
                for shown in [false, true, false, true] {
                    for _ in 0..9 {
                        play.step(dt, shown);
                    }
                }
                play.until(8.0, dt);
                assert!(play.worst <= 1.001, "{at}: {}", play.worst);
            }
        }
    }

    #[test]
    fn a_pause_in_any_flight_is_no_jump_and_the_hand_meets_the_beats_again() {
        for i in 0..20 {
            // The flight into the third beat of a bar, the fourth, and the fall into the one.
            for beat in [5.0, 5.5, 6.0] {
                let mut play = Play::new(steady(2.0, 0.5, 30));
                play.until(beat - 0.49 + i as f32 * 0.024, 0.02);
                assert!(play.hand.conducting());
                (0..10).for_each(|_| assert_eq!(play.step(0.02, false), None));
                assert!(!play.hand.conducting());
                assert!(!play.until(10.0, 0.02).is_empty(), "{beat} {i}");
                assert!(play.hand.conducting());
                assert!(play.worst <= 1.001, "{beat} {i}: {}", play.worst);
            }
        }
    }

    #[test]
    fn a_corrected_beat_is_still_met() {
        for by in [-0.04, 0.04] {
            let mut play = Play::new(steady(2.0, 0.6, 6));
            play.until(3.98, 0.02);
            play.beats.iter_mut().skip(4).for_each(|b| *b += by);
            let met = play.until(4.6, 0.02);
            assert!(near(met[0], 4.4 + by, 1e-4), "{met:?}");
            assert!(play.worst < 0.99, "without hurrying: {}", play.worst);
        }
    }

    #[test]
    fn a_beat_much_too_early_finds_the_hand_in_the_air_and_it_goes_on_from_there() {
        let mut play = Play::new(steady(2.0, 0.5, 30));
        // Half way to the third beat of a known bar, which then sounds at once.
        play.until(6.76, 0.02);
        let before = play.hand.at();
        assert!(before.1 < 5.0 && before.0 < 65.0, "{before:?}");
        let t = play.t;
        let shift = 7.0 - (t + 0.01);
        play.beats
            .iter_mut()
            .filter(|b| **b > t)
            .for_each(|b| *b -= shift);
        let landing = play.step(0.02, true).expect("it counts as the beat");
        assert!(!landing.touched);
        let most = limit(play.hand.period) * 0.011;
        assert!(near(landing.x, before.0, most), "{landing:?}");
        let State::Beat { flight, .. } = play.hand.state else {
            panic!("it goes on");
        };
        assert_eq!(flight.from, landing.x);
        while play.t < t + 0.4 {
            assert_eq!(play.step(0.02, true), None);
        }
        let next = std::iter::from_fn(|| Some(play.step(0.02, true)))
            .take(20)
            .flatten()
            .next();
        assert!(next.is_some_and(|l| l.touched && l.x == 63.0), "{next:?}");
        assert!(play.worst <= 1.001, "{}", play.worst);
    }

    #[test]
    fn a_first_beat_too_near_is_left_out() {
        let mut play = Play::new(steady(2.0, 0.5, 8));
        play.heard = 1.95;
        let met = play.until(3.2, 0.02);
        assert!(near(met[0], 2.5, 1e-4), "{met:?}");
    }

    #[test]
    fn without_a_next_beat_it_rises_and_circles() {
        let mut play = Play::new(steady(2.0, 0.5, 3));
        play.until(3.0 + RISE_SECS + 0.1, 0.02);
        for _ in 0..250 {
            play.step(0.02, true);
            let centre = (AXIS, TOP + 1.0 + CIRCLE_RADIUS);
            assert!(near(way(play.hand.at(), centre), CIRCLE_RADIUS, 0.01));
            assert!(!play.hand.conducting());
        }
        assert!(near(play.hand.span(), SPAN_WAITING, 0.01));
    }

    #[test]
    fn a_next_beat_after_a_break_is_waited_for_in_the_circle() {
        let mut beats = steady(2.0, 0.5, 4);
        beats.extend(steady(8.0, 0.5, 4));
        let mut play = Play::new(beats);
        play.until(6.0, 0.02);
        assert!(matches!(play.hand.state, State::Circle { .. }));
        while matches!(play.hand.state, State::Circle { .. }) && play.t < 9.0 {
            play.step(0.02, true);
        }
        let ahead = (8.0 - play.t) / 0.5;
        assert!((0.5..=0.541).contains(&ahead), "it waits: {ahead}");
        let met = play.until(9.0, 0.02);
        assert!(near(met[0], 8.0, 1e-4), "{met:?}");
    }

    #[test]
    fn a_pause_in_the_beats_is_a_break_after_a_second_and_a_half_or_two_and_a_half_beats() {
        // Beats apart, the pause after them, and whether the hand flies through it.
        for (period, pause, flies) in [(0.5, 1.4, true), (0.5, 2.5, false), (0.8, 1.9, true)] {
            let mut beats = steady(2.0, period, 4);
            let last = beats[3];
            beats.push(last + pause);
            let mut play = Play::new(beats);
            play.until(last + 0.1, 0.02);
            assert_eq!(play.hand.conducting(), flies, "{period} {pause}");
        }
    }

    #[test]
    fn the_waiting_circle_goes_round_in_four_seconds_for_as_long_as_it_takes() {
        let mut play = Play::new(Vec::new());
        // Up in 0.6 s, then at the circle's top.
        play.until(0.605, 0.02);
        for (after, at) in [
            (1.0, (56.0, -20.0)),
            (2.0, (50.0, -14.0)),
            (3.0, (44.0, -20.0)),
            (121.0, (56.0, -20.0)),
        ] {
            play.until(0.605 + after, 0.02);
            assert!(
                way(play.hand.at(), at) < 0.1,
                "{after}: {:?}",
                play.hand.at()
            );
        }
        let still = Hand::new();
        assert_eq!(still.speed(), ((1.0, 0.0), 0.0));
    }

    #[test]
    fn out_of_the_circle_it_comes_over_the_axis_and_the_ribbon_gets_its_length() {
        // The first beat calls it from the circle's right side.
        let mut play = Play::new(steady(1.9, 0.5, 4));
        while !matches!(play.hand.state, State::Leave { .. }) && play.t < 1.9 {
            play.step(0.02, true);
        }
        let from = play.hand.at();
        assert!(from.0 > 55.0, "{from:?}");
        assert_eq!(play.hand.span(), SPAN_WAITING);
        for i in 1..=5 {
            play.step(0.02, true);
            let State::Leave { u, .. } = play.hand.state else {
                panic!("it is on its way");
            };
            let x = from.0 + (AXIS - from.0) * smooth(2.5 * u);
            assert!(near(play.hand.at().0, x, 1e-3), "{i}: {:?}", play.hand.at());
            assert!(i > 1 || play.hand.at().0 > 54.0);
        }
        // 0.1 s, the time constant: from 0.9 s to 0.75 of a beat but for a share of 1 / e.
        assert!(near(play.hand.span(), 0.5681, 1e-3), "{}", play.hand.span());
    }

    #[test]
    fn a_hand_one_unit_over_the_plane_is_not_down() {
        for (over, touched) in [(1.0, false), (0.99, true)] {
            let mut play = Play::new(steady(2.0, 0.5, 8));
            play.until(3.99, 0.02);
            // The beat sounded just before this step, so nothing is flown up to it.
            play.hand.at.1 = ICTUS - over;
            play.beats[4] = play.t - 0.001;
            let landing = play.step(0.02, true).expect("a landing");
            assert_eq!(landing.touched, touched, "{over}");
        }
    }

    #[test]
    fn a_long_stall_lands_once() {
        let mut play = Play::new(steady(2.0, 0.5, 20));
        play.until(4.1, 0.02);
        let landing = play.step(3.0, true).expect("a landing");
        let before = play.hand.trail().any(|s| near(s.age, 3.0, 1e-3));
        assert!(before, "the way before it is as old as the stall");
        assert!(near(play.t - landing.age, 7.0, 1e-3), "{landing:?}");
        assert!(play.hand.way.len() <= KEPT);
        let met = play.until(8.1, 0.02);
        assert_eq!(met.len(), 2);
    }

    #[test]
    fn it_comes_out_of_the_crossing_and_goes_back() {
        let mut play = Play::new(Vec::new());
        assert_eq!((play.hand.at(), play.hand.size()), (CROSSING, 0.0));
        let mut up = CROSSING.1;
        for _ in 0..29 {
            play.step(0.02, true);
            assert!(play.hand.at().1 < up);
            up = play.hand.at().1;
        }
        assert_eq!(play.hand.size(), 1.0);
        assert!(near(up, TOP + 1.0, 0.1), "the circle's top point: {up}");
        for _ in 0..21 {
            play.step(0.02, false);
        }
        assert_eq!((play.hand.at(), play.hand.size()), (CROSSING, 0.0));
    }

    #[test]
    fn the_fall_into_a_flagged_one_is_known_and_no_other() {
        let mut play = Play::new(steady(2.0, 0.5, 16));
        play.until(5.9, 0.02);
        // 5.9 s: 0.1 s before the flagged one at 6.0 s.
        let falling = play
            .hand
            .trail()
            .take_while(|s| s.known)
            .last()
            .expect("known");
        assert!(near(falling.age, 0.17, 0.01), "since the top: {falling:?}");
        play.until(7.4, 0.02);
        assert!(play
            .hand
            .trail()
            .take_while(|s| s.age < 1.2)
            .all(|s| !s.known));
        let mut guessed = Play::new(steady(2.0, 0.5, 16));
        guessed.ones.clear();
        while guessed.t < 8.0 {
            guessed.step(0.02, true);
            assert!(guessed.hand.trail().all(|s| !s.known));
        }
    }

    #[test]
    fn the_way_flown_never_changes_and_the_speed_is_its_own() {
        let mut play = Play::new(steady(2.0, 0.5, 16));
        play.until(5.96, 0.02);
        let (direction, speed) = play.hand.speed();
        assert!(near(direction.1, 1.0, 1e-3), "straight down: {direction:?}");
        assert!(near(speed, FASTEST * 0.9, 12.0), "{speed}");
        let mut aslant = Play::new(steady(2.0, 0.5, 16));
        aslant.until(6.4, 0.02);
        let ((x, y), _) = aslant.hand.speed();
        assert!(
            x < -0.2 && y > 0.2 && near(x.hypot(y), 1.0, 1e-3),
            "{x} {y}"
        );
        let now = play.hand.at();
        play.step(0.02, true);
        let then = play.hand.trail().find(|s| near(s.age, 0.02, 1e-4));
        assert_eq!(then.expect("still there").at, now);
        let ages: Vec<f32> = play.hand.trail().map(|s| s.age).collect();
        assert!(ages
            .windows(2)
            .all(|a| a[0] <= a[1] && a[1] - a[0] <= STEP + 1e-4));
    }

    #[test]
    fn louder_music_makes_the_gesture_and_the_ribbon_larger() {
        let small = Flight {
            size: SIZE.0,
            lift: LIFT.0,
            from: AXIS,
            to: AXIS,
            last: true,
            w: 1.0,
        };
        let large = Flight {
            size: SIZE.1,
            ..small
        };
        assert!(large.at(REBOUND).1 < small.at(REBOUND).1);
        let mut play = Play::new(steady(2.0, 0.5, 16));
        play.until(6.0, 0.02);
        assert!(
            near(play.hand.span(), SPAN.1 * 0.5, 0.01),
            "{}",
            play.hand.span()
        );
    }

    #[test]
    fn the_patterns_are_those_of_the_design() {
        let table: [&[f32]; 7] = [
            &[50.0],
            &[50.0, 66.0],
            &[50.0, 74.0, 63.0],
            &[50.0, 32.0, 74.0, 63.0],
            &[50.0, 32.0, 74.0, 63.0, 74.0],
            &[50.0, 41.0, 32.0, 68.0, 77.0, 59.0],
            &[50.0, 41.0, 32.0, 68.0, 77.0, 59.0, 70.0],
        ];
        let places =
            |count: u32, beats: u32| (1..=beats).map(|b| slot(count, b)).collect::<Vec<_>>();
        for (count, xs) in (1..).zip(table) {
            assert_eq!(places(count, count), *xs, "{count}");
        }
        assert_eq!(places(3, 5), [50.0, 74.0, 63.0, 74.0, 63.0], "a long three");
        assert_eq!(places(2, 4), [50.0, 66.0, 77.0, 66.0], "a long two");
    }

    #[test]
    fn the_nearest_neighbour_is_of_the_bar_s_pattern() {
        assert_eq!(neighbour(6, 1, 1.0), 9.0);
        assert_eq!(neighbour(4, 2, 1.0), 18.0);
        assert_eq!(neighbour(3, 2, 0.5), 5.5);
        assert_eq!(neighbour(4, 5, 1.0), 11.0);
    }

    #[test]
    fn every_sequence_of_the_bar_is_flown_without_a_jump() {
        for (name, ones) in crate::bar::tests::SEQUENCES {
            for bpm in [60.0, 100.0, 170.0] {
                for dt in [1.0 / 50.0, 1.0 / 60.0] {
                    let period = 60.0 / bpm;
                    let n = ones.len();
                    let mut play = Play::new(steady(2.0, period, n + 2));
                    play.ones = ones.chars().map(|c| c != '.').collect();
                    let mut landed = Vec::new();
                    let mut after_last = false;
                    // Until two beats have sounded the hand takes the beat for 0.5 s, and its
                    // limit with it: it may hurry then, but never jump.
                    let mut first = 0.0_f32;
                    while play.t < 2.0 + (n as f32 + 0.5) * period {
                        let landing = play.step(dt, true);
                        let flight = match play.hand.state {
                            State::Beat { flight, u } => Some((flight, u)),
                            _ => None,
                        };
                        if let Some(l) = landing {
                            let what = format!("{name} {bpm} {dt}: beat {}", landed.len());
                            assert!(l.touched, "{what}");
                            if after_last {
                                assert_eq!(l.x, AXIS, "{what}");
                            }
                            landed.push(play.t - l.age);
                            if landed.len() == 2 {
                                first = play.worst;
                                play.worst = 0.0;
                            }
                            after_last = flight.is_some_and(|(f, _)| f.last);
                        }
                        if let Some((f, u)) = flight.filter(|(f, u)| f.last && *u >= REBOUND) {
                            assert_eq!(play.hand.at().0, AXIS, "{name} {bpm} {f:?} {u}");
                        }
                    }
                    let beats = &play.beats[..landed.len()];
                    assert_eq!(landed.len(), n + 1, "{name} {bpm} {dt}");
                    assert!(landed.iter().zip(beats).all(|(a, b)| near(*a, *b, 1e-4)));
                    assert!(first <= 1.001, "{name} {bpm} {dt}: {first}");
                    assert!(play.worst < 0.99, "{name} {bpm} {dt}: {}", play.worst);
                }
            }
        }
    }

    #[test]
    fn three_beats_down_out_up() {
        let mut play = Play::new(steady(2.0, 0.5, 20));
        play.ones = (0..20).map(|i| i % 3 == 0).collect();
        let mut xs = Vec::new();
        while play.t < 11.4 {
            if let Some(l) = play.step(0.02, true) {
                xs.push(l.x);
            }
        }
        assert_eq!(xs[12..18], [50.0, 74.0, 63.0, 50.0, 74.0, 63.0], "{xs:?}");
    }

    /// A hand in the splash, stepped in `dt` steps to `to` seconds with nothing heard; `shown` from
    /// `from` on (before that it is not). Each step's landing and the hand after it.
    fn splash(to: f32, dt: f32, shown_from: f32) -> (Hand, Vec<(f32, Option<Landing>, Point)>) {
        let mut hand = Hand::splash();
        let (mut t, mut seen) = (0.0, Vec::new());
        while t + dt <= to + 1e-4 {
            t += dt;
            let landing = hand.step(dt, &no_facts(), None, t >= shown_from);
            seen.push((t, landing, hand.at()));
        }
        (hand, seen)
    }

    #[test]
    fn the_splash_hand_follows_its_path() {
        let (_, seen) = splash(splash::ENDS, 0.02, 0.0);
        for (t, _, at) in &seen {
            let want = splash::path(*t);
            assert!(way(*at, want) < 0.01, "{t}: {at:?} against {want:?}");
        }
    }

    #[test]
    fn it_lands_once_at_the_landing() {
        let (_, seen) = splash(splash::ENDS + 1.0, 0.02, 0.0);
        let landed: Vec<f32> = seen
            .iter()
            .filter_map(|(t, l, _)| l.map(|l| t - l.age))
            .collect();
        assert_eq!(landed.len(), 1, "{landed:?}");
        assert!(near(landed[0], splash::LANDS, 1e-4), "{landed:?}");
        let first = seen.iter().find_map(|(_, l, _)| *l).expect("a landing");
        assert_eq!(first.x, AXIS);
        assert!(first.touched);
    }

    #[test]
    fn the_fall_is_drawn_as_known() {
        let (hand, _) = splash(splash::ENDS, 0.01, 0.0);
        let mut both = (false, false);
        for sample in hand.trail() {
            let u = splash::ENDS - sample.age;
            if (u - splash::HANG).abs() < 0.02 || (u - splash::LIFTS).abs() < 0.02 {
                continue;
            }
            assert_eq!(sample.known, splash::falls(u), "at {u}");
            if sample.known {
                both.0 = true;
            } else {
                both.1 = true;
            }
        }
        assert_eq!(both, (true, true));
    }

    #[test]
    fn after_the_splash_it_circles_without_a_jump() {
        let (hand, seen) = splash(splash::ENDS + 1.0, 0.02, 0.0);
        assert_eq!(hand.splash_at(), None);
        assert!(matches!(hand.state, State::Circle { .. }));
        let steps: Vec<f32> = seen.windows(2).map(|w| way(w[0].2, w[1].2)).collect();
        let at = seen
            .iter()
            .position(|(t, ..)| *t >= splash::ENDS)
            .expect("the end");
        // The rise slows into the top point; the circle then goes at its own speed.
        let circling = CIRCLE_RADIUS * std::f32::consts::TAU / CIRCLE_SECS * 0.02;
        let across = steps[at - 1].max(steps[at]);
        assert!(across <= steps[at - 2].max(circling) + 0.01, "{steps:?}");
    }

    #[test]
    fn into_an_empty_screen_it_merges_from_the_landing() {
        let (_, seen) = splash(splash::LANDS, 0.02, f32::INFINITY);
        for (t, _, at) in &seen {
            assert!(way(*at, splash::path(*t)) < 0.01, "{t}");
        }
        let end = splash::LANDS + MERGE_SECS + 0.02;
        let (hand, _) = splash(end, 0.02, f32::INFINITY);
        assert_eq!(hand.size(), 0.0);
        assert!(way(hand.at(), CROSSING) < 0.01, "{:?}", hand.at());
    }

    #[test]
    fn a_track_after_the_landing_takes_it_up_again() {
        let (hand, seen) = splash(splash::LANDS + 1.5, 0.02, splash::LANDS + 0.2);
        let largest = seen
            .windows(2)
            .map(|w| way(w[0].2, w[1].2))
            .fold(0.0, f32::max);
        assert!(largest < 0.35 * 20.0, "{largest}");
        assert!(hand.size() > 0.99);
        assert!(hand.at().1 < ICTUS - 20.0, "{:?}", hand.at());
    }

    #[test]
    fn a_skip_puts_it_on_the_circle() {
        let mut hand = Hand::splash();
        hand.step(0.3, &no_facts(), None, true);
        hand.skip();
        assert_eq!(hand.at(), around(0.0));
        assert_eq!(hand.size(), 1.0);
        assert_eq!(hand.splash_at(), None);
        assert_eq!(hand.trail().count(), 0);
    }

    #[test]
    fn a_long_frame_still_lands() {
        let mut hand = Hand::splash();
        let landing = hand.step(1.5, &no_facts(), None, true).expect("a landing");
        assert!(near(landing.age, 0.4, 0.01), "{landing:?}");
    }

    #[test]
    fn in_the_splash_the_hand_keeps_its_short_span() {
        let mut hand = Hand::splash();
        let quiet = Facts::quiet();
        for _ in 0..30 {
            hand.step(0.02, &quiet, None, true);
        }
        assert!(
            (hand.span - SPAN_SPLASH).abs() < (hand.span - SPAN_WAITING).abs(),
            "{}",
            hand.span
        );
    }
}
