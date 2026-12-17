//! The figure: a T whose bar is the plane of the beat and whose stem is the fall of the one, and the
//! [`Hand`] that conducts above it. Each beat tips the bar, each kick presses the stem, a known one
//! flashes, and the beats of a known bar leave their marks in the bar. Pure: it puts flat shapes
//! into a [`Batch`]; sizes are in units of the logo's 100 x 100 frame, y pointing down.

use std::time::Instant;

use super::colours::{Scene, Scenes};
use super::hand::{neighbour, smooth, Hand, Landing, Point, AXIS, CROSSING, RADIUS};
use super::splash;
use crate::bar::Place;
use crate::batch::{Batch, Ink};
use crate::colours::{CREAM, NEON};
use crate::music::Facts;
use crate::palette::{luma, mix, set_luma};
use crate::viz::Band;

type Rgb = [u8; 3];

/// The bar's top edge: the plane the beats land on.
pub const PLANE: f32 = CROSSING.1 - STROKE;
/// Half the width of bar and stem, half the bar's length, and where the stem's round end is centred.
const STROKE: f32 = 7.0;
const BAR: f32 = 30.0;
const FOOT: f32 = 86.0;
/// The stem's upper end lies this far under the crossing, so that its round cap stays in the bar.
const STEM_IN: f32 = STROKE / 2.0;

/// What the logo covers in figure units: left, top, right, bottom (the bar tilted, no hand).
pub fn logo_box() -> (f32, f32, f32, f32) {
    let (sin, cos) = REST_TILT.to_radians().sin_cos();
    let (half, lift) = (BAR * cos + STROKE, BAR * sin.abs() + STROKE);
    (AXIS - half, CROSSING.1 - lift, AXIS + half, FOOT + STROKE)
}

/// The logo's and the rest pose's tilt in degrees (the right end higher), and the way there.
const REST_TILT: f32 = -8.0;
const REST_SECS: f32 = 0.4;

/// All amounts of the T's springs times this: the one value to tune on the device.
const SPRINGS: f32 = 1.5;
/// The bar's spring: hertz and damping ratio; degrees of tilt at a beat far off the axis (and more
/// by its strength), units of dip on a one.
const BAR_SPRING: (f32, f32) = (6.0, 0.45);
const TILT: f32 = 4.0;
const TILT_HARD: f32 = 3.4;
const ONE_DIP: f32 = 2.0;
/// How far off the axis a beat tips the bar fully.
const SIDE: f32 = 24.0;
/// The stem's spring, its units of dip on a kick, less on beat one, and how long it is followed.
const STEM_SPRING: (f32, f32) = (8.0, 0.5);
const KICK_DIP: f32 = 1.9;
const KICK_DIP_ONE: f32 = 1.3;
/// The share of an amount that the softest hit still has.
const SOFT: f32 = 0.4;

/// A known one lights the whole bar this long, and it takes this long back to its colour.
const FLASH_SECS: f32 = 0.12;
const FLASH_BACK_SECS: f32 = 0.25;
/// The splash's landing lights the bar by this much brightness instead (the landing boost).
const FLASH_Y: f32 = 15.0;
/// The splash's landing: a one of middle strength, at full share (1.3 x 0.7 at `SQUASH_ONE`).
const SPLASH_STRENGTH: f32 = 0.5;

/// How much wider and flatter the landing presses the hand at middle strength, and how long: on
/// beat one and on the others.
const SQUASH_ONE: f32 = 0.30;
const SQUASH: f32 = 0.15;
const LAND_ONE_SECS: f32 = 0.12;
const LAND_SECS: f32 = 0.08;
/// The landing's extra light: brightness of a soft and more of a hard beat, and how long.
const LIGHT: f32 = 5.0;
const LIGHT_HARD: f32 = 10.0;
const LIGHT_SECS: f32 = 0.12;
/// How much longer the hand is at its fastest flight, and the speed (units a beat) that counts as it.
const STRETCH: f32 = 0.35;
const STRETCH_AT: f32 = 170.0;
/// How much the waiting hand swells with the loudness.
const BREATH: f32 = 0.12;
const BREATH_TAU: f32 = 0.1;

/// The marks' radius by strength, the least for a one, the gap between two, the least
/// where they stand close, and how long they grow.
const MARK: f32 = 2.5;
const MARK_HARD: f32 = 1.5;
const MARK_ONE: f32 = 3.5;
const MARK_GAP: f32 = 3.0;
const MARK_LEAST: f32 = 1.0;
const MARK_SECS: f32 = 0.1;
/// Two landings closer than this are on the same spot.
const SAME_SPOT: f32 = 1.0;
/// More beats than this in a bar leave no further mark.
const MARKS: usize = 16;

/// An onset is another one if it is at least this many seconds younger than the last would be.
const SAME_ONSET: f32 = 0.001;

/// How the ribbon tapers, and the largest step from one of its discs to the next, in pixels: of the
/// place and of the radius.
const TAPER: f32 = 0.6;
const DISC_EVERY: f32 = 2.0;
const RADIUS_EVERY: f32 = 0.5;
/// The corners of the pressed hand.
const CORNERS: usize = 48;

/// How far the sky's dots keep from T and hand, in pixels.
const CLEAR: f32 = 7.0;

/// What the figure shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pose {
    /// It conducts, or waits for a beat.
    Live,
    /// The logo's pose in the track's colours.
    Rest,
    /// The logo in the brand's colours.
    Logo,
    /// The start: from the logo up, the landing and up again (see `splash`).
    Splash,
}

/// Where the figure stands on the screen, in pixels: its axis, its plane and one unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Field {
    pub x: f32,
    pub plane: f32,
    pub unit: f32,
}

impl Field {
    /// A figure x in px.
    pub fn x(&self, x: f32) -> f32 {
        self.x + (x - AXIS) * self.unit
    }

    fn at(&self, (x, y): Point) -> (f32, f32) {
        (
            self.x + (x - AXIS) * self.unit,
            self.plane + (y - PLANE) * self.unit,
        )
    }
}

/// How the figure's shapes are put down: as they are in the colours of `scenes`, or `grow`
/// pixels thicker and all in the sky's colour.
#[derive(Clone, Copy)]
struct Coat<'a> {
    scenes: Scenes<'a>,
    grow: f32,
}

impl Coat<'_> {
    fn ink(&self, colour: impl Fn(&Scene) -> Rgb) -> Ink {
        let cut = self.grow > 0.0;
        self.scenes.ink(|s| if cut { s.sky } else { colour(s) })
    }
}

/// The beat the hand landed on last.
#[derive(Debug, Clone, Copy)]
struct Hit {
    age: f32,
    /// Its strength, and the amounts' share (beat reaction and loudness gate) at that moment.
    strength: f32,
    share: f32,
    /// How far off the axis, -1 to 1.
    side: f32,
    /// The hand was down on the plane, not still in the air.
    touched: bool,
    /// Beat one of the bar, and whether it is known to be.
    one: bool,
    known: bool,
}

#[derive(Debug, Clone, Copy)]
struct Kick {
    age: f32,
    /// Units of dip at its start.
    dip: f32,
}

/// A beat of the known bar, where the hand landed.
#[derive(Debug, Clone, Copy)]
struct Mark {
    x: f32,
    radius: f32,
    /// Seconds since it began to grow; below 0 while it waits.
    age: f32,
}

pub struct Figure {
    hand: Hand,
    pose: Pose,
    /// The logo pose's stem: cream, or ink on the cream About sheet.
    logo_stem: Rgb,
    /// How far it is in the rest pose, 0 to 1.
    rest: f32,
    hit: Option<Hit>,
    kick: Option<Kick>,
    /// Seconds since the last low onset.
    heard: f32,
    marks: Vec<Mark>,
    /// The bar began with a flagged one: its beats leave marks.
    earning: bool,
    energy: f32,
    breath: f32,
    /// Seconds since the splash's landing.
    flash: Option<f32>,
    last: Option<Instant>,
}

/// A spring of `(hertz, damping ratio)` let go at 1, `age` seconds later.
fn spring((hz, damping): (f32, f32), age: f32) -> f32 {
    let turn = std::f32::consts::TAU * hz * age;
    (-damping * turn).exp() * ((1.0 - damping * damping).sqrt() * turn).cos()
}

