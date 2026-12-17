//! The track change: when the old cover and title sink, the new ones rise, the sky's dots shrink
//! and grow and the circle of the new colours runs. Pure, with a clock of its own.
//!
//! What belongs to a title is decided in `screen`, and arrives here as a [`Target`]. Every step
//! compares the stage with it, so each order of title, artwork and palette ends in the same place.

use super::colours::{without_track, Scene};
use super::hand::smooth;
use crate::screen::{Cover, View};

/// Seconds the old cover and title take into the floor, gathering speed.
pub const COVER_SINKS: f32 = 0.34;
pub const TITLE_SINKS: f32 = 0.32;
/// Seconds the new ones take out of it, slowing down, and how much later the title starts.
pub const RISES: f32 = 0.5;
pub const TITLE_LATER: f32 = 0.12;
/// Seconds the sky's dots take to shrink away, and to grow back.
pub const DOTS: f32 = 0.45;
/// Seconds and last radius of the circle of the new colours: past the farthest corner at any drift.
pub const CIRCLE: f32 = 0.5;
pub const CIRCLE_REACH: f32 = 1180.0;
/// How long before the new cover's rise the circle may start.
pub const CIRCLE_AHEAD: f32 = 0.05;
/// The texts under the plane leave this long after the new title; the new ones stand there as soon
/// as the old cover and title are down, whether the artwork has come or not.
pub const TEXTS_LEAVE: f32 = 0.05;

/// What stands where the cover goes: a picture by its id, or the sleeve of a track.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Art {
    Image(u64),
    Sleeve(u64),
}

/// What the screen asks for in this frame.
#[derive(Clone, Copy)]
pub struct Target {
    pub track: u64,
    /// `None` while the track's artwork is awaited.
    pub art: Option<Art>,
    pub scene: Scene,
}

impl Art {
    pub fn of(view: &View) -> Self {
        match view.cover {
            Cover::Image(_) => Self::Image(view.cover_id),
            Cover::Sleeve => Self::Sleeve(view.track),
        }
    }
}

impl Target {
    pub fn of(view: &View) -> Self {
        Self {
            track: view.track,
            art: (!view.awaiting).then(|| Art::of(view)),
            scene: view.scene,
        }
    }
}

/// What a splash lets through: new colours, and anything rising onto the stage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gate {
    pub colour: bool,
    pub rise: bool,
}

impl Gate {
    pub const OPEN: Self = Self {
        colour: true,
        rise: true,
    };
}

/// Which of the pictures made go on the stage now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Swap {
    pub words: bool,
    pub texts: bool,
    pub cover: bool,
    pub dots: bool,
}

/// How something stands on the plane; the numbers are seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stand {
    Up,
    /// Going down from where it was, a share of the whole way.
    Sinking {
        from: f32,
        t: f32,
    },
    Down,
    Rising {
        t: f32,
    },
}

impl Stand {
    /// How far it is sunk, 0 to 1. `sinks` is how long the whole way down takes.
    fn sunk(self, sinks: f32) -> f32 {
        match self {
            Self::Up => 0.0,
            Self::Down => 1.0,
            Self::Sinking { from, t } => from + (1.0 - from) * (t / sinks).powi(3),
            Self::Rising { t } => (1.0 - t / RISES).powi(3),
        }
    }

    fn step(&mut self, dt: f32, sinks: f32) {
        match self {
            Self::Up | Self::Down => {}
            Self::Sinking { t, .. } => {
                *t += dt;
                if *t >= sinks {
                    *self = Self::Down;
                }
            }
            Self::Rising { t } => {
                *t += dt;
                if *t >= RISES {
                    *self = Self::Up;
                }
            }
        }
    }

    /// Down from where it is; what is on its way down goes on.
    fn sink(&mut self, sinks: f32) {
        if self.stands() {
            let from = self.sunk(sinks);
            *self = Self::Sinking { from, t: 0.0 };
        }
    }

    /// Up, or on its way there.
    fn stands(self) -> bool {
        matches!(self, Self::Up | Self::Rising { .. })
    }
}

/// The texts under the plane; the numbers are seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Texts {
    Shown,
    Leaving(f32),
    Gone,
}

pub struct Change {
    /// The track of the last target; `None` while nothing stands on the stage.
    track: Option<u64>,
    /// Whose title, texts under the plane, cover and dots are on the stage.
    words: u64,
    texts_of: u64,
    art: Option<Art>,
    dots_of: Option<Art>,
    cover: Stand,
    title: Stand,
    /// How far the dots have grown, before the easing.
    dots: f32,
    texts: Texts,
    scene: Scene,
    /// The colours on their way and for how long.
    coming: Option<(Scene, f32)>,
    gate: Gate,
    /// A splash held the empty stage: a first track rises instead of standing at once, after the
    /// splash and after an empty screen alike.
    held: bool,
}

impl Change {
    /// An empty stage.
    pub fn new() -> Self {
        Self {
            track: None,
            words: 0,
            texts_of: 0,
            art: None,
            dots_of: None,
            cover: Stand::Down,
            title: Stand::Down,
            dots: 0.0,
            texts: Texts::Gone,
            scene: without_track(),
            coming: None,
            gate: Gate::OPEN,
            held: false,
        }
    }

    /// What may happen from this step on.
    pub fn hold(&mut self, gate: Gate) {
        self.gate = gate;
        self.held |= !gate.rise;
    }