/// The share of an amount at a hit of `strength`.
fn hard(strength: f32) -> f32 {
    SOFT + (1.0 - SOFT) * strength
}

/// One disc of the ribbon, in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Disc {
    at: (f32, f32),
    radius: f32,
    colour: Ink,
}

/// Puts `discs` close enough to be one shape: leaves out those that add nothing to the last one and
/// fills the gaps between the others.
fn strung(discs: impl Iterator<Item = Disc>, mut put: impl FnMut(Disc)) {
    let mut last: Option<Disc> = None;
    for disc in discs {
        let from = last.unwrap_or(disc);
        let (dx, dy) = (disc.at.0 - from.at.0, disc.at.1 - from.at.1);
        let (way, grown) = (dx.hypot(dy), disc.radius - from.radius);
        if last.is_some() && way < DISC_EVERY && grown < RADIUS_EVERY {
            continue;
        }
        let steps = (way / DISC_EVERY).ceil().max(1.0);
        for i in 1..=steps as u32 {
            let k = i as f32 / steps;
            put(Disc {
                at: (from.at.0 + dx * k, from.at.1 + dy * k),
                radius: from.radius + grown * k,
                colour: disc.colour,
            });
        }
        last = Some(disc);
    }
}

impl Figure {
    /// In the rest pose.
    pub fn new() -> Self {
        Self {
            hand: Hand::new(),
            pose: Pose::Rest,
            logo_stem: CREAM,
            rest: 1.0,
            hit: None,
            kick: None,
            heard: f32::INFINITY,
            marks: Vec::with_capacity(MARKS),
            earning: false,
            energy: 0.0,
            breath: 0.0,
            flash: None,
            last: None,
        }
    }

    /// The logo, about to fly the splash.
    pub fn splash() -> Self {
        Self {
            pose: Pose::Logo,
            hand: Hand::splash(),
            ..Self::new()
        }
    }

    /// A splash on its way ends at once.
    pub fn skip(&mut self) {
        self.hand.skip();
        if self.pose == Pose::Splash {
            self.rest = 0.0;
        }
    }

    /// The logo, at rest: the screens without a track.
    pub fn logo() -> Self {
        Self {
            pose: Pose::Logo,
            ..Self::new()
        }
    }

    /// The logo with a stem of another colour.
    pub fn logo_with(stem: Rgb) -> Self {
        Self {
            logo_stem: stem,
            ..Self::logo()
        }
    }

    /// On to `now`, the moment of `facts`; `place` is that of their newest beat. `gain` is the beat
    /// reaction's share of every amount; at 0 the figure rests. The hand's flight and breath are not
    /// amounts but where the beat is: they stay whole at any share above 0 (the maintainer,
    /// 2026-12-17). Says where the hand landed, if a beat landed in this step.
    pub fn step(
        &mut self,
        now: Instant,
        facts: &Facts,
        place: Option<Place>,
        gain: f32,
        pose: Pose,
    ) -> Option<Landing> {
        let since = self
            .last
            .map(|last| now.saturating_duration_since(last).as_secs_f32());
        let dt = since.unwrap_or(0.0);
        self.last = Some(now);
        self.pose = if pose == Pose::Live && gain <= 0.0 {
            Pose::Rest
        } else {
            pose
        };
        let live = self.pose == Pose::Live;
        let splashing = self.pose == Pose::Splash;
        let way = if live || splashing { -dt } else { dt };
        self.rest = (self.rest + way / REST_SECS).clamp(0.0, 1.0);
        self.energy = facts.energy;
        for age in [
            self.hit.as_mut().map(|hit| &mut hit.age),
            self.kick.as_mut().map(|kick| &mut kick.age),
            self.flash.as_mut(),
            Some(&mut self.heard),
        ]
        .into_iter()
        .flatten()
        {
            *age += dt;
        }
        for mark in &mut self.marks {
            mark.age += dt;
        }

        let landing = self.hand.step(dt, facts, place, live || splashing);
        if let (true, Some(u)) = (splashing, self.hand.splash_at()) {
            // The bar levels on the splash's own clock.
            self.rest = 1.0 - (u / splash::LEVELS).min(1.0);
        }
        let share = if facts.gate { gain } else { 0.0 };
        if let (true, Some(landing)) = (splashing, landing) {
            self.hit = Some(Hit {
                age: landing.age,
                strength: SPLASH_STRENGTH,
                share: 1.0,
                side: 0.0,
                touched: true,
                one: true,
                known: false,
            });
            self.flash = Some(landing.age);
        } else if let Some(landing) = landing {
            self.land(landing, facts, place, share);
        } else if !self.hand.conducting() {
            self.marks.clear();
            self.earning = false;
        }
        if let Some(low) = facts.onsets[Band::Low as usize] {
            // Younger than the last one can be by now: another one.
            let fresh = low.age + SAME_ONSET < self.heard;
            self.heard = low.age;
            if live && fresh {
                let one = self.hand.conducting() && self.hit.is_some_and(|hit| hit.one);
                let dip = if one { KICK_DIP_ONE } else { KICK_DIP };
                self.kick = Some(Kick {
                    age: low.age,
                    dip: SPRINGS * share * dip * hard(low.strength),
                });
            }
        }
        let breath = if self.hand.conducting() {
            0.0
        } else {
            BREATH * facts.loudness
        };
        self.breath += (breath - self.breath) * (1.0 - (-dt / BREATH_TAU).exp());
        landing
    }

    /// A beat has sounded for the hand.
    fn land(&mut self, landing: Landing, facts: &Facts, place: Option<Place>, share: f32) {
        let Some(beat) = facts.beats[0] else {
            return;
        };
        let one = place.is_none_or(|place| place.beat == 1);
        self.hit = Some(Hit {
            age: landing.age,
            strength: beat.strength,
            share,
            side: ((landing.x - AXIS) / SIDE).clamp(-1.0, 1.0),
            touched: landing.touched,
            one,
            known: beat.downbeat,
        });
        // The marks count a bar that a flagged one began, up to where the next one is expected.
        if beat.downbeat || one || !place.is_some_and(|place| place.known) {
            self.marks.clear();
            self.earning = beat.downbeat;
        }
        if !self.earning {
            return;
        }
        let full = MARK + MARK_HARD * beat.strength;
        let full = if beat.downbeat {
            full.max(MARK_ONE)
        } else {
            full
        };
        let gap = place.map_or(f32::INFINITY, |place| {
            neighbour(place.count, place.beat, place.w)
        });
        let radius = full.min(((gap - MARK_GAP) / 2.0).max(MARK_LEAST));
        let same = |mark: &&mut Mark| (mark.x - landing.x).abs() < SAME_SPOT;
        if let Some(mark) = self.marks.iter_mut().find(same) {
            mark.radius = mark.radius.max(radius);
        } else if self.marks.len() < MARKS {
            // The one's mark waits until its flash is over.
            let wait = if beat.downbeat {
                FLASH_SECS + FLASH_BACK_SECS
            } else {
                0.0
            };
            self.marks.push(Mark {
                x: landing.x,
                radius,
                age: landing.age - wait,
            });
        }
    }

    /// The bar's tilt in degrees (the right end down) and how far bar and stem's end are pressed
    /// down.
    fn tee(&self) -> (f32, f32) {
        let mut tilt = REST_TILT * smooth(self.rest);
        let mut dip = 0.0;
        if let Some(hit) = self.hit {
            let amount = SPRINGS * hit.share * spring(BAR_SPRING, hit.age);
            tilt += amount * (TILT + TILT_HARD * hit.strength) * hard(hit.strength) * hit.side;
            if hit.one {
                dip += amount * ONE_DIP * hit.strength;
            }
        }
        if let Some(kick) = self.kick {
            dip += kick.dip * spring(STEM_SPRING, kick.age);
        }
        (tilt, dip)
    }