    /// On by `dt` seconds towards `target`; `made` is the track and the art of the pictures that
    /// are ready; without art they are only those of the texts under the plane.
    pub fn step(&mut self, dt: f32, target: &Target, made: Option<(u64, Option<Art>)>) -> Swap {
        let made = made.filter(|(track, _)| *track == target.track);
        let art = made.and_then(|(_, art)| art);
        let ready = art.filter(|_| target.art == art);
        if self.track.is_none() {
            if !self.held {
                return self.begin(target, made.is_some(), ready);
            }
            if !self.gate.rise {
                // Nothing stands yet; the colours may change already.
                self.advance(dt);
                if self.gate.colour && self.coming.is_none() && self.scene != target.scene {
                    self.coming = Some((target.scene, 0.0));
                }
                return Swap::default();
            }
            // Everything rises from the empty floor, as after a track change.
            self.track = Some(target.track);
        }
        let Some(track) = self.track else {
            return Swap::default();
        };
        self.advance(dt);
        if track != target.track {
            self.track = Some(target.track);
            self.title.sink(TITLE_SINKS);
            if self.art != target.art {
                self.cover.sink(COVER_SINKS);
            }
            if self.texts == Texts::Shown {
                self.texts = Texts::Leaving(0.0);
            }
        }
        let mut swap = Swap::default();
        if let Some(art) = ready {
            if self.cover == Stand::Down {
                self.cover = Stand::Rising { t: 0.0 };
                swap.cover = true;
            } else if self.cover.stands() && self.art != ready {
                // The sleeve's artwork, or a new cover without a new title: in place.
                swap.cover = true;
            }
            if swap.cover {
                self.art = Some(art);
            }
        }
        let after_cover = match self.cover {
            Stand::Up => true,
            Stand::Rising { t } => t >= TITLE_LATER,
            Stand::Sinking { .. } | Stand::Down => false,
        };
        let sinks = |stand| matches!(stand, Stand::Sinking { .. });
        let down = !sinks(self.cover) && !sinks(self.title);
        if self.texts == Texts::Gone && down && made.is_some() {
            self.texts = Texts::Shown;
            self.texts_of = target.track;
            swap.texts = true;
        }
        if self.title == Stand::Down && after_cover && art.is_some() {
            self.title = Stand::Rising { t: 0.0 };
            self.words = target.track;
            swap.words = true;
        }
        if self.dots <= 0.0 && self.cover.stands() && self.dots_of != self.art {
            self.dots_of = self.art;
            swap.dots = true;
        }
        let colour = self.gate.colour && self.may_colour(ready);
        if self.coming.is_none() && self.scene != target.scene && colour {
            self.coming = Some((target.scene, 0.0));
        }
        swap
    }

    /// The first pictures on an empty stage stand at once. While the art is awaited these are the
    /// texts under the plane; cover and title then rise.
    fn begin(&mut self, target: &Target, made: bool, ready: Option<Art>) -> Swap {
        self.scene = target.scene;
        if !made {
            return Swap::default();
        }
        let all = ready.is_some();
        let stand = if all { Stand::Up } else { Stand::Down };
        *self = Self {
            track: Some(target.track),
            words: if all { target.track } else { 0 },
            texts_of: target.track,
            art: ready,
            dots_of: ready,
            cover: stand,
            title: stand,
            dots: if all { 1.0 } else { 0.0 },
            texts: Texts::Shown,
            scene: target.scene,
            coming: None,
            gate: self.gate,
            held: false,
        };
        Swap {
            words: all,
            texts: true,
            cover: all,
            dots: all,
        }
    }

    /// What is under way goes on.
    fn advance(&mut self, dt: f32) {
        self.cover.step(dt, COVER_SINKS);
        self.title.step(dt, TITLE_SINKS);
        let own = self.cover.stands() && self.dots_of == self.art;
        let by = if own { dt } else { -dt } / DOTS;
        self.dots = (self.dots + by).clamp(0.0, 1.0);
        if let Texts::Leaving(t) = &mut self.texts {
            *t += dt;
            if *t >= TEXTS_LEAVE {
                self.texts = Texts::Gone;
            }
        }
        if let Some((scene, t)) = &mut self.coming {
            *t += dt;
            if *t >= CIRCLE {
                self.scene = *scene;
                self.coming = None;
            }
        }
    }

    /// Whether new colours may run: a cover stands, or is about to rise.
    fn may_colour(&self, ready: Option<Art>) -> bool {
        match self.cover {
            Stand::Up | Stand::Rising { .. } => true,
            Stand::Sinking { t, .. } => ready.is_some() && t >= COVER_SINKS - CIRCLE_AHEAD,
            Stand::Down => false,
        }
    }

    /// On by `dt` towards an empty stage: cover and title sink, the texts under the plane leave and
    /// the circle runs to the colours without a track.
    pub fn empty(&mut self, dt: f32) {
        if self.track.take().is_some() {
            self.title.sink(TITLE_SINKS);
            self.cover.sink(COVER_SINKS);
            if self.texts == Texts::Shown {
                self.texts = Texts::Leaving(0.0);
            }
            // The stage lets its dots go with the empty screen: whatever rises brings them anew.
            self.dots_of = None;
        }
        let empty = without_track();
        if self.gate.colour && self.coming.is_none() && self.scene != empty {
            self.coming = Some((empty, 0.0));
        }
        self.advance(dt);
    }

    /// Whether cover and title are down: an empty screen may show.
    pub fn cleared(&self) -> bool {
        self.cover == Stand::Down && self.title == Stand::Down
    }

    /// How far the cover is sunk, 0 to 1; `None` when it is not seen.
    pub fn cover(&self) -> Option<f32> {
        (self.cover != Stand::Down).then(|| self.cover.sunk(COVER_SINKS))
    }

    /// The same for the title.
    pub fn title(&self) -> Option<f32> {
        (self.title != Stand::Down).then(|| self.title.sunk(TITLE_SINKS))
    }

    /// The share of the dots' radii, 0 to 1.
    pub fn dots(&self) -> f32 {
        smooth(self.dots)
    }

    /// Whether the texts under the plane show.
    pub fn texts(&self) -> bool {
        self.texts != Texts::Gone
    }

    /// The colours outside and inside the circle; the same without one.
    pub fn scenes(&self) -> (&Scene, &Scene) {
        let new = self.coming.as_ref().map_or(&self.scene, |(new, _)| new);
        (&self.scene, new)
    }

    /// The circle's radius in px; 0 without one.
    pub fn radius(&self) -> f32 {
        self.coming
            .map_or(0.0, |(_, t)| CIRCLE_REACH * (t / CIRCLE).min(1.0))
    }

    /// Whether the texts under the plane are no longer the track's.
    pub fn outdated(&self) -> bool {
        self.track != Some(self.texts_of)
    }

    /// Whether the words and the cover of `target` stand on the stage, or are on their way up.
    pub fn shows(&self, target: &Target) -> bool {
        self.track == Some(target.track)
            && self.words == target.track
            && self.title.stands()
            && self.cover.stands()
            && target.art.is_some()
            && self.art == target.art
    }

    /// Whether the change has come to its end.
    pub fn settled(&self) -> bool {
        self.cover == Stand::Up
            && self.title == Stand::Up
            && self.dots >= 1.0
            && self.dots_of == self.art
            && self.texts == Texts::Shown
            && self.coming.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::Event;
    use crate::pixels::Rgba;
    use crate::plane::colours::derive;
    use crate::plane::splash;
    use crate::screen::{Screen, ART_HOLD};
    use crate::status::{Colors, State, Status};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    const FRAME: u64 = 20;
    const FRAME_S: f32 = FRAME as f32 / 1000.0;
    /// How long the worker takes for the pictures.
    const WORK: u64 = 100;

    const GREEN: Option<[u8; 3]> = Some([10, 160, 90]);
    const WINE: Option<[u8; 3]> = Some([190, 40, 80]);
    const BLUE: Option<[u8; 3]> = Some([40, 80, 200]);

    fn palette(primary: Option<[u8; 3]>) -> Option<Colors> {
        Some(Colors {
            primary,
            ..Colors::default()
        })
    }

    fn scene(primary: Option<[u8; 3]>) -> Scene {
        derive(palette(primary).as_ref())
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Seen {
        Title,
        Cover,
        Dots,
        Circle,
    }

    /// A screen with a worker and a stage, at 50 frames a second. It plays "One" with a green cover
    /// from the start; the log begins after that.
    struct Rig {
        screen: Screen,
        status: Status,
        change: Change,
        base: Instant,
        ms: u64,
        work: u64,
        asked: Option<(u64, (u64, Option<Art>))>,
        made: Option<(u64, Option<Art>)>,
        log: Vec<(u64, Seen)>,
        /// Sink of cover and title (1 when not seen) and the dots, frame by frame.
        stood: Vec<[f32; 3]>,
    }

    impl Rig {
        fn new() -> Self {
            let base = Instant::now();
            let mut rig = Self {
                screen: Screen::starting(base),
                status: Status {
                    state: State::Playing,
                    title: Some("One".to_owned()),
                    artwork_revision: 1,
                    color: palette(GREEN),
                    ..Status::default()
                },
                change: Change::new(),
                base,
                ms: 0,
                work: WORK,
                asked: None,
                made: None,
                log: Vec::new(),
                stood: Vec::new(),
            };
            rig.screen.apply(Event::Online, base);
            rig.say();
            rig.art(1);
            rig.run(10_000);
            assert!(rig.change.settled());
            rig.log.clear();
            rig.stood.clear();
            rig.ms = 10_000;
            rig
        }

        fn now(&self) -> Instant {
            self.base + Duration::from_millis(self.ms)
        }

        fn say(&mut self) {
            let event = Event::Status(Box::new(self.status.clone()));
            self.screen.apply(event, self.now());
        }

        fn title(&mut self, title: &str) {
            self.status.title = Some(title.to_owned());
            self.say();
        }

        fn colours(&mut self, colours: Option<Colors>) {
            self.status.color = colours;
            self.say();
        }

        /// The artwork of `revision`, a picture of its own.
        fn art(&mut self, revision: u64) {
            self.status.artwork_revision = revision;
            self.say();
            let image = Rgba {
                width: 1,
                height: 1,
                data: vec![revision as u8; 4],
            };
            let event = Event::Artwork {
                revision,
                image: Some(vec![revision as u8]),
                decoded: Some(Arc::new(image)),
            };
            self.screen.apply(event, self.now());
        }

        fn target(&self) -> Target {
            Target::of(&self.screen.view(self.now()))
        }

        fn frame(&mut self, ms: u64) {
            self.ms += ms;
            let target = self.target();
            let wanted = (target.track, target.art);
            let on_stage = match target.art {
                Some(_) => self.change.art == target.art && self.change.words == target.track,
                None => self.change.texts_of == target.track,
            };
            let asked = self.asked.map(|(_, wanted)| wanted);
            if !on_stage && self.made != Some(wanted) && asked != Some(wanted) {
                self.asked = Some((self.ms + self.work, wanted));
            }
            if let Some((_, made)) = self.asked.take_if(|(due, _)| *due <= self.ms) {
                self.made = Some(made);
            }
            let before = (*self.change.scenes().0, *self.change.scenes().1);
            let begun = self.change.track.is_some();
            let swap = self.change.step(ms as f32 / 1000.0, &target, self.made);
            let (old, new) = self.change.scenes();
            let circle = old != new && before.1 != *new;
            for (happened, what) in [
                (swap.words, Seen::Title),
                (swap.cover, Seen::Cover),
                (swap.dots, Seen::Dots),
                (circle, Seen::Circle),
            ] {
                if happened {
                    self.log.push((self.ms, what));
                }
            }
            // A change of the colours is always a circle, and always begins in the old ones.
            if begun {
                assert!(*old == before.0 || *old == before.1, "{} ms", self.ms);
                assert!(*new == before.1 || circle, "{} ms", self.ms);
                assert!(!circle || self.change.radius() == 0.0);
            }
            self.stood.push([
                self.change.cover().unwrap_or(1.0),
                self.change.title().unwrap_or(1.0),
                self.change.dots(),
            ]);
        }

        fn run(&mut self, ms: u64) -> &mut Self {
            let end = self.ms + ms;
            while self.ms < end {
                self.frame(FRAME);
            }
            self
        }

        fn at(&self, what: Seen) -> Vec<u64> {
            let of = self.log.iter().filter(|(_, seen)| *seen == what);
            of.map(|(ms, _)| ms - 10_000).collect()
        }

        /// How often title, cover, dots and circle happened.
        fn counts(&self) -> [usize; 4] {
            [Seen::Title, Seen::Cover, Seen::Dots, Seen::Circle].map(|w| self.at(w).len())
        }

        /// The change is over and the stage shows what the screen says.
        fn ends_on_the_target(&self) {
            let target = self.target();
            assert!(self.change.settled(), "{:?}", self.log);
            assert_eq!(self.change.art, target.art);
            assert_eq!(self.change.dots_of, target.art);
            assert_eq!(self.change.words, target.track);
            assert_eq!(self.change.scenes(), (&target.scene, &target.scene));
        }

        /// The largest step of cover, title and dots from one frame to the next.
        fn largest_steps(&self) -> [f32; 3] {
            let mut most = [0.0_f32; 3];
            for pair in self.stood.windows(2) {
                for (most, (a, b)) in most.iter_mut().zip(pair[0].iter().zip(pair[1])) {
                    *most = most.max((a - b).abs());
                }
            }
            most
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Part {
        Title,
        Art,
        Palette,
    }

    /// The parts at their times (ms), then five quiet seconds.
    fn play(parts: &[(u64, Part)]) -> Rig {
        let mut rig = Rig::new();
        for &(at, part) in parts {
            while rig.ms - 10_000 < at {
                rig.frame(FRAME);
            }
            match part {
                Part::Title => rig.title("Two"),
                Part::Art => rig.art(2),
                Part::Palette => rig.colours(palette(WINE)),
            }
        }
        rig.run(5_000);
        rig
    }

    fn ms(seconds: f32) -> u64 {
        (seconds * 1000.0).round() as u64
    }

    #[test]
    fn every_order_has_one_outcome() {
        use Part::{Art, Palette, Title};
        let orders = [
            [Title, Art, Palette],
            [Title, Palette, Art],
            [Art, Title, Palette],
            [Art, Palette, Title],
            [Palette, Title, Art],
            [Palette, Art, Title],
        ];
        for order in orders {
            for gap in [0, 20, 300, 600] {
                let at = |part| order.iter().position(|p| *p == part).unwrap() as u64 * gap;
                let rig = play(&order.map(|part| (at(part), part)));
                let name = format!("{order:?} every {gap} ms: {:?}", rig.log);
                assert_eq!(rig.counts(), [1; 4], "{name}");
                rig.ends_on_the_target();
                assert_eq!(*rig.change.scenes().0, scene(WINE), "{name}");
                let [title, cover, dots, circle] =
                    [Seen::Title, Seen::Cover, Seen::Dots, Seen::Circle].map(|w| rig.at(w)[0]);
                // The cover rises when the old one is down and the pictures are made.
                let down = at(Title) + ms(COVER_SINKS);
                let there = at(Title).max(at(Art)) + WORK;
                let due = down.max(there);
                assert!((due..=due + 2 * FRAME).contains(&cover), "{due}: {name}");
                let later = cover + ms(TITLE_LATER);
                assert!((later..=later + FRAME).contains(&title), "{name}");
                let shrunk = cover.max(at(Title) + ms(DOTS));
                assert!((shrunk..=shrunk + 2 * FRAME).contains(&dots), "{name}");
                // The circle waits for the palette and for the rise.
                let earliest = at(Palette).max(cover.saturating_sub(ms(CIRCLE_AHEAD)));
                assert!(circle >= earliest, "{earliest}: {name}");
                assert!(circle <= at(Palette).max(cover) + FRAME, "{name}");
            }
        }
    }

    #[test]
    fn without_artwork_the_sleeve_rises_after_the_hold() {
        let rig = play(&[(0, Part::Title), (0, Part::Palette)]);
        assert_eq!(rig.counts(), [1; 4], "{:?}", rig.log);
        rig.ends_on_the_target();
        assert!(matches!(rig.change.art, Some(Art::Sleeve(_))));
        let hold = ART_HOLD.as_millis() as u64;
        let rise = rig.at(Seen::Cover)[0];
        assert!((hold..=hold + WORK + 2 * FRAME).contains(&rise), "{rise}");
    }

    #[test]
    fn without_a_palette_one_circle_runs_to_the_fallback() {
        // An all-empty object, and none at all.
        for colours in [Some(Colors::default()), None] {
            let mut rig = Rig::new();
            rig.title("Two");
            rig.colours(colours);
            rig.art(2);
            rig.run(6_000);
            assert_eq!(rig.counts(), [1; 4], "{colours:?}: {:?}", rig.log);
            rig.ends_on_the_target();
            assert_eq!(*rig.change.scenes().0, derive(None));
            let early = rig.at(Seen::Cover)[0] - ms(CIRCLE_AHEAD);
            assert!(rig.at(Seen::Circle)[0] >= early);
        }
    }

    #[test]
    fn without_a_title_cover_and_colours_change_in_place() {
        let rig = play(&[(0, Part::Art), (0, Part::Palette)]);
        assert_eq!(rig.counts(), [0, 1, 1, 1], "{:?}", rig.log);
        rig.ends_on_the_target();
        assert!(rig.stood.iter().all(|s| s[0] == 0.0 && s[1] == 0.0));
        assert!(rig.stood.iter().any(|s| s[2] < 0.1), "the dots shrink");
    }

    #[test]
    fn a_palette_alone_is_one_circle() {
        let rig = play(&[(0, Part::Palette)]);
        assert_eq!(rig.counts(), [0, 0, 0, 1], "{:?}", rig.log);
        rig.ends_on_the_target();
        assert!(rig.stood.iter().all(|s| *s == [0.0, 0.0, 1.0]));
    }

    #[test]
    fn a_title_whose_palette_stays_draws_no_circle() {
        let rig = play(&[(0, Part::Title), (100, Part::Art)]);
        assert_eq!(rig.counts(), [1, 1, 1, 0], "{:?}", rig.log);
        rig.ends_on_the_target();
    }

    /// A rig on a cover with a url.
    fn album() -> Rig {
        let mut rig = Rig::new();
        rig.status.artwork_url = Some("album".to_owned());
        rig.say();
        rig.run(1_000);
        rig.log.clear();
        rig.stood.clear();
        rig.ms = 10_000;
        rig.base = rig.now() + Duration::from_secs(1) - Duration::from_millis(10_000);
        rig
    }

    #[test]
    fn the_same_cover_moves_only_the_title() {
        let mut rig = album();
        rig.title("Two");
        rig.colours(Some(Colors::default()));
        rig.run(5_000);
        assert_eq!(rig.counts(), [1, 0, 0, 0], "{:?}", rig.log);
        rig.ends_on_the_target();
        assert!(rig.stood.iter().all(|s| s[0] == 0.0 && s[2] == 1.0));
        let (rise, down) = (rig.at(Seen::Title)[0], ms(TITLE_SINKS));
        assert!((down..=down + FRAME).contains(&rise), "no wait: {rise}");
    }

    #[test]
    fn new_colours_on_the_same_cover_run_at_once() {
        let mut rig = album();
        rig.title("Two");
        rig.run(60).colours(palette(WINE));
        rig.run(5_000);
        assert_eq!(rig.counts(), [1, 0, 0, 1], "{:?}", rig.log);
        rig.ends_on_the_target();
        assert_eq!(rig.at(Seen::Circle), [60 + FRAME]);
    }

    #[test]
    fn late_art_replaces_the_sleeve_in_place() {
        let rig = play(&[(0, Part::Title), (0, Part::Palette), (4_000, Part::Art)]);
        assert_eq!(rig.counts(), [1, 2, 2, 1], "{:?}", rig.log);
        rig.ends_on_the_target();
        let from = 4_000 / FRAME as usize;
        assert!(rig.stood[from..].iter().all(|s| s[..2] == [0.0, 0.0]));
        // The dots shrink and grow once.
        let dots: Vec<f32> = rig.stood[from..].iter().map(|s| s[2]).collect();
        let least = dots.iter().position(|d| *d == 0.0).expect("shrunk");
        assert!(dots[..least].windows(2).all(|d| d[1] <= d[0]));
        assert!(dots[least..].windows(2).all(|d| d[1] >= d[0]));
    }

    #[test]
    fn art_during_the_sleeve_s_rise_does_not_restart_it() {
        let rig = play(&[(0, Part::Title), (0, Part::Palette), (1_700, Part::Art)]);
        // The sleeve's dots had begun to grow: they shrink and grow once more.
        assert_eq!(rig.counts(), [1, 2, 2, 1], "{:?}", rig.log);
        rig.ends_on_the_target();
        let [sleeve, art] = rig.at(Seen::Cover)[..] else {
            panic!("{:?}", rig.log)
        };
        assert!(art < sleeve + ms(RISES), "while it rises: {:?}", rig.log);
        let from = (sleeve / FRAME) as usize;
        assert!(rig.stood[from..].windows(2).all(|s| s[1][0] <= s[0][0]));
    }

    #[test]
    fn a_second_title_sinks_from_where_it_stands() {
        let calm = play(&[(0, Part::Title), (0, Part::Art), (0, Part::Palette)]);
        let most = calm.largest_steps();
        for second in (0..1_200).step_by(FRAME as usize) {
            let mut rig = Rig::new();
            rig.title("Two");
            rig.art(2);
            rig.colours(palette(WINE));
            rig.run(second);
            rig.title("Three");
            rig.art(3);
            rig.colours(palette(BLUE));
            rig.run(5_000);
            rig.ends_on_the_target();
            assert_eq!(*rig.change.scenes().0, scene(BLUE));
            for (step, most) in rig.largest_steps().into_iter().zip(most) {
                assert!(step <= most + 1e-4, "{step} over {most} after {second} ms");
            }
        }
    }

    #[test]
    fn three_skips_rise_once() {
        let mut rig = Rig::new();
        for (title, art) in [("Two", 2), ("Three", 3), ("Four", 4)] {
            rig.title(title);
            rig.run(60).art(art);
            rig.run(60);
        }
        rig.run(5_000);
        assert_eq!(rig.counts(), [1, 1, 1, 0], "{:?}", rig.log);
        rig.ends_on_the_target();
    }

    #[test]
    fn late_pictures_leave_the_stage_empty() {
        let mut rig = Rig::new();
        rig.work = 2_000;
        rig.title("Two");
        rig.colours(palette(WINE));
        rig.art(2);
        rig.run(1_980);
        assert!(rig.log.is_empty(), "{:?}", rig.log);
        assert_eq!((rig.change.cover(), rig.change.title()), (None, None));
        assert!(!rig.change.texts());
        rig.run(3_000);
        assert_eq!(rig.counts(), [1; 4], "{:?}", rig.log);
        rig.ends_on_the_target();
    }

    #[test]
    fn pictures_of_a_gone_title_are_not_taken() {
        let mut rig = Rig::new();
        rig.work = 400;
        rig.title("Two");
        rig.art(2);
        rig.run(400);
        // Made in the moment the next title comes, whose art is still awaited.
        rig.title("Three");
        rig.run(1_000);
        assert!(rig.log.is_empty(), "{:?}", rig.log);
        rig.art(3);
        rig.run(3_000);
        assert_eq!(rig.counts(), [1, 1, 1, 0], "{:?}", rig.log);
        rig.ends_on_the_target();
    }

    fn target(colour: Option<[u8; 3]>) -> Target {
        Target {
            track: 1,
            art: Some(Art::Image(1)),
            scene: scene(colour),
        }
    }

    /// A stage that stands, in green.
    fn standing() -> Change {
        let mut change = Change::new();
        change.step(0.0, &target(GREEN), Some((1, Some(Art::Image(1)))));
        change
    }

    #[test]
    fn a_circle_is_never_interrupted() {
        let mut change = standing();
        change.step(FRAME_S, &target(WINE), None);
        change.step(0.2, &target(BLUE), None);
        // Red comes and goes while the first circle runs: it is skipped.
        change.step(0.1, &target(Some([200, 30, 20])), None);
        let (old, new) = change.scenes();
        assert_eq!((*old, *new), (scene(GREEN), scene(WINE)));
        assert!((change.radius() - 0.6 * CIRCLE_REACH).abs() < 0.1, "linear");
        change.step(0.2, &target(BLUE), None);
        let (old, new) = change.scenes();
        assert_eq!((*old, *new), (scene(WINE), scene(BLUE)));
        assert_eq!(change.radius(), 0.0);
    }

    #[test]
    fn the_circle_reaches_every_corner_at_any_drift() {
        use crate::draw::{HEIGHT, WIDTH};
        use crate::plane::layout::{Layout, CENTRE, DRIFT};
        for (dx, dy) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
            let layout = Layout {
                dx: dx * DRIFT.0,
                dy: dy * DRIFT.1,
            };
            for (x, y) in [(0, 0), (WIDTH, 0), (0, HEIGHT), (WIDTH, HEIGHT)] {
                let far = (x as f32 - layout.x(CENTRE)).hypot(y as f32 - layout.plane());
                assert!(far < CIRCLE_REACH, "{far}");
            }
        }
    }

    #[test]
    fn sink_and_rise_take_their_times() {
        let mut change = standing();
        let next = Target {
            track: 2,
            art: Some(Art::Image(2)),
            ..target(GREEN)
        };
        change.step(FRAME_S, &next, None);
        assert_eq!((change.cover(), change.title()), (Some(0.0), Some(0.0)));
        change.step(COVER_SINKS / 2.0, &next, None);
        let near = |a: Option<f32>, b: f32| (a.expect("seen") - b).abs() < 1e-3;
        assert!(near(change.cover(), 0.125), "cubic, slow at first");
        assert!(near(change.title(), (0.17_f32 / 0.32).powi(3)));
        assert!(!change.texts(), "gone after 50 ms");
        change.step(COVER_SINKS / 2.0, &next, None);
        assert_eq!((change.cover(), change.title()), (None, None));
        assert!(!change.texts(), "their pictures are not made");
        let made = Some((2, Some(Art::Image(2))));
        assert!(change.step(0.2, &next, made).cover);
        assert_eq!(change.cover(), Some(1.0));
        assert_eq!(change.dots(), 0.0);
        change.step(RISES / 2.0, &next, made);
        assert!(near(change.cover(), 0.125), "fast at first");
        assert!((change.dots() - smooth(RISES / 2.0 / DOTS)).abs() < 1e-3);
        change.step(0.06, &next, made);
        change.step(RISES / 2.0, &next, made);
        assert_eq!(change.cover(), Some(0.0));
        assert!(!change.settled(), "the title comes later");
        change.step(RISES, &next, made);
        assert!(change.settled());
    }

    #[test]
    fn a_track_shows_once_its_title_and_cover_rise() {
        let mut change = standing();
        let old = target(GREEN);
        assert!(change.shows(&old));
        let new = Target {
            track: old.track + 1,
            ..old
        };
        let made = Some((new.track, new.art));
        // The same cover: only the title goes down and comes back.
        change.step(0.0, &new, made);
        assert!(!change.shows(&new) && !change.shows(&old));
        change.step(TITLE_SINKS + 0.01, &new, made);
        assert!(change.shows(&new));
        let other = Target {
            art: Some(Art::Image(99)),
            ..new
        };
        let awaited = Target { art: None, ..new };
        assert!(!change.shows(&other) && !change.shows(&awaited));
    }

    #[test]
    fn the_texts_come_when_the_old_ones_are_down_without_the_art() {
        let mut change = standing();
        let next = Target {
            track: 2,
            art: None,
            ..target(GREEN)
        };
        let made = Some((2, None));
        assert!(change.texts_of == 1 && !change.outdated());
        change.step(0.0, &next, made);
        assert!(
            change.texts() && change.outdated(),
            "the old ones for a moment"
        );
        change.step(TEXTS_LEAVE - 0.01, &next, made);
        assert!(change.texts());
        change.step(0.011, &next, made);
        assert!(!change.texts());
        // The title is down first, the cover 20 ms later.
        let swap = change.step(TITLE_SINKS - TEXTS_LEAVE, &next, made);
        assert_eq!(change.title(), None);
        assert!(change.cover().is_some() && !swap.texts && !change.texts());
        let swap = change.step(COVER_SINKS - TITLE_SINKS + 0.001, &next, made);
        assert!(swap.texts && change.texts() && change.texts_of == 2);
        assert!(!change.outdated() && !swap.words && !swap.cover);
        assert_eq!((change.cover(), change.title()), (None, None));
        // They stay as the art comes, and come once.
        let next = Target {
            art: Some(Art::Image(2)),
            ..next
        };
        let swap = change.step(1.0, &next, Some((2, next.art)));
        assert!(swap.cover && !swap.texts && change.texts());
    }

    #[test]
    fn the_circle_starts_just_before_the_cover_rises() {
        let mut change = standing();
        let next = Target {
            track: 2,
            art: Some(Art::Image(2)),
            ..target(WINE)
        };
        let made = Some((2, next.art));
        change.step(0.0, &next, made);
        change.step(COVER_SINKS - CIRCLE_AHEAD - 0.01, &next, made);
        assert_eq!(change.scenes(), (&scene(GREEN), &scene(GREEN)));
        change.step(0.02, &next, made);
        assert_eq!(change.scenes(), (&scene(GREEN), &scene(WINE)));
        assert!(change.cover().is_some(), "the old one still sinks");
    }

    #[test]
    fn under_the_same_cover_the_texts_wait_for_the_old_title_only() {
        let mut change = standing();
        let next = Target {
            track: 2,
            ..target(GREEN)
        };
        let made = Some((2, next.art));
        change.step(0.0, &next, made);
        change.step(TITLE_SINKS - 0.01, &next, made);
        assert!(!change.texts());
        assert!(change.step(0.02, &next, made).texts && change.texts());
    }

    #[test]
    fn texts_whose_title_is_gone_leave_again() {
        let mut change = standing();
        let next = |track| Target {
            track,
            art: None,
            ..target(GREEN)
        };
        change.step(0.0, &next(2), Some((2, None)));
        change.step(0.5, &next(2), Some((2, None)));
        assert!(change.texts());
        // Not made yet: the second title's are gone, the third's wait for their pictures.
        change.step(0.0, &next(3), Some((2, None)));
        assert!(change.texts() && change.outdated());
        change.step(0.1, &next(3), Some((2, None)));
        assert!(!change.texts());
        assert!(change.step(0.1, &next(3), Some((3, None))).texts);
    }

    #[test]
    fn it_settles_when_the_link_is_lost() {
        let mut rig = Rig::new();
        rig.title("Two");
        rig.run(100);
        let now = rig.now();
        rig.screen.apply(Event::Offline, now);
        rig.run(4_000);
        rig.ends_on_the_target();
    }

    #[test]
    fn the_first_track_stands_at_once_and_an_empty_screen_ends_it() {
        let mut change = Change::new();
        assert_eq!(change.step(0.02, &target(GREEN), None), Swap::default());
        assert_eq!((change.cover(), change.title()), (None, None));
        assert_eq!(*change.scenes().0, scene(GREEN), "in its colours already");
        let swap = change.step(0.02, &target(GREEN), Some((1, Some(Art::Image(1)))));
        assert!(swap.words && swap.cover && swap.dots && change.settled());
        to_empty(&mut change, 2.0);
        assert_eq!((change.cover(), change.title()), (None, None));
        let swap = change.step(0.02, &target(WINE), Some((1, Some(Art::Image(1)))));
        assert!(
            swap.cover && change.settled(),
            "without a splash a track stands at once"
        );
        assert_eq!(change.scenes(), (&scene(WINE), &scene(WINE)), "no circle");
    }

    #[test]
    fn on_an_empty_stage_the_texts_do_not_wait_for_the_art() {
        let mut change = Change::new();
        let awaited = Target {
            art: None,
            ..target(GREEN)
        };
        let swap = change.step(0.02, &awaited, Some((1, None)));
        assert!(swap.texts && !swap.words && !swap.cover && !swap.dots);
        assert!(change.texts() && !change.outdated());
        assert_eq!((change.cover(), change.title()), (None, None));
        // The cover and the title rise as after any other title.
        let swap = change.step(0.02, &target(WINE), Some((1, Some(Art::Image(1)))));
        assert!(swap.cover && !swap.texts);
        assert_eq!(change.cover(), Some(1.0));
        assert_eq!(change.scenes(), (&scene(GREEN), &scene(WINE)));
        for _ in 0..100 {
            change.step(0.02, &target(WINE), Some((1, Some(Art::Image(1)))));
        }
        assert!(change.settled());
    }

    #[test]
    fn a_long_frame_ends_every_movement() {
        let mut rig = Rig::new();
        rig.title("Two");
        rig.art(2);
        rig.colours(palette(WINE));
        for _ in 0..6 {
            rig.frame(2_000);
        }
        assert_eq!(rig.counts(), [1; 4], "{:?}", rig.log);
        rig.ends_on_the_target();
    }

    /// The gate of a splash at `t` seconds: no colours before the landing, nothing up before its
    /// end.
    fn splash_gate(t: f32) -> Gate {
        Gate {
            colour: t >= splash::LANDS,
            rise: t >= splash::ENDS,
        }
    }

    #[test]
    fn a_track_during_the_splash_rises_when_it_ends() {
        let mut change = Change::new();
        let made = Some((1, Some(Art::Image(1))));
        let (mut circle, mut cover, mut title) = (None, None, None);
        for frame in 1..200 {
            let t = frame as f32 * FRAME_S;
            change.hold(splash_gate(t));
            let swap = change.step(FRAME_S, &target(GREEN), made);
            if t < splash::ENDS {
                assert_eq!((change.cover(), change.title()), (None, None), "{t}");
                assert!(!change.texts() && swap == Swap::default(), "{t}");
            }
            if t < splash::LANDS {
                assert_eq!(change.radius(), 0.0, "{t}");
                assert_eq!(change.scenes(), (&without_track(), &without_track()), "{t}");
            }
            if circle.is_none() && *change.scenes().1 == scene(GREEN) {
                circle = Some(t);
                assert_eq!(*change.scenes().0, without_track());
            }
            if cover.is_none() && change.cover().is_some() {
                cover = Some(t);
                assert!(change.texts(), "the texts come with the cover");
            }
            if title.is_none() && change.title().is_some() {
                title = Some(t);
            }
        }
        let first = |at: f32| {
            let frames = (1..).map(|frame| frame as f32 * FRAME_S);
            frames.into_iter().find(|t| *t >= at).unwrap_or(at)
        };
        assert!(
            near(circle.expect("a circle"), first(splash::LANDS)),
            "{circle:?}"
        );
        assert!(
            near(cover.expect("a cover"), first(splash::ENDS)),
            "{cover:?}"
        );
        let later = title.expect("a title") - cover.expect("a cover");
        assert!((later - TITLE_LATER).abs() <= FRAME_S + 1e-3, "{later}");
        assert!(change.settled());
        assert_eq!(change.scenes(), (&scene(GREEN), &scene(GREEN)));
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn a_palette_after_the_landing_runs_its_circle_at_once() {
        let mut change = Change::new();
        let made = Some((1, Some(Art::Image(1))));
        let plain = Target {
            scene: without_track(),
            ..target(GREEN)
        };
        let mut t = 0.0;
        for frame in 1..70 {
            t = frame as f32 * FRAME_S;
            change.hold(splash_gate(t));
            change.step(FRAME_S, &plain, made);
            assert_eq!(change.radius(), 0.0);
        }
        change.hold(splash_gate(t + FRAME_S));
        change.step(FRAME_S, &target(GREEN), made);
        assert_eq!(*change.scenes().1, scene(GREEN));
    }

    /// `change` on its way to an empty stage for `seconds`, frame by frame.
    fn to_empty(change: &mut Change, seconds: f32) {
        for _ in 0..(seconds / FRAME_S).round() as u32 {
            change.empty(FRAME_S);
        }
    }

    /// A stage that stands in green after a splash.
    fn standing_after_a_splash() -> Change {
        let mut change = Change::new();
        change.hold(splash_gate(0.0));
        change.hold(Gate::OPEN);
        let made = Some((1, Some(Art::Image(1))));
        for _ in 0..100 {
            change.step(FRAME_S, &target(GREEN), made);
        }
        assert!(change.settled());
        change
    }

    #[test]
    fn to_an_empty_stage_cover_and_title_sink_and_the_brand_circle_runs() {
        let mut change = standing_after_a_splash();
        change.empty(FRAME_S);
        assert_eq!(
            *change.scenes().1,
            without_track(),
            "the circle starts at once"
        );
        assert!(change.radius() > 0.0 && !change.cleared());
        let mut frames = 1;
        while !change.cleared() {
            change.empty(FRAME_S);
            frames += 1;
            let t = frames as f32 * FRAME_S;
            if t > TEXTS_LEAVE + FRAME_S {
                assert!(!change.texts(), "{t}");
            }
            assert!(t <= COVER_SINKS + 1.5 * FRAME_S, "{t}");
        }
        assert!(frames as f32 * FRAME_S >= COVER_SINKS - 1e-3);
        to_empty(&mut change, 1.0);
        assert_eq!(change.scenes(), (&without_track(), &without_track()));
        assert_eq!(
            (change.cover(), change.title(), change.dots()),
            (None, None, 0.0)
        );
    }

    #[test]
    fn after_an_empty_stage_a_track_rises_on_a_splash_stage() {
        let mut change = standing_after_a_splash();
        to_empty(&mut change, 2.0);
        let made = Some((2, Some(Art::Image(2))));
        let next = Target {
            track: 2,
            art: Some(Art::Image(2)),
            scene: scene(WINE),
        };
        let swap = change.step(FRAME_S, &next, made);
        assert!(swap.cover && swap.texts && !swap.words, "{swap:?}");
        assert!(change.cover().is_some_and(|sunk| sunk > 0.9), "it rises");
        assert_eq!(*change.scenes().1, scene(WINE), "with the circle");
        let mut title = None;
        for frame in 2..100 {
            if change.step(FRAME_S, &next, made).words {
                title = Some(frame as f32 * FRAME_S);
            }
        }
        let title = title.expect("the title rises");
        assert!((title - TITLE_LATER).abs() <= 2.0 * FRAME_S, "{title}");
        assert!(change.settled());
    }

    #[test]
    fn the_same_cover_after_an_empty_stage_brings_its_dots_again() {
        let mut change = standing_after_a_splash();
        to_empty(&mut change, 2.0);
        let made = Some((1, Some(Art::Image(1))));
        let mut dots = false;
        for _ in 0..100 {
            dots |= change.step(FRAME_S, &target(GREEN), made).dots;
        }
        assert!(dots && change.settled());
    }

    #[test]
    fn a_track_back_on_the_way_turns_round() {
        let mut change = standing_after_a_splash();
        to_empty(&mut change, 0.2);
        let made = Some((1, Some(Art::Image(1))));
        let mut rose = 0;
        let mut last = change.cover();
        for _ in 0..100 {
            change.step(FRAME_S, &target(GREEN), made);
            let now = change.cover();
            if let (Some(before), Some(after)) = (last, now) {
                if after < before {
                    rose += 1;
                }
            }
            assert!(now.is_some(), "never off the stage");
            last = now;
        }
        assert!(rose > 0 && change.settled());
        assert_eq!(change.scenes(), (&scene(GREEN), &scene(GREEN)));
    }

    #[test]
    fn a_long_frame_reaches_the_empty_stage() {
        let mut change = standing_after_a_splash();
        change.empty(2.0);
        change.empty(2.0);
        assert!(change.cleared() && !change.texts());
        assert_eq!(change.scenes(), (&without_track(), &without_track()));
    }

    #[test]
    fn the_splash_into_an_empty_stage_runs_no_circle() {
        let mut change = Change::new();
        for frame in 1..120 {
            change.hold(splash_gate(frame as f32 * FRAME_S));
            change.empty(FRAME_S);
            assert_eq!(change.radius(), 0.0);
            assert!(change.cleared());
        }
    }

    #[test]
    fn an_empty_screen_during_the_splash_keeps_holding_the_stage() {
        let mut change = Change::new();
        change.hold(splash_gate(0.5));
        change.empty(0.02);
        let swap = change.step(0.02, &target(GREEN), Some((1, Some(Art::Image(1)))));
        assert_eq!(
            swap,
            Swap::default(),
            "nothing stands before the splash ends"
        );
        assert_eq!((change.cover(), change.title()), (None, None));
    }
}