    /// Puts the figure's shapes into `batch`, back to front.
    pub fn draw<'a>(&self, batch: &mut Batch, field: Field, scenes: impl Into<Scenes<'a>>) {
        let scenes = scenes.into();
        self.put(batch, field, Coat { scenes, grow: 0.0 });
    }

    /// Clears the sky's dots from around T, hand and ribbon, in the sky's colour.
    pub fn cut_out<'a>(&self, batch: &mut Batch, field: Field, scenes: impl Into<Scenes<'a>>) {
        let scenes = scenes.into();
        self.put(
            batch,
            field,
            Coat {
                scenes,
                grow: CLEAR,
            },
        );
    }

    fn put(&self, batch: &mut Batch, field: Field, coat: Coat) {
        let grow = coat.grow;
        let (bar, stem) = match self.pose {
            Pose::Logo => (coat.ink(|_| NEON), coat.ink(|_| self.logo_stem)),
            _ => (coat.ink(|s| self.bar_colour(s)), coat.ink(|s| s.t)),
        };
        let (tilt, dip) = self.tee();
        let (sin, cos) = tilt.to_radians().sin_cos();
        let middle = CROSSING.1 + dip;
        let stroke = STROKE * field.unit;
        let on_bar = |x: f32| field.at((AXIS + x * cos, middle + x * sin));
        let neck = field.at((AXIS, middle + STEM_IN));
        batch.capsule(neck, field.at((AXIS, FOOT)), stroke, grow, stem);
        batch.capsule(on_bar(-BAR), on_bar(BAR), stroke, grow, bar);
        for mark in &self.marks {
            let radius = mark.radius * smooth(mark.age / MARK_SECS) * field.unit;
            batch.disc(on_bar(mark.x - AXIS), radius, grow, coat.ink(|s| s.mark));
        }
        self.ribbon(batch, field, coat);
        self.head(batch, field, coat);
    }

    fn bar_colour(&self, scene: &Scene) -> Rgb {
        let back = |age: f32| ((age - FLASH_SECS) / FLASH_BACK_SECS).clamp(0.0, 1.0);
        if let Some(age) = self.flash.filter(|age| back(*age) < 1.0) {
            let lit = (luma(scene.bar) + FLASH_Y * (1.0 - back(age))).min(scene.hand_ceiling);
            return set_luma(scene.bar, lit);
        }
        match self.hit.filter(|hit| hit.known) {
            Some(hit) => mix(scene.known, scene.bar, back(hit.age)),
            None => scene.bar,
        }
    }

    /// The hand's radius in pixels where it neither flies nor lands.
    fn radius(&self, field: Field) -> f32 {
        RADIUS * self.hand.size() * (1.0 + self.breath) * field.unit
    }

    /// The way flown, as discs that shrink towards its end and lie close enough to be one shape.
    fn ribbon(&self, batch: &mut Batch, field: Field, coat: Coat) {
        let (span, root) = (self.hand.span(), self.radius(field));
        let plain = coat.ink(|s| s.hand(self.energy));
        let known = coat.ink(|s| s.known);
        let way = self.hand.trail().rev().filter(|s| s.age < span);
        let discs = way.map(|sample| Disc {
            at: field.at(sample.at),
            radius: root * (1.0 - sample.age / span).powf(TAPER),
            colour: if sample.known { known } else { plain },
        });
        strung(discs, |disc| {
            batch.disc(disc.at, disc.radius, coat.grow, disc.colour);
        });
    }

    /// The hand itself: pressed flat on the plane when it lands, stretched along its way in flight.
    fn head(&self, batch: &mut Batch, field: Field, coat: Coat) {
        let grow = coat.grow;
        let radius = self.radius(field);
        let at = self.hand.at();
        let falls = self.hand.trail().next().is_some_and(|s| s.known);
        let hit = self.hit.filter(|_| {
            self.hand.conducting() || self.flash.is_some_and(|age| age < LAND_ONE_SECS)
        });
        let down = |secs: f32| hit.filter(|hit| hit.touched && hit.age < secs);
        let lit = down(LIGHT_SECS);
        let ink = coat.ink(|scene| {
            let plain = scene.hand(self.energy);
            match lit {
                _ if falls => scene.known,
                Some(hit) if hit.known => scene.known,
                Some(hit) => scene.landed(plain, hit.share * (LIGHT + LIGHT_HARD * hit.strength)),
                None => plain,
            }
        });
        let Some(hit) = hit else {
            batch.disc(field.at(at), radius, grow, ink);
            return;
        };
        let (squash, secs) = if hit.one {
            (SQUASH_ONE, LAND_ONE_SECS)
        } else {
            (SQUASH, LAND_SECS)
        };
        if let Some(hit) = down(secs) {
            let flat = hit.share * squash * (0.5 + hit.strength) * (1.0 - hit.age / secs);
            // Its lower edge stays where it is.
            let (x, y) = field.at((at.0, at.1 + RADIUS * flat));
            let corners: [(f32, f32); CORNERS] = std::array::from_fn(|i| {
                let turn = i as f32 / CORNERS as f32 * std::f32::consts::TAU;
                let (sin, cos) = turn.sin_cos();
                (
                    x + radius * (1.0 + flat) * cos,
                    y + radius * (1.0 - flat) * sin,
                )
            });
            batch.polygon(&corners, grow, ink);
            return;
        }
        let ((dx, dy), speed) = self.hand.speed();
        let long = 1.0 + STRETCH * (speed / STRETCH_AT).min(1.0);
        let thin = radius / long.sqrt();
        let half = radius * long - thin;
        let (x, y) = field.at(at);
        let end = |by: f32| (x + dx * by, y + dy * by);
        batch.capsule(end(-half), end(half), thin, grow, ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bar::Bar;
    use crate::batch::tests::{coverage, top};
    use crate::draw::tint;
    use crate::music::{Beat, FPeak, Hit as Heard, Next, Source};
    use crate::palette::luma;
    use crate::plane::colours::derive;
    use crate::plane::colours::without_track;
    use crate::plane::hand::ICTUS;
    use crate::plane::splash;
    use crate::react::BANDS;
    use std::time::Duration;

    const PERIOD: f32 = 0.6;
    const FIELD: Field = Field {
        x: 960.0,
        plane: 600.0,
        unit: 4.0,
    };

    /// A figure that hears steady beats from 2 s on, at 50 frames a second.
    struct Play {
        figure: Figure,
        bar: Bar,
        base: Instant,
        frame: u32,
        /// Which beats are flagged, and from which on.
        ones: fn(usize) -> bool,
        strength: f32,
        gain: f32,
        gate: bool,
        loudness: f32,
        pose: Pose,
        /// Beats sound at all; a kick on each, or alone every beat's length.
        beats: bool,
        kicks: bool,
    }

    fn four(i: usize) -> bool {
        i.is_multiple_of(4)
    }

    impl Play {
        fn new(ones: fn(usize) -> bool) -> Self {
            Self {
                figure: Figure::new(),
                bar: Bar::new(),
                base: Instant::now(),
                frame: 0,
                ones,
                strength: 0.5,
                gain: 1.0,
                gate: true,
                loudness: 0.0,
                pose: Pose::Live,
                beats: true,
                kicks: false,
            }
        }

        fn t(&self) -> f32 {
            self.frame as f32 * 0.02
        }

        fn step(&mut self) -> Option<Landing> {
            self.frame += 1;
            let since = self.t() - 2.0;
            let sounded = if since < -1e-4 {
                0
            } else {
                ((since + 1e-4) / PERIOD) as usize + 1
            };
            let age = |i: usize| (since - i as f32 * PERIOD).max(0.0);
            let last = sounded.checked_sub(1);
            let heard = Heard {
                age: last.map_or(0.0, age),
                strength: 1.0,
            };
            let facts = Facts {
                source: Source::Server,
                confidence: 1.0,
                downbeats: true,
                beats: [1, 2, 3].map(|back| {
                    let i = sounded.checked_sub(back).filter(|_| self.beats)?;
                    Some(Beat {
                        id: i as u64,
                        age: age(i),
                        strength: self.strength,
                        downbeat: (self.ones)(i),
                    })
                }),
                next: self.beats.then(|| Next {
                    ahead: sounded as f32 * PERIOD - since,
                    strength: self.strength,
                    downbeat: (self.ones)(sounded),
                }),
                onsets: [last.filter(|_| self.kicks).map(|_| heard), None, None],
                levels: [0.0; BANDS],
                f_peak: FPeak {
                    hz: 0.0,
                    amplitude: 0.0,
                },
                loudness: self.loudness,
                gate: self.gate,
                energy: 0.5,
            };
            let place = self.bar.step(&facts);
            let now = self.base + Duration::from_millis(u64::from(self.frame) * 20);
            self.figure.step(now, &facts, place, self.gain, self.pose)
        }

        /// To `after` seconds after beat `i`.
        fn to(&mut self, i: usize, after: f32) -> &mut Self {
            while self.t() + 0.01 < 2.0 + i as f32 * PERIOD + after {
                self.step();
            }
            self
        }

        fn drawn(&self) -> Batch {
            drawn(&self.figure)
        }

        fn marks(&self) -> Vec<f32> {
            let grown = self.figure.marks.iter().filter(|m| m.age > 0.0);
            grown.map(|m| m.x).collect()
        }

        /// The largest tilt and dip over the beat that has just landed.
        fn most(&mut self) -> (f32, f32) {
            let mut most = (0.0_f32, 0.0_f32);
            for _ in 0..20 {
                let (tilt, dip) = self.figure.tee();
                if tilt.abs() > most.0.abs() {
                    most.0 = tilt;
                }
                most.1 = most.1.max(dip.abs());
                self.step();
            }
            most
        }
    }

    fn scene() -> Scene {
        derive(None)
    }

    fn own(scene: &Scene) -> Coat<'_> {
        Coat {
            scenes: scene.into(),
            grow: 0.0,
        }
    }

    fn drawn(figure: &Figure) -> Batch {
        let mut batch = Batch::default();
        figure.draw(&mut batch, FIELD, &scene());
        batch
    }

    fn has(batch: &Batch, colour: Rgb) -> bool {
        batch.vertices().iter().any(|v| v.old == solid(colour))
    }

    fn solid([r, g, b]: Rgb) -> [u8; 4] {
        [r, g, b, 255]
    }

    /// The colour on top at a point in the figure's units.
    fn on_top(batch: &Batch, at: Point) -> Option<[u8; 4]> {
        top(batch, FIELD.at(at))
    }

    fn settled(pose: Pose) -> Figure {
        let mut play = Play::new(four);
        (play.pose, play.beats) = (pose, false);
        (0..100).for_each(|_| {
            play.step();
        });
        play.figure
    }

    #[test]
    fn the_logo_is_a_tilted_t_in_the_brand_s_two_colours() {
        let batch = drawn(&settled(Pose::Logo));
        let colours = [solid(NEON), solid(CREAM)];
        assert!(batch.vertices().iter().all(|v| colours.contains(&v.old)));
        assert_eq!(on_top(&batch, CROSSING), Some(solid(NEON)), "no hand on it");
        assert_eq!(on_top(&batch, (AXIS, 80.0)), Some(solid(CREAM)));
        let lift = BAR * REST_TILT.to_radians().sin();
        for (side, sign) in [(BAR, 1.0), (-BAR, -1.0)] {
            let end = (AXIS + side, CROSSING.1 + sign * lift);
            assert_eq!(on_top(&batch, end), Some(solid(NEON)));
            assert_eq!(on_top(&batch, (end.0, end.1 - sign * 2.2 * lift)), None);
        }
    }

    #[test]
    fn the_logo_on_cream_has_an_ink_stem_in_the_same_shape() {
        let ink = [23, 22, 28];
        let (dark, light) = (drawn(&Figure::logo_with(ink)), drawn(&Figure::logo()));
        assert_eq!(on_top(&dark, (AXIS, 80.0)), Some(solid(ink)));
        assert_eq!(on_top(&dark, CROSSING), Some(solid(NEON)));
        let places = |batch: &Batch| -> Vec<_> { batch.vertices().iter().map(|v| v.pos).collect() };
        assert_eq!(places(&dark), places(&light));
    }

    #[test]
    fn a_figure_made_as_the_logo_is_the_settled_logo() {
        assert_eq!(
            drawn(&Figure::logo()).vertices(),
            drawn(&settled(Pose::Logo)).vertices()
        );
    }

    #[test]
    fn the_rest_pose_is_the_logo_in_the_track_s_colours() {
        let (logo, rest) = (settled(Pose::Logo), settled(Pose::Rest));
        let (a, b) = (drawn(&logo), drawn(&rest));
        let places = |batch: &Batch| -> Vec<_> { batch.vertices().iter().map(|v| v.pos).collect() };
        assert!(!places(&a).is_empty());
        assert_eq!(places(&a), places(&b));
        assert!(b.vertices().iter().all(|v| v.old == solid(scene().t)));
    }

    #[test]
    fn nothing_of_the_stem_shows_above_the_bar() {
        for tilt in [0.0, 8.0, -8.0] {
            let mut figure = settled(Pose::Logo);
            figure.rest = 0.0;
            figure.hit = Some(Hit {
                age: 0.0,
                strength: 0.0,
                share: tilt / (TILT * SOFT * SPRINGS),
                side: 1.0,
                touched: true,
                one: false,
                known: false,
            });
            assert!((figure.tee().0 - tilt).abs() < 1e-3);
            let batch = drawn(&figure);
            for x in -90..=90 {
                let x = AXIS + x as f32 * 0.1;
                let first = (0..600)
                    .map(|y| y as f32 * 0.1)
                    .find_map(|y| on_top(&batch, (x, y)));
                assert_eq!(first, Some(solid(NEON)), "{tilt} at {x}");
                // Nor is there a gap between the two.
                if (x - AXIS).abs() < STROKE - 0.3 {
                    let down = CROSSING.1 + (x - AXIS) * tilt.to_radians().tan();
                    let solid = (0..100)
                        .all(|y| coverage(&batch, FIELD.at((x, down + y as f32 * 0.1))) > 0.5);
                    assert!(solid, "{tilt} at {x}");
                }
            }
        }
    }

    #[test]
    fn no_flash_and_no_marks_without_a_known_one() {
        let mut play = Play::new(|_| false);
        while play.t() < 2.0 + 16.0 * PERIOD {
            play.step();
            let batch = play.drawn();
            assert!(has(&batch, scene().t));
            assert!(!has(&batch, scene().known) && !has(&batch, scene().mark));
        }
        assert!(play.figure.hit.is_some(), "beats have landed");
    }

    #[test]
    fn a_known_one_flashes_and_the_bar_fills() {
        let mut play = Play::new(four);
        // The third bar: its fall is known, then the whole bar is lit and empty.
        play.to(12, -0.1);
        assert_eq!(play.marks().len(), 4, "the bar before is full");
        let hand = play.figure.hand.at();
        assert_eq!(on_top(&play.drawn(), hand), Some(solid(scene().known)));
        play.to(12, 0.06);
        let batch = play.drawn();
        assert!(!has(&batch, scene().mark));
        for x in [-BAR, 0.0, BAR] {
            let seen = on_top(&batch, (AXIS + x, CROSSING.1 + play.figure.tee().1));
            assert_eq!(seen, Some(solid(scene().known)));
        }
        for (i, marks) in [1, 2, 3, 4].into_iter().enumerate() {
            play.to(12 + i, 0.5);
            assert_eq!(play.marks().len(), marks);
            let batch = play.drawn();
            // Beat four falls into the next one by then.
            assert_eq!(has(&batch, scene().known), i == 3);
            let last = play.marks()[marks - 1];
            let (tilt, dip) = play.figure.tee();
            let y = CROSSING.1 + dip + (last - AXIS) * tilt.to_radians().sin();
            assert_eq!(on_top(&batch, (last, y)), Some(solid(scene().mark)));
        }
    }

    #[test]
    fn a_one_nobody_expected_flashes_and_begins_the_marks() {
        // Bars of four, then one after two beats.
        let mut play = Play::new(|i| i < 13 && four(i) || i == 14);
        play.to(14, 0.04);
        assert!(has(&play.drawn(), scene().known));
        assert_eq!(play.marks().len(), 0);
        play.to(14, 0.5);
        assert_eq!(play.marks().len(), 1);
    }

    #[test]
    fn an_expected_one_without_a_flag_clears_the_marks() {
        let mut play = Play::new(four);
        play.to(12, 0.5);
        // As if the bar's count ended here without the flag.
        let place = Place {
            beat: 1,
            count: 4,
            metre: Some(4),
            w: 1.0,
            known: true,
            last: false,
        };
        assert_eq!(play.marks().len(), 1);
        let mut facts = music(false);
        play.figure.land(landed(AXIS), &facts, Some(place), 1.0);
        assert!(play.figure.marks.is_empty());
        assert!(!has(&play.drawn(), scene().mark));
        facts = music(false);
        let next = Place { beat: 2, ..place };
        play.figure.land(landed(32.0), &facts, Some(next), 1.0);
        assert!(play.figure.marks.is_empty(), "until the next flagged one");
    }

    fn landed(x: f32) -> Landing {
        Landing {
            x,
            age: 0.0,
            touched: true,
        }
    }

    fn music(downbeat: bool) -> Facts {
        Facts {
            source: Source::Server,
            confidence: 1.0,
            downbeats: true,
            beats: [
                Some(Beat {
                    id: 99,
                    age: 0.0,
                    strength: 1.0,
                    downbeat,
                }),
                None,
                None,
            ],
            next: None,
            onsets: [None; 3],
            levels: [0.0; BANDS],
            f_peak: FPeak {
                hz: 0.0,
                amplitude: 0.0,
            },
            loudness: 0.0,
            gate: true,
            energy: 0.5,
        }
    }

    #[test]
    fn the_bar_tips_to_the_side_of_the_beat_and_dips_on_the_one() {
        let mut play = Play::new(four);
        let one = play.to(16, 0.0).most();
        assert_eq!(one.0, 0.0);
        assert!(one.1 > 0.5 * ONE_DIP * 0.5, "{one:?}");
        let left = play.to(17, 0.0).most();
        let right = play.to(18, 0.0).most();
        assert!(left.0 < -1.0 && right.0 > 1.0, "{left:?} {right:?}");
        assert_eq!((left.1, right.1), (0.0, 0.0));
        assert!(play.figure.tee().0.abs() < 0.2, "settled after 400 ms");
    }

    #[test]
    fn subtle_is_half_and_quiet_music_moves_nothing() {
        let most = |gain: f32, gate: bool, strength: f32| {
            let mut play = Play::new(four);
            (play.gain, play.gate, play.strength) = (gain, gate, strength);
            play.kicks = true;
            let tilt = play.to(18, 0.0).most();
            (tilt.0, tilt.1)
        };
        let lively = most(1.0, true, 0.5);
        let subtle = most(0.5, true, 0.5);
        assert!(
            (subtle.0 * 2.0 - lively.0).abs() < 1e-3,
            "{subtle:?} {lively:?}"
        );
        assert!((subtle.1 * 2.0 - lively.1).abs() < 1e-3);
        assert!(lively.1 > 1.0, "the kick: {lively:?}");
        assert_eq!(most(1.0, false, 0.5), (0.0, 0.0));
        assert!(
            most(1.0, true, 1.0).0 > lively.0,
            "a hard beat tips it more"
        );
    }

    #[test]
    fn off_is_the_rest_pose() {
        let mut play = Play::new(four);
        (play.gain, play.kicks) = (0.0, true);
        play.to(12, 0.06);
        let rest = settled(Pose::Rest);
        assert_eq!(play.drawn().vertices(), drawn(&rest).vertices());
        // Switched on, it conducts again.
        play.gain = 1.0;
        play.to(20, 0.3);
        assert!(play.figure.hand.conducting());
        assert_eq!(play.figure.rest, 0.0);
    }

    #[test]
    fn the_stem_answers_kicks_before_the_lock() {
        let mut play = Play::new(|_| false);
        (play.beats, play.kicks) = (false, true);
        let most = play.to(4, 0.0).most();
        assert_eq!(most.0, 0.0, "only the stem");
        assert!(most.1 > 0.8 * KICK_DIP, "{most:?}");
        assert!(!play.figure.hand.conducting());
    }

    #[test]
    fn the_landed_hand_is_pressed_flat_on_the_plane() {
        let mut play = Play::new(four);
        play.to(16, 0.0);
        assert!(play.figure.hit.is_some_and(|hit| hit.age < 0.011));
        play.figure.hit = play.figure.hit.map(|hit| Hit { age: 0.0, ..hit });
        let at = play.figure.hand.at();
        let batch = play.drawn();
        let seen = |x: f32, y: f32| on_top(&batch, (at.0 + x, at.1 + y));
        let (wide, flat) = (RADIUS * 1.3, RADIUS * 0.7);
        let middle = RADIUS - flat;
        let known = Some(solid(scene().known));
        assert_eq!(seen(wide - 0.3, middle), known);
        assert_ne!(seen(wide + 0.3, middle), known);
        assert!((at.1 - ICTUS).abs() < 3.0);
    }

    #[test]
    fn a_beat_met_in_the_air_neither_presses_nor_lights_the_hand() {
        let head = |touched: bool, age: f32| {
            let mut play = Play::new(|_| false);
            play.to(6, 0.3);
            let landing = Landing {
                touched,
                age,
                ..landed(AXIS)
            };
            play.figure.land(landing, &music(false), None, 1.0);
            let mut head = Batch::default();
            play.figure.head(&mut head, FIELD, own(&scene()));
            head.vertices().to_vec()
        };
        assert!(head(false, 0.0) == head(false, 1.0));
        assert!(head(true, 0.0) != head(false, 0.0));
    }

    #[test]
    fn a_landing_lights_the_hand_for_a_moment() {
        let mut play = Play::new(|_| false);
        play.to(6, 0.06);
        let plain = scene().hand(0.5);
        let light = scene().landed(plain, LIGHT + LIGHT_HARD * 0.5);
        assert_ne!(light, plain);
        let seen = |play: &Play| on_top(&play.drawn(), play.figure.hand.at());
        assert_eq!(seen(&play), Some(solid(light)));
        play.to(6, 0.14);
        assert_eq!(seen(&play), Some(solid(plain)));
    }

    #[test]
    fn the_waiting_hand_swells_with_the_loudness() {
        let mut play = Play::new(four);
        (play.beats, play.loudness) = (false, 1.0);
        // The first step only takes the time.
        (0..5).for_each(|_| {
            play.step();
        });
        let eased = BREATH * (1.0 - (-0.8_f32).exp());
        assert!((play.figure.breath - eased).abs() < 1e-3);
        (0..95).for_each(|_| {
            play.step();
        });
        let radius = play.figure.radius(FIELD) / FIELD.unit;
        assert!((radius - RADIUS * (1.0 + BREATH)).abs() < 1e-3, "{radius}");
        let mut play = Play::new(four);
        play.loudness = 1.0;
        play.to(4, 0.0);
        let radius = play.figure.radius(FIELD) / FIELD.unit;
        assert!((radius - RADIUS).abs() < 1e-3, "{radius}");
    }

    #[test]
    fn the_ribbon_keeps_the_colour_of_a_known_fall() {
        let mut play = Play::new(four);
        play.to(16, 0.16);
        let mut ribbon = Batch::default();
        play.figure.ribbon(&mut ribbon, FIELD, own(&scene()));
        let trail: Vec<_> = play.figure.hand.trail().collect();
        let fall = trail.iter().find(|s| s.age > 0.3).expect("the fall");
        assert!(fall.known);
        assert_eq!(on_top(&ribbon, fall.at), Some(solid(scene().known)));
        let plain = scene().hand(0.5);
        assert_eq!(on_top(&ribbon, trail[0].at), Some(solid(plain)));
    }

    /// The shapes of a batch, two triangles each: centre, axis times half its length, shape.
    type Shape = ((f32, f32), (f32, f32), [f32; 3]);
    fn shapes(batch: &Batch) -> Vec<Shape> {
        let quads = batch.vertices().as_chunks::<6>().0;
        quads
            .iter()
            .map(|quad| {
                let [a, b, .., d] = quad;
                let centre = ((a.pos[0] + d.pos[0]) / 2.0, (a.pos[1] + d.pos[1]) / 2.0);
                let axis = (b.pos[0] - a.pos[0], b.pos[1] - a.pos[1]);
                let k = a.shape[0] / (b.local[0] - a.local[0]);
                (centre, (axis.0 * k, axis.1 * k), a.shape)
            })
            .collect()
    }

    fn is(got: (f32, f32), wanted: (f32, f32)) -> bool {
        (got.0 - wanted.0).hypot(got.1 - wanted.1) < 0.02
    }

    const A_HIT: Hit = Hit {
        age: 0.0,
        strength: 0.8,
        share: 0.9,
        side: 0.5,
        touched: true,
        one: false,
        known: false,
    };

    #[test]
    fn the_field_puts_the_figure_on_the_plane() {
        assert_eq!(PLANE, 25.0);
        assert_eq!(FIELD.at((AXIS + 10.0, 35.0)), (1000.0, 640.0));
    }

    #[test]
    fn the_tilt_of_the_rest_pose_comes_and_goes_in_its_time() {
        let mut play = Play::new(four);
        (play.pose, play.beats) = (Pose::Rest, false);
        play.step();
        assert_eq!(play.figure.tee(), (-8.0, 0.0), "the right end is higher");
        play.pose = Pose::Live;
        (0..10).for_each(|_| {
            play.step();
        });
        let half = play.figure.tee().0;
        assert!((half + 4.0).abs() < 1e-3, "half way after 0.2 s: {half}");
    }

    #[test]
    fn step_tells_each_landing_once() {
        let mut play = Play::new(four);
        let landings: Vec<Landing> = (0..400).filter_map(|_| play.step()).collect();
        // Beats sound from 2 s on, one every PERIOD, up to 8 s.
        let beats = ((8.0 - 2.0) / PERIOD) as usize + 1;
        assert_eq!(landings.len(), beats);
        assert!(landings.iter().all(|l| l.age < 0.02 + 1e-4));
        let mut resting = Play::new(four);
        resting.pose = Pose::Rest;
        assert!((0..400).all(|_| resting.step().is_none()));
    }

    #[test]
    fn a_figure_x_in_px() {
        let field = Field {
            x: 900.0,
            plane: 600.0,
            unit: 4.0,
        };
        assert_eq!(field.x(AXIS), 900.0);
        assert_eq!(field.x(AXIS + 10.0), 940.0);
        assert_eq!(field.at((AXIS - 5.0, 0.0)).0, field.x(AXIS - 5.0));
    }

    /// The dip a kick of `strength` leaves in `figure`, `age` seconds old at its next step.
    fn kicked(figure: &mut Figure, age: f32, strength: f32, pose: Pose) -> Option<f32> {
        let facts = Facts {
            beats: [None; 3],
            onsets: [Some(Heard { age, strength }), None, None],
            ..music(false)
        };
        // No time passes.
        figure.last = None;
        figure.step(Instant::now(), &facts, None, 1.0, pose);
        figure.kick.map(|kick| kick.dip)
    }

    #[test]
    fn a_kick_counts_once_and_only_in_a_live_figure() {
        let close =
            |dip: Option<f32>, to: f32| dip.is_some_and(|dip| (dip - SPRINGS * to).abs() < 1e-5);
        let mut figure = settled(Pose::Live);
        // The last beat is long over: the hand waits, so it is no beat one any more.
        figure.hit = Some(Hit { one: true, ..A_HIT });
        // 1.9 x (0.4 + 0.6 x 0.5).
        assert!(close(kicked(&mut figure, 0.2, 0.5, Pose::Live), 1.33));
        assert!(
            close(kicked(&mut figure, 0.2, 1.0, Pose::Live), 1.33),
            "heard already"
        );
        assert!(close(kicked(&mut figure, 0.1, 1.0, Pose::Live), 1.9));
        figure.heard = SAME_ONSET;
        assert!(
            close(kicked(&mut figure, 0.0, 0.5, Pose::Live), 1.9),
            "too close to be another"
        );
        let mut rest = settled(Pose::Rest);
        assert_eq!(kicked(&mut rest, 0.0, 1.0, Pose::Rest), None);
    }

    #[test]
    fn a_landing_s_side_and_mark_have_their_exact_size() {
        let mut figure = settled(Pose::Live);
        let mut land = |x: f32, strength: f32, one: bool| {
            let mut facts = music(one);
            facts.beats[0] = facts.beats[0].map(|beat| Beat { strength, ..beat });
            let place = Place {
                beat: if one { 1 } else { 2 },
                count: 4,
                metre: None,
                w: 1.0,
                known: true,
                last: false,
            };
            figure.land(landed(x), &facts, Some(place), 1.0);
            let side = figure.hit.expect("a hit").side;
            (
                side,
                figure.marks.iter().map(|m| m.radius).collect::<Vec<_>>(),
            )
        };
        assert_eq!(land(62.0, 0.8, true), (0.5, vec![3.7]));
        assert_eq!(land(50.0, 0.5, true), (0.0, vec![3.5]), "a one's least");
        // Just not on the same spot, then on it and larger.
        assert_eq!(land(51.0, 0.2, false).1, [3.5, 2.8]);
        assert_eq!(land(51.5, 0.8, false).1, [3.5, 3.7]);
        for i in 0..20 {
            land(60.0 + 2.0 * i as f32, 0.5, false);
        }
        assert_eq!(land(0.0, 0.5, false).1.len(), 16);
    }

    #[test]
    fn a_kick_swings_out() {
        let mut figure = settled(Pose::Live);
        figure.kick = Some(Kick {
            age: 0.03,
            dip: 2.0,
        });
        let (tilt, dip) = figure.tee();
        assert_eq!(tilt, 0.0);
        assert!((dip - 0.2463).abs() < 1e-3, "{dip}");
    }

    #[test]
    fn the_flash_goes_back_to_the_t_s_colour() {
        let mut figure = settled(Pose::Live);
        for (age, back) in [(0.1, 0.0), (0.17, 0.2), (0.245, 0.5), (0.4, 1.0)] {
            figure.hit = Some(Hit {
                age,
                known: true,
                ..A_HIT
            });
            let wanted = mix(scene().known, scene().t, back);
            assert_eq!(figure.bar_colour(&scene()), wanted, "{age}");
        }
    }

    #[test]
    fn the_t_and_its_marks_stand_where_the_springs_put_them() {
        let mut figure = settled(Pose::Live);
        figure.hit = Some(Hit { one: true, ..A_HIT });
        figure.marks.push(Mark {
            x: 74.0,
            radius: 3.5,
            age: 0.05,
        });
        // (4 + 3.4 x 0.8) x (0.4 + 0.6 x 0.8) x 0.9 x 0.5 and 0.9 x 2 x 0.8, each by the gain.
        let (tilt, dip) = (SPRINGS * 2.661_12, SPRINGS * 1.44);
        let (sin, cos) = tilt.to_radians().sin_cos();
        let got = shapes(&drawn(&figure));
        let (stem, down, _) = got[0];
        assert!(down.0.abs() < 0.01, "it stands straight");
        let ends = (32.0 + dip + 3.5, 86.0);
        let middle = FIELD.at((AXIS, (ends.0 + ends.1) / 2.0));
        assert!(is(stem, middle), "{stem:?}");
        let (bar, axis, [half, stroke, _]) = got[1];
        assert!(is(bar, FIELD.at((AXIS, 32.0 + dip))), "{bar:?}");
        assert!((half - 37.0 * 4.0).abs() < 0.01 && stroke == 7.0 * 4.0);
        assert!(is(axis, (half * cos, half * sin)), "{axis:?}");
        // Half grown.
        let (mark, _, [radius, ..]) = got[2];
        let on_bar = (AXIS + 24.0 * cos, 32.0 + dip + 24.0 * sin);
        assert!(is(mark, FIELD.at(on_bar)), "{mark:?}");
        assert!((radius - 1.75 * 4.0).abs() < 0.01, "{radius}");
    }

    #[test]
    fn the_ribbon_s_discs_are_strung_without_gaps_and_without_waste() {
        let disc = |x: f32, y: f32, radius: f32| Disc {
            at: (x, y),
            radius,
            colour: tint(NEON, 1.0).into(),
        };
        let strung = |discs: &[Disc]| {
            let mut put = Vec::new();
            super::strung(discs.iter().copied(), |disc| put.push(disc));
            put
        };
        let first = disc(10.0, 20.0, 4.0);
        assert_eq!(strung(&[first]), [first]);
        // Five pixels on and three larger: in three steps.
        let got = strung(&[first, disc(13.0, 24.0, 7.0)]);
        let wanted = [
            first,
            disc(11.0, 21.3333, 5.0),
            disc(12.0, 22.6667, 6.0),
            disc(13.0, 24.0, 7.0),
        ];
        assert_eq!(got.len(), 4);
        for (a, b) in got.iter().zip(wanted) {
            assert!(
                is(a.at, b.at) && (a.radius - b.radius).abs() < 1e-3,
                "{a:?}"
            );
        }
        // Near and hardly larger: left out, and the next is measured from the last one put.
        let (near, next) = (disc(11.5, 20.0, 4.1), disc(12.0, 20.0, 4.2));
        assert_eq!(strung(&[first, near]), [first]);
        assert_eq!(strung(&[first, near, next]), [first, next]);
        // On the spot, but larger by the whole step.
        let (none, grown) = (disc(0.0, 0.0, 0.0), disc(0.0, 0.0, RADIUS_EVERY));
        assert_eq!(strung(&[none, grown]), [none, grown]);
    }

    #[test]
    fn the_pressed_hand_has_its_exact_shape() {
        let mut play = Play::new(|_| false);
        play.to(6, 0.3);
        play.figure.hit = Some(Hit { age: 0.02, ..A_HIT });
        let mut head = Batch::default();
        play.figure.head(&mut head, FIELD, own(&scene()));
        // 0.15 x 0.9 x 1.3 x (1 - 0.02 / 0.08).
        let flat = 0.131_625;
        let (x, y) = FIELD.at(play.figure.hand.at());
        let corners: [(f32, f32); CORNERS] = std::array::from_fn(|i| {
            let (sin, cos) = (i as f32 / CORNERS as f32 * std::f32::consts::TAU).sin_cos();
            (
                x + 22.0 * (1.0 + flat) * cos,
                y + 22.0 * flat + 22.0 * (1.0 - flat) * sin,
            )
        });
        let mut wanted = Batch::default();
        wanted.polygon(&corners, 0.0, tint(NEON, 1.0));
        assert_eq!(head.vertices().len(), wanted.vertices().len());
        for (a, b) in head.vertices().iter().zip(wanted.vertices()) {
            assert!(
                is((a.pos[0], a.pos[1]), (b.pos[0], b.pos[1])),
                "{a:?} {b:?}"
            );
        }
        // The light is out when its time is over, not a frame later.
        let mut colour = |age: f32| {
            play.figure.hit = Some(Hit { age, ..A_HIT });
            let mut head = Batch::default();
            play.figure.head(&mut head, FIELD, own(&scene()));
            head.vertices()[0].old
        };
        let plain = solid(scene().hand(0.5));
        assert_ne!(colour(LIGHT_SECS - 0.001), plain);
        assert_eq!(colour(LIGHT_SECS), plain);
    }

    #[test]
    fn the_flying_hand_is_stretched_along_its_way() {
        let mut play = Play::new(four);
        // On the way down into the second beat, aslant and not at its fastest.
        play.to(17, -0.1);
        let ((dx, dy), speed) = play.figure.hand.speed();
        assert!(dx < -0.2 && dy > 0.2 && speed > 30.0 && speed < 150.0);
        let mut head = Batch::default();
        play.figure.head(&mut head, FIELD, own(&scene()));
        let long = 1.0 + 0.35 * speed / 170.0;
        let (centre, axis, [half, thin, _]) = shapes(&head)[0];
        assert!(is(centre, FIELD.at(play.figure.hand.at())), "{centre:?}");
        assert!((half - 22.0 * long).abs() < 0.01, "{half}");
        assert!((thin - 22.0 / long.sqrt()).abs() < 0.01, "{thin}");
        assert!(is(axis, (half * dx, half * dy)), "{axis:?}");
    }

    #[test]
    fn the_flying_head_is_no_wider_than_the_ribbon_s_root() {
        let mut play = Play::new(four);
        play.to(16, -0.04);
        let ((dx, dy), speed) = play.figure.hand.speed();
        assert!(speed > 100.0);
        let mut head = Batch::default();
        play.figure.head(&mut head, FIELD, own(&scene()));
        let at = play.figure.hand.at();
        let covers = |along: f32, across: f32| {
            let p = (
                at.0 + dx * along - dy * across,
                at.1 + dy * along + dx * across,
            );
            coverage(&head, FIELD.at(p)) > 0.5
        };
        assert!(covers(RADIUS + 0.8, 0.0), "longer than at rest");
        assert!(!covers(0.0, RADIUS), "and thinner");
    }

    #[test]
    fn the_ribbon_tapers_without_gaps() {
        let mut play = Play::new(four);
        play.to(17, 0.25);
        let batch = play.drawn();
        let span = play.figure.hand.span();
        let trail: Vec<_> = play.figure.hand.trail().collect();
        for s in trail.iter().filter(|s| s.age < 0.9 * span) {
            assert!(coverage(&batch, FIELD.at(s.at)) > 0.9, "{s:?}");
        }
        let mut ribbon = Batch::default();
        play.figure.ribbon(&mut ribbon, FIELD, own(&scene()));
        let radii: Vec<f32> = ribbon.vertices().iter().map(|v| v.shape[0]).collect();
        assert!(
            radii.windows(2).all(|r| r[0] <= r[1] + 1e-3),
            "towards the hand"
        );
        assert!(radii[0] < 0.2 * RADIUS * FIELD.unit);
        assert!(
            ribbon.vertices().len() < 6 * 500,
            "{}",
            ribbon.vertices().len()
        );
    }

    #[test]
    fn marks_keep_apart() {
        let mut play = Play::new(four);
        play.strength = 1.0;
        for i in [7, 19] {
            play.to(i, 0.3);
            let marks = &play.figure.marks;
            assert_eq!(marks.len(), 4);
            for (n, a) in marks.iter().enumerate() {
                for b in &marks[n + 1..] {
                    let gap = (a.x - b.x).abs() - a.radius - b.radius;
                    assert!(gap > 2.0, "{a:?} {b:?}");
                }
            }
        }
        assert!(play.figure.marks[0].radius >= MARK_ONE);
    }

    #[test]
    fn more_beats_on_one_spot_are_one_mark() {
        // A bar of seven in four: its extra beats land on places of the pattern, 63 and 74.
        let mut play = Play::new(|i| i == 0 || i == 4 || i == 8 || i == 15);
        play.to(14, 0.3);
        assert_eq!(play.marks().len(), 4);
    }

    #[test]
    fn it_needs_no_new_memory_after_the_first_bars() {
        let mut play = Play::new(four);
        play.to(9, 0.0);
        let room = play.figure.marks.capacity();
        play.to(30, 0.3);
        assert_eq!(play.marks().len(), 3);
        assert_eq!(play.figure.marks.capacity(), room);
    }

    #[test]
    fn two_scenes_are_drawn_at_once_each_as_if_alone() {
        let (old, new) = (scene(), two_tone());
        let mut play = Play::new(four);
        // In flight, on an ordinary beat, and on a one with its flash and marks.
        for (beat, after) in [(5, 0.4), (6, 0.02), (8, 0.02), (8, 0.2)] {
            let figure = &play.to(beat, after).figure;
            for cut in [false, true] {
                let batch = |scenes: Scenes| {
                    let mut batch = Batch::default();
                    if cut {
                        figure.cut_out(&mut batch, FIELD, scenes);
                    } else {
                        figure.draw(&mut batch, FIELD, scenes);
                    }
                    batch
                };
                let both = batch(Scenes {
                    old: &old,
                    new: &new,
                });
                let (outside, inside) = (batch((&old).into()), batch((&new).into()));
                let alone = outside.vertices().iter().zip(inside.vertices());
                assert_eq!(both.vertices().len(), outside.vertices().len());
                for (v, (outside, inside)) in both.vertices().iter().zip(alone) {
                    assert_eq!((v.old, v.new), (outside.old, inside.new));
                    assert_eq!(outside.old, outside.new, "one scene is both");
                }
            }
        }
    }

    /// A scene with none of the colours of `scene`.
    fn two_tone() -> Scene {
        derive(Some(&crate::status::Colors {
            primary: Some([40, 80, 200]),
            accent: Some([220, 160, 40]),
            ..Default::default()
        }))
    }

    #[test]
    fn the_cut_out_keeps_its_distance_around_every_shape() {
        const STEP: f32 = 4.0;
        const N: i32 = 75;
        let scene = scene();
        let [r, g, b] = scene.sky;
        let mut flying = Play::new(four);
        let mut landed = Play::new(four);
        let moments = [
            ("at rest", &Figure::new()),
            ("in flight", &flying.to(5, 0.4).figure),
            ("landed on a one", &landed.to(8, 0.02).figure),
        ];
        for (name, figure) in moments {
            let (own, mut cut) = (drawn(figure), Batch::default());
            figure.cut_out(&mut cut, FIELD, &scene);
            assert!(cut.vertices().iter().all(|v| v.old == [r, g, b, 255]));
            // Both as pictures of every fourth pixel.
            let place = |(i, j): (i32, i32)| {
                let (x, y) = (i as f32 * STEP, j as f32 * STEP);
                (FIELD.x + x, FIELD.plane + 50.0 + y)
            };
            let cells = || (-N..=N).flat_map(|i| (-N..=N).map(move |j| (i, j)));
            let picture = |batch: &Batch| -> std::collections::HashSet<(i32, i32)> {
                let on = |&c: &(i32, i32)| coverage(batch, place(c)) > 0.5;
                cells().filter(on).collect()
            };
            let (own, cut) = (picture(&own), picture(&cut));
            assert!(own.len() > 100, "{name}");
            let around = |(i, j): (i32, i32), by: f32| {
                let n = (by / STEP) as i32;
                let all = (-n..=n).flat_map(move |di| (-n..=n).map(move |dj| (di, dj)));
                all.filter(move |&(di, dj)| (di as f32).hypot(dj as f32) * STEP <= by)
                    .map(move |(di, dj)| (i + di, j + dj))
            };
            for &cell in &own {
                let clear = around(cell, CLEAR - 1.0).all(|c| cut.contains(&c));
                assert!(clear, "{name}: dots reach {:?}", place(cell));
            }
            for &cell in &cut {
                let near = around(cell, CLEAR + 1.0 + STEP).any(|c| own.contains(&c));
                assert!(near, "{name}: too wide at {:?}", place(cell));
            }
        }
    }

    /// A figure in the splash, stepped in 20 ms frames with nothing heard to `until` seconds, in the
    /// pose `pose_at` gives for each time.
    fn splashed(until: f32, pose_at: impl Fn(f32) -> Pose) -> Figure {
        let mut figure = Figure::splash();
        let base = Instant::now();
        let mut frame = 0_u32;
        loop {
            let t = frame as f32 * 0.02;
            if t > until + 1e-4 {
                return figure;
            }
            let now = base + Duration::from_secs_f32(t);
            figure.step(now, &Facts::quiet(), None, 1.0, pose_at(t));
            frame += 1;
        }
    }

    fn drawn_in(figure: &Figure, scene: &Scene) -> Batch {
        let mut batch = Batch::default();
        figure.draw(&mut batch, FIELD, scene);
        batch
    }

    #[test]
    fn the_splash_begins_as_the_logo() {
        let brand = without_track();
        assert_eq!(
            drawn_in(&Figure::splash(), &brand).vertices(),
            drawn_in(&Figure::logo(), &brand).vertices()
        );
        let first = splashed(0.0, |_| Pose::Splash);
        assert_eq!(
            drawn_in(&first, &brand).vertices(),
            drawn_in(&Figure::logo(), &brand).vertices()
        );
    }

    #[test]
    fn the_bar_stays_neon_and_flashes_brighter() {
        let brand = without_track();
        let at = |u: f32| splashed(u, |_| Pose::Splash);
        assert_eq!(at(0.5).bar_colour(&brand), NEON);
        let flash = at(splash::LANDS + FLASH_SECS / 2.0).bar_colour(&brand);
        assert!(
            (luma(flash) - luma(NEON) - FLASH_Y).abs() < 1.0,
            "{flash:?}"
        );
        let back = at(splash::LANDS + FLASH_SECS + FLASH_BACK_SECS + 0.02);
        assert_eq!(back.bar_colour(&brand), NEON);
        let batch = drawn_in(&at(1.5), &brand);
        assert_eq!(on_top(&batch, (AXIS, 80.0)), Some(solid(CREAM)));
        assert_eq!(at(0.5).bar_colour(&scene()), scene().t);
    }

    #[test]
    fn the_bar_levels_in_its_time() {
        assert_eq!(Figure::splash().tee().0, REST_TILT);
        assert!(splashed(splash::LEVELS, |_| Pose::Splash).tee().0.abs() < 1e-3);
        let landed = splashed(splash::LANDS + 0.04, |_| Pose::Splash);
        assert!(landed.tee().1.abs() > 0.1, "{:?}", landed.tee());
    }

    #[test]
    fn the_landing_presses_the_hand() {
        let wide = (AXIS + 1.2 * RADIUS, ICTUS + 0.2 * RADIUS);
        let pressed = splashed(splash::LANDS + 0.02, |_| Pose::Splash);
        assert!(on_top(&drawn_in(&pressed, &without_track()), wide).is_some());
        let round = splashed(splash::LIFTS - 0.02, |_| Pose::Splash);
        assert_eq!(on_top(&drawn_in(&round, &without_track()), wide), None);
    }

    #[test]
    fn into_an_empty_screen_the_logo_returns_from_the_landing() {
        let pose = |t: f32| {
            if t < splash::LANDS {
                Pose::Splash
            } else {
                Pose::Logo
            }
        };
        let figure = splashed(splash::LANDS + REST_SECS + 0.04, pose);
        assert!(
            (figure.tee().0 - REST_TILT).abs() < 1e-3,
            "{:?}",
            figure.tee()
        );
        assert_eq!(figure.hand.size(), 0.0);
    }

    #[test]
    fn the_splash_begins_as_the_logo_and_a_skip_levels_the_bar() {
        assert_eq!(Figure::splash().pose, Pose::Logo);
        let mut figure = Figure::splash();
        let start = Instant::now();
        let quiet = Facts::quiet();
        for ms in (0..=300).step_by(20) {
            let now = start + std::time::Duration::from_millis(ms);
            figure.step(now, &quiet, None, 1.0, Pose::Splash);
        }
        assert!(figure.rest > 0.0, "the bar still tilts");
        figure.skip();
        assert_eq!(figure.rest, 0.0);
        assert!(figure.hand.splash_at().is_none(), "the splash is over");
    }

    #[test]
    fn the_landing_flash_fades_back_in_its_own_time() {
        let mut scene = derive(None);
        (scene.bar, scene.hand_ceiling) = ([60, 50, 70], 200.0);
        let mut figure = Figure::new();
        figure.flash = Some(FLASH_SECS + FLASH_BACK_SECS / 2.0);
        let bar = luma(scene.bar);
        let lit = luma(figure.bar_colour(&scene));
        assert!(
            bar + 3.0 * FLASH_Y < scene.hand_ceiling,
            "no ceiling in the way"
        );
        assert!((lit - (bar + FLASH_Y / 2.0)).abs() < 1.0, "{bar} {lit}");
    }

    #[test]
    fn after_the_flash_a_known_hit_colours_the_bar_again() {
        let scene = derive(None);
        let mut figure = Figure::new();
        figure.flash = Some(2.0);
        figure.hit = Some(Hit {
            age: 0.0,
            strength: 1.0,
            share: 1.0,
            side: 0.0,
            touched: true,
            one: true,
            known: true,
        });
        assert_ne!(scene.known, scene.bar);
        assert_eq!(figure.bar_colour(&scene), scene.known);
    }
}
