//! The stage of a track: what its elements need made ahead (the cover and the lines of text, on
//! the worker), their textures on screen and those waiting for their moment in the track change,
//! the figure and the knowledge line, and the frame in the order of the design: sky with its
//! cut-outs, ridge, title, floor with what moves on it, cover (behind title and floor while the
//! stage sinks it), texts, figure.

use std::time::Instant;

use super::change::{Art, Change, Gate, Target, DOTS, TEXTS_LEAVE};
use super::colours::{self, without_track, Scene, Scenes};
use super::controls::{self, Seek};
use super::cover::{Groove, Moves};
use super::cutout::{self, CutOut};
use super::dim::{Dim, Light};
use super::empty;
use super::empty_draw::{self, EmptyScreen, SplashFrame};
use super::figure::{Figure, Pose};
use super::floor::Kicks;
use super::hand::{smooth, Landing};
use super::knowledge::Knowledge;
use super::layout::{away, Layout, CENTRE, PLANE};
use super::legend::{self, Seen, Visit};
use super::legend_draw::Legends;
use super::mist::{Burst, Mist};
use super::sky::{Side, Sky, Zones};
use super::splash::Splash;
use super::texts::Mark;
use super::title::{self, Fitted};
use super::wave::Swell;
use super::{cover, floor, ridge, texts};
use crate::art;
use crate::bar::Place;
use crate::batch::{Batch, Circle, Ink};
use crate::colours::{CREAM, DANGER, INK};
use crate::draw::{tint, Rect, Renderer, Texture, HEIGHT, WIDTH};
use crate::label::Label;
use crate::layers::Layer;
use crate::music::{Facts, Source};
use crate::palette::{luma, mix, scale, set_luma};
use crate::pixels::Rgba;
use crate::react::BANDS;
use crate::screen::{Cover, Empty, Mode, View};
use crate::sheet::SLIDE;
use crate::text::{Face, Fonts};
use crate::wrap;

/// An empty screen and what is known for its words.
#[derive(Clone, Debug, PartialEq)]
pub struct Idle {
    pub kind: Empty,
    pub server: String,
    pub player: String,
}

/// The empty screen `view` shows; `None` with a track.
fn idle(view: &View) -> Option<Idle> {
    match view.mode {
        Mode::Brand(kind) => Some(Idle {
            kind,
            server: view.server.clone(),
            player: view.player.clone(),
        }),
        Mode::Playing | Mode::Paused | Mode::Offline => None,
    }
}

/// What pictures are of: an empty screen's words, or a track's words and what stands where its
/// cover goes; while its artwork is awaited (`None`), only the texts under the plane.
#[derive(Clone, Debug, PartialEq)]
pub enum Subject {
    Empty(Idle),
    Track(u64, Option<Art>),
}

impl Subject {
    fn of(view: &View) -> Self {
        idle(view).map_or_else(
            || {
                let target = Target::of(view);
                Self::Track(target.track, target.art)
            },
            Self::Empty,
        )
    }
}

/// What the worker makes pictures of.
#[derive(Clone)]
pub struct Content {
    pub subject: Subject,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover: Cover,
}

impl Content {
    /// The content `view` shows.
    pub fn of(view: &View) -> Self {
        let subject = Subject::of(view);
        match &subject {
            Subject::Empty(idle) => Self {
                title: empty::copy(idle.kind, &idle.server, &idle.player)
                    .title
                    .to_owned(),
                subject,
                artist: String::new(),
                album: String::new(),
                cover: Cover::Sleeve,
            },
            Subject::Track(_, art) => Self {
                title: art.map_or_else(String::new, |_| view.title.clone()),
                subject,
                artist: view.artist.clone(),
                album: view.album.clone(),
                cover: view.cover.clone(),
            },
        }
    }
}

/// A line of text in white and how far its baseline lies below its top.
pub struct Line {
    pub image: Rgba,
    pub ascent: f32,
}

/// What stands where the cover goes, with its dots.
pub enum Front {
    /// The cover at its size.
    Cover { image: Rgba, sky: Sky },
    /// The sleeve, whose colours are the scene's.
    Sleeve {
        initials: Option<Line>,
        zones: Zones,
    },
}

/// The pictures of one content, made on the worker.
pub struct Plan {
    pub subject: Subject,
    /// `None` for an empty screen and while the artwork is awaited.
    pub front: Option<Front>,
    pub title: (Fitted, Vec<Option<Line>>),
    /// Clears the dots from around the title.
    pub cut_out: Option<CutOut>,
    pub artist: Option<Line>,
    pub album: Option<Line>,
    /// An empty screen's hint, line by line, and its identity row.
    pub hint: Vec<Option<Line>>,
    pub identity: Option<Line>,
}

/// Measures a string in a face at a size.
type Width<'a> = &'a dyn Fn(Face, i32, &str) -> i32;
/// Rasterises a line in white and gives its ascent; `None` for nothing to draw.
type Raster<'a> = &'a mut dyn FnMut(Face, i32, &str) -> Result<Option<Line>, String>;

/// The worker's job: the pictures of `content`.
pub fn make(fonts: &Fonts, content: Content) -> Result<Plan, String> {
    compose(
        content,
        &|face, size, s| fonts.width(face, size, s),
        &mut |face, size, s| {
            Ok(fonts.line(face, size, s)?.map(|image| Line {
                image,
                ascent: fonts.ascent(face, size) as f32,
            }))
        },
    )
}

fn compose(content: Content, width: Width, raster: Raster) -> Result<Plan, String> {
    let front = match (&content.subject, &content.cover) {
        (Subject::Empty(_) | Subject::Track(_, None), _) => None,
        (Subject::Track(..), Cover::Image(image)) => Some(Front::Cover {
            image: art::downscale(image, cover::SIDE as u32),
            sky: Sky::of(image),
        }),
        (Subject::Track(..), Cover::Sleeve) => {
            let letters = cover::initials(&content.artist);
            let initials = raster(Face::Display, cover::INITIALS_SIZE, &letters)?;
            let zones = Zones::of(initials.as_ref().map(|l| (&l.image, l.ascent)));
            Some(Front::Sleeve { initials, zones })
        }
    };
    let fitted = title::fit(&content.title, &|size, s| width(Face::Display, size, s));
    let mut lines = Vec::with_capacity(fitted.lines.len());
    for line in &fitted.lines {
        lines.push(raster(Face::Display, fitted.size, line)?);
    }
    let rest = title::baselines(Layout::at(0.0), &fitted);
    let letters: Vec<(&Rgba, f32)> = lines
        .iter()
        .zip(rest)
        .filter_map(|(line, y)| line.as_ref().map(|l| (&l.image, y - PLANE - l.ascent)))
        .collect();
    let cut_out = cutout::around(&letters);
    let mut one = |size: i32, text: &str| {
        let fitted = wrap::ellipsize(text, title::COLUMN, &|s| width(Face::Sans, size, s));
        raster(Face::Sans, size, &fitted)
    };
    let artist = one(texts::ARTIST_SIZE, &content.artist)?;
    let album = one(texts::ALBUM_SIZE, &content.album)?;
    let (mut hint, mut identity) = (Vec::new(), None);
    if let Subject::Empty(idle) = &content.subject {
        let words = empty::copy(idle.kind, &idle.server, &idle.player);
        let (size, column) = if idle.kind == Empty::Restart {
            (empty::BODY_SIZE, empty::BODY_WIDTH)
        } else {
            (empty::HINT_SIZE, title::COLUMN)
        };
        for line in wrap::wrap_lines(&words.hint, column, &|s| width(Face::Sans, size, s)) {
            hint.push(raster(Face::Sans, size, &line)?);
        }
        if let Some(text) = words.identity {
            let size = empty::IDENTITY_SIZE;
            let room = title::COLUMN - empty::IDENTITY_WORDS as i32;
            let cut = wrap::ellipsize(&text, room, &|s| width(Face::Sans, size, s));
            identity = raster(Face::Sans, size, &cut)?;
        }
    }
    Ok(Plan {
        subject: content.subject,
        front,
        title: (fitted, lines),
        cut_out,
        artist,
        album,
        hint,
        identity,
    })
}

/// What the music does to the floor in this frame, worked out in `step` for `draw`.
struct Reacting {
    heights: [f32; BANDS],
    markers: Option<[Rect; 2]>,
    line: Option<Rect>,
    /// The music's slow energy, for the markers' hand colour.
    energy: f32,
}

impl Reacting {
    /// Nothing moves: the ridge lies flat.
    fn still() -> Self {
        Self {
            heights: [ridge::MIN; BANDS],
            markers: None,
            line: None,
            energy: 0.0,
        }
    }
}

/// A line of text on the GPU.
pub(super) struct Text {
    texture: Texture,
    ascent: f32,
}

impl Text {
    fn of(renderer: &Renderer, line: Option<Line>) -> Option<Self> {
        line.map(|line| Self {
            texture: renderer.upload(&line.image),
            ascent: line.ascent,
        })
    }

    pub(super) fn width(&self) -> f32 {
        self.texture.width as f32
    }

    /// Drawn with its baseline at `(x, y)`.
    pub(super) fn draw(&self, renderer: &Renderer, (x, y): (f32, f32), ink: impl Into<Ink>) {
        let rect = Rect {
            x,
            y: y - self.ascent,
            w: self.texture.width as f32,
            h: self.texture.height as f32,
        };
        renderer.draw(&self.texture, rect, ink);
    }
}

/// The artist and the album under the plane.
struct Texts {
    artist: Option<Text>,
    album: Option<Text>,
}

/// The textures of a track's title or of an empty screen's words.
pub(super) struct Words {
    pub(super) title: (Fitted, Vec<Option<Text>>),
    /// The title's cut-out and its place, from the title's left edge and the plane.
    pub(super) cut_out: Option<(Texture, f32, f32)>,
    pub(super) hint: Vec<Option<Text>>,
    pub(super) identity: Option<Text>,
}

/// What stands where the cover goes.
enum Stands {
    Cover(Texture),
    Sleeve(Option<Text>),
}

/// Whose dots fill the sky: a cover's, or a sleeve's, coloured as the scene is.
enum Dots {
    Cover(Sky),
    Sleeve(Zones),
}

/// A track's parts, on the stage or waiting for it: each changes at its own time.
#[derive(Default)]
struct Parts {
    words: Option<Words>,
    texts: Option<Texts>,
    front: Option<Stands>,
    dots: Option<Dots>,
}

/// The labels made on the render thread: they change while a track plays.
struct Labels {
    time: Label,
    total: Label,
    line: Label,
    /// The ascents of time, total and line, asked of the fonts once: each ask takes the lock the
    /// worker holds while it rasterises.
    ascents: [Option<f32>; 3],
    /// The words of time and total and the seconds they were made for: made anew only when those
    /// change.
    words: [(Option<u64>, String); 2],
}

/// `make(ms)` in `slot`, kept until the second changes.
fn words(slot: &mut (Option<u64>, String), ms: u64, make: fn(u64) -> String) -> &str {
    let (at, text) = slot;
    if *at != Some(ms / 1000) {
        *at = Some(ms / 1000);
        *text = make(ms);
    }
    text
}

/// The words the empty screen `kind` shows: none while the sheet is `aside`.
fn idle_words(idle: &Option<(Idle, Words)>, kind: Empty, aside: f32) -> Option<&Words> {
    idle.as_ref()
        .filter(|i| i.0.kind == kind && aside <= 0.0)
        .map(|i| &i.1)
}

pub struct Stage {
    /// The drift counts from here.
    origin: Instant,
    /// Since then, at this frame.
    seconds: f32,
    /// The start's splash, until it is over.
    splash: Option<Splash>,
    visit: Visit,
    /// How far the screen's key hints are in, before they give way to the controls.
    hints: f32,
    /// The track screen's key hint.
    hint: Legends,
    empty: EmptyScreen,
    layout: Layout,
    /// How far the stage stands aside for the settings sheet, in this frame (0 to 1).
    aside: f32,
    /// The track change, what is on the stage, and the newest pictures until their moment comes.
    change: Change,
    shown: Parts,
    next: Option<(u64, Option<Art>, Parts)>,
    /// The words of the empty screen.
    idle: Option<(Idle, Words)>,
    /// The empty screen on the stage; `None` while a track's stage is drawn, also on its way down.
    showing: Option<Empty>,
    /// How long a track has waited for the empty screen's words to leave, in seconds.
    away: f32,
    /// How far the resting dots have grown, before the easing: on the empty screen they grow, on
    /// a track's stage they shrink.
    rest: f32,
    /// What the worker was last asked for, until its plan is taken.
    wanted: Option<Subject>,
    /// The view's mode, but a pause waits for the end of a track change.
    mode: Mode,
    figure: Figure,
    /// The cover's dance, how it stands this frame, the title's tick and the beat reaction's gain.
    groove: Groove,
    moves: Moves,
    tick: f32,
    gain: f32,
    /// The sky's waves and inhale, and the mist at the ictus.
    swell: Swell,
    mist: Mist,
    /// The music's slow energy, for the mist's colour; kept while the facts stop.
    energy: f32,
    knowledge: Knowledge,
    /// How bright each part is, paused or offline, and in this frame.
    dim: Dim,
    light: Light,
    /// How far the knowledge line has settled.
    settled: f32,
    last: Option<Instant>,
    labels: Labels,
    kicks: Kicks,
    reacting: Reacting,
    /// The seek label and Anton's ascent at its size, asked of the fonts once.
    seek: (Label, Option<f32>),
    /// The sleeve's dots outside and inside the circle, and the colours they were made for.
    sleeves: [Option<([[u8; 3]; 3], Sky)>; 2],
    /// The sky, the ridge, the sleeve, the floor and the figure: one batch each, kept for their
    /// memory.
    sky: Batch,
    ridge: Batch,
    back: Batch,
    floor: Batch,
    front: Batch,
    fog: Batch,
}

impl Stage {
    pub fn new(origin: Instant) -> Self {
        Self {
            origin,
            seconds: 0.0,
            splash: None,
            visit: Visit::default(),
            hints: 0.0,
            hint: Legends::new(),
            empty: EmptyScreen::new(),
            layout: Layout::at(0.0),
            aside: 0.0,
            change: Change::new(),
            shown: Parts::default(),
            next: None,
            idle: None,
            showing: None,
            away: 0.0,
            rest: 0.0,
            wanted: None,
            mode: Mode::Paused,
            figure: Figure::new(),
            groove: Groove::new(),
            moves: Moves::REST,
            tick: 0.0,
            gain: 0.0,
            swell: Swell::new(),
            mist: Mist::new(),
            energy: 0.0,
            knowledge: Knowledge::new(),
            dim: Dim::new(),
            light: Light::FULL,
            settled: 0.0,
            last: None,
            labels: Labels {
                time: Label::new(),
                total: Label::new(),
                line: Label::new(),
                words: Default::default(),
                ascents: [None; 3],
            },
            kicks: Kicks::new(),
            reacting: Reacting::still(),
            seek: (Label::new(), None),
            sleeves: [None, None],
            sky: Batch::default(),
            ridge: Batch::default(),
            back: Batch::default(),
            floor: Batch::default(),
            front: Batch::default(),
            fog: Batch::default(),
        }
    }

    /// A stage that begins with the splash.
    pub fn with_splash(origin: Instant) -> Self {
        Self {
            splash: Some(Splash::new()),
            figure: Figure::splash(),
            ..Self::new(origin)
        }
    }

    /// Whether the splash is still on.
    pub fn splashing(&self) -> bool {
        self.splash.is_some()
    }

    /// Ends the splash at once, in the state it ends in: the logo on a screen without a track.
    pub fn skip(&mut self, view: &View) {
        let Some(splash) = &mut self.splash else {
            return;
        };
        splash.skip();
        if idle(view).is_some() {
            self.figure = Figure::logo();
        } else {
            self.figure.skip();
        }
    }

    /// The content `view` needs pictures for, once: neither on the stage nor asked for already.
    pub fn wants(&mut self, view: &View) -> Option<Content> {
        let subject = Subject::of(view);
        let made = match (&subject, &self.next) {
            (Subject::Track(track, art), Some((t, a, _))) => (t, a) == (track, art),
            _ => false,
        };
        if made || self.ready(view) {
            // A plan on its way is not wanted any more.
            self.wanted = None;
            return None;
        }
        if self.wanted.as_ref() == Some(&subject) {
            return None;
        }
        self.wanted = Some(subject);
        Some(Content::of(view))
    }

    /// Whether `plan` is the one last asked for; an older one is dropped.
    fn accepts(&self, plan: &Plan) -> bool {
        self.wanted.as_ref() == Some(&plan.subject)
    }

    /// Uploads `plan`, if it is the newest: an empty screen's words show at once, a track's parts
    /// wait for the track change.
    pub fn take(&mut self, renderer: &Renderer, plan: Plan) {
        if !self.accepts(&plan) {
            return;
        }
        self.wanted = None;
        let texts = |lines: Vec<Option<Line>>| {
            let texts = lines.into_iter().map(|l| Text::of(renderer, l));
            texts.collect()
        };
        let (fitted, lines) = plan.title;
        let words = Words {
            title: (fitted, texts(lines)),
            cut_out: plan
                .cut_out
                .map(|cut| (renderer.upload(&cut.image), cut.left, cut.top)),
            hint: texts(plan.hint),
            identity: Text::of(renderer, plan.identity),
        };
        let (front, dots) = match plan.front {
            None => (None, None),
            Some(Front::Cover { image, sky }) => (
                Some(Stands::Cover(renderer.upload(&image))),
                Some(Dots::Cover(sky)),
            ),
            Some(Front::Sleeve { initials, zones }) => (
                Some(Stands::Sleeve(Text::of(renderer, initials))),
                Some(Dots::Sleeve(zones)),
            ),
        };
        match plan.subject {
            Subject::Empty(idle) => self.idle = Some((idle, words)),
            Subject::Track(track, art) => {
                let texts = Texts {
                    artist: Text::of(renderer, plan.artist),
                    album: Text::of(renderer, plan.album),
                };
                let parts = Parts {
                    words: Some(words),
                    texts: Some(texts),
                    front,
                    dots,
                };
                self.next = Some((track, art, parts));
            }
        }
    }

    /// Whether everything `view` shows is on the stage.
    pub fn ready(&self, view: &View) -> bool {
        match idle(view) {
            Some(idle) => self.idle.as_ref().is_some_and(|(shown, _)| *shown == idle),
            None => self.change.shows(&Target::of(view)),
        }
    }

    /// The track change on by `dt`: whatever is due goes on the stage.
    fn change(&mut self, dt: f32, view: &View) {
        if let Some(idle) = idle(view) {
            if self.showing.is_none() && self.change.cleared() {
                // Nothing stood that could make way: the empty screen stands at once, dots and all.
                self.rest = 1.0;
            }
            // Cover and title sink; the empty screen shows once they are down.
            self.change.empty(dt);
            self.next = None;
            self.away = 0.0;
            if self.showing.is_some() || self.change.cleared() {
                self.showing = Some(idle.kind);
                self.shown = Parts::default();
            }
            return;
        }
        if self.showing.is_some() {
            // The empty screen's words leave a moment after the title.
            self.away += dt;
            if self.away < TEXTS_LEAVE {
                return;
            }
            self.showing = None;
        }
        self.idle = None;
        let made = self.next.as_ref().map(|(track, art, _)| (*track, *art));
        let swap = self.change.step(dt, &Target::of(view), made);
        if let Some((_, _, next)) = &mut self.next {
            if swap.words {
                self.shown.words = next.words.take();
            }
            if swap.texts {
                self.shown.texts = next.texts.take();
                self.knowledge.renew();
            }
            if swap.cover {
                self.shown.front = next.front.take();
            }
            if swap.dots {
                self.shown.dots = next.dots.take();
                self.sleeves = [None, None];
            }
        }
        if swap.cover && self.change.cover() == Some(1.0) {
            // Under the floor: the new cover begins upright.
            self.groove = Groove::new();
            self.moves = Moves::REST;
        }
        if self.change.settled() {
            // What the stage had already, as the cover of the same album.
            self.next = None;
        }
    }

    /// On to `now`.
    pub fn step(&mut self, now: Instant, view: &View, facts: Option<(Facts, Option<Place>)>) {
        let dt = self.last.map_or(0.0, |last| {
            now.saturating_duration_since(last).as_secs_f32()
        });
        self.last = Some(now);
        self.seconds = now.saturating_duration_since(self.origin).as_secs_f32();
        let drift = Layout::at(self.seconds);
        let gate = self.splash.as_mut().map_or(Gate::OPEN, |splash| {
            splash.step(dt);
            Gate {
                colour: splash.landed(),
                rise: splash.over(),
            }
        });
        self.layout = self.splash.map_or(drift, |splash| splash.layout(drift));
        self.change.hold(gate);
        self.change(dt, view);
        let up = self.showing.is_some() && idle(view).is_some();
        let by = if up { dt } else { -dt } / DOTS;
        self.rest = (self.rest + by).clamp(0.0, 1.0);
        // Told of every frame, so that a screen that comes back shows its hints again; the
        // splash shows none, and its screen's six seconds begin after it. The screen is the one
        // the stage shows: on the way to an empty screen there are none.
        let seen = match (self.showing, view.mode) {
            (Some(kind), _) => Some(Seen::Empty(kind)),
            (None, Mode::Brand(_)) => None,
            (None, Mode::Playing | Mode::Paused | Mode::Offline) => Some(Seen::Track(view.track)),
        };
        let seen = seen.filter(|_| self.splash.is_none());
        self.hints = self.visit.shows(seen, self.seconds);
        self.mode = held_mode(self.change.settled(), self.mode, view.mode);
        // Nothing plays on an empty screen, whatever is left of the music's facts.
        let facts = facts.filter(|_| idle(view).is_none() && self.showing.is_none());
        let gain = view.beat_reaction.gain();
        let figure_pose = figure_pose(self.splash, idle(view).is_some(), self.mode);
        let quiet = Facts::quiet();
        let (heard, at) = facts.as_ref().map_or((&quiet, None), |(f, p)| (f, *p));
        let landing = self.figure.step(now, heard, at, gain, figure_pose);
        if self.splash.is_some_and(|splash| splash.over()) {
            self.splash = None;
        }
        if let Some((facts, place)) = &facts {
            let playing = matches!(self.mode, Mode::Playing);
            self.moves = self.groove.step(dt, facts, *place, gain, playing);
            self.tick = title::tick(facts, Groove::locked(facts, playing), gain);
            self.gain = gain;
            self.energy = facts.energy;
        }
        let music = facts.as_ref().map(|(facts, place)| {
            let share = if facts.gate { gain } else { 0.0 };
            (facts, *place, share)
        });
        let (facts_now, share) = (music.map(|(facts, ..)| facts), music.map_or(0.0, |m| m.2));
        self.kicks.step(dt, facts_now, share);
        let at = landing.map(|l| (rest_x(l.x), l.age));
        self.swell.step(dt, facts_now, at, share);
        let burst = facts_now.and_then(|facts| burst(landing, facts));
        self.mist.step(dt, burst, share);
        self.reacting = music.map_or_else(Reacting::still, |(facts, place, share)| Reacting {
            heights: ridge::heights(&facts.levels, share),
            markers: floor::markers(self.layout, facts.f_peak, share),
            line: floor::line(self.layout, facts, place, share),
            energy: facts.energy,
        });
        self.settled = self.knowledge.step(dt, self.mode, facts.as_ref()).1;
        self.light = self.dim.step(dt, self.mode);
    }

    /// Input: whether it woke the screen from a long pause.
    pub fn touch(&mut self) -> bool {
        let woke = self.dim.touch();
        if woke {
            self.visit.renew(self.seconds);
        }
        woke
    }

    /// Whether the screen rests after a long pause.
    #[cfg(test)]
    pub fn asleep(&self) -> bool {
        self.dim.asleep()
    }

    /// In `mode` as if that many seconds without input had passed, for a still.
    pub fn quiet_for(&mut self, seconds: f32, mode: Mode) {
        self.light = self.dim.quiet_for(seconds, mode);
    }

    /// The floor the controls stand on: the new track's, as bright as it is drawn; the brand's
    /// without a track.
    pub fn ground(&self, view: &View) -> [u8; 3] {
        match view.mode {
            Mode::Brand(_) => without_track().floor,
            Mode::Playing | Mode::Paused | Mode::Offline => {
                scale(self.change.scenes().1.floor, self.light.floor)
            }
        }
    }

    /// Where the stage stands in this frame.
    pub fn layout(&self) -> Layout {
        self.layout
    }

    /// How the cover stands this frame: its dance, sunk when the link is lost and as it changes.
    /// `None` while no cover stands.
    fn moves(&self) -> Option<Moves> {
        let down = self.change.cover()?.max(self.aside) * (cover::SIDE + BELOW);
        let moves = sunk(self.moves, self.light);
        Some(Moves {
            sink: moves.sink + down,
            ..moves
        })
    }

    /// The words on the stage and how far the title is sunk, in px; `None` while none stand.
    fn title(&self) -> Option<(&Words, f32)> {
        let (words, share) = (self.shown.words.as_ref()?, self.change.title()?);
        let fitted = &words.title.0;
        let height = title::pitch(fitted.size) * fitted.lines.len() as f32;
        Some((words, share.max(self.aside) * (height + BELOW)))
    }

    /// The circle of the new colours, around the figure.
    fn circle(&self) -> Circle {
        Circle {
            centre: (self.layout.x(CENTRE), self.layout.plane()),
            radius: self.change.radius(),
        }
    }

    /// The frame. `cover` is how far the controls or Settings are in: the key hints give way to them;
    /// `seek` is the seek handle to show on a track's floor.
    /// `aside` moves the stage out of the settings sheet's way (0 to 1): cover, title and texts
    /// leave, the rest keeps playing.
    pub fn draw(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        view: &View,
        cover: f32,
        seek: Option<&Seek>,
        aside: f32,
    ) -> Result<(), String> {
        self.aside = aside;
        let rest = self.layout;
        self.layout = rest.aside(aside);
        let drawn = self.draw_screen(renderer, fonts, view, cover, seek);
        self.layout = rest;
        drawn
    }

    fn draw_screen(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        view: &View,
        cover: f32,
        seek: Option<&Seek>,
    ) -> Result<(), String> {
        let kind = self.showing;
        if self.splash.is_some() {
            self.draw_splash(renderer);
            return Ok(());
        }
        let hints = self.visit.give_way(self.hints, cover, self.seconds);
        if let Some(kind) = kind {
            let frame = empty_draw::Frame {
                kind,
                layout: self.layout,
                seconds: self.seconds,
                words: idle_words(&self.idle, kind, self.aside),
                figure: &self.figure,
                hints,
                grow: smooth(self.rest),
            };
            let (old, new) = self.change.scenes();
            let (old, new) = (*old, *new);
            renderer.set_circle(self.circle());
            let drawn = self.empty.draw(
                renderer,
                fonts,
                &frame,
                Scenes {
                    old: &old,
                    new: &new,
                },
            );
            renderer.set_circle(Circle::default());
            return drawn;
        }
        renderer.set_circle(self.circle());
        let drawn = self.draw_track(renderer, fonts, view, seek);
        renderer.set_circle(Circle::default());
        renderer.set_veil(0.0);
        drawn?;
        if hints > 0.0 {
            let colour = mix(self.ground(view), CREAM, controls::HINT);
            let edge = (legend::LEFT, false);
            let dy = controls::hint_slide(hints);
            self.hint
                .draw(renderer, fonts, &legend::PLAYING, edge, colour, dy)?;
        }
        Ok(())
    }

    /// The splash's frame; it needs no fonts, so it is also the first frame of all.
    pub fn draw_splash(&mut self, renderer: &Renderer) {
        let Some(splash) = &self.splash else {
            return;
        };
        let (old, new) = self.change.scenes();
        let (old, new) = (*old, *new);
        let frame = SplashFrame {
            layout: self.layout,
            splash,
            figure: &self.figure,
            scenes: Scenes {
                old: &old,
                new: &new,
            },
        };
        renderer.set_circle(self.circle());
        self.empty.draw_splash(renderer, &frame);
        renderer.set_circle(Circle::default());
    }

    /// The frame of a track, back to front.
    fn draw_track(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        view: &View,
        seek: Option<&Seek>,
    ) -> Result<(), String> {
        let (old, new) = self.change.scenes();
        let (old, new) = (*old, *new);
        let scenes = Scenes {
            old: &old,
            new: &new,
        };
        let (layout, light) = (self.layout, self.light);
        // Paused or offline, each part is drawn darker: an opaque multiply, never alpha.
        let dim = |factor: f32| renderer.set_veil(1.0 - factor);
        renderer.clear(scale(old.sky, light.sky));
        dim(light.sky);
        if self.change.radius() > 0.0 {
            let screen = Rect {
                x: 0.0,
                y: 0.0,
                w: WIDTH as f32,
                h: HEIGHT as f32,
            };
            self.back.clear();
            self.back.rect(screen, 0.0, scenes.ink(|s| s.sky));
            renderer.batch(&self.back);
        }
        if renderer.layer(Layer::Sky) {
            self.lay_sky(scenes);
            renderer.batch(&self.sky);
            if let Some((words, down)) = self.title() {
                if let Some((texture, left, top)) = &words.cut_out {
                    let rect = Rect {
                        x: layout.x(title::X) + left,
                        y: layout.plane() + top + down,
                        w: texture.width as f32,
                        h: texture.height as f32,
                    };
                    renderer.draw(texture, rect, scenes.ink(|s| s.sky));
                }
            }
        }
        let kick = self.kicks.level();
        dim(light.floor);
        if renderer.layer(Layer::Ridge) {
            let outline = ridge::outline(layout, &self.reacting.heights);
            self.ridge.clear();
            self.ridge
                .polygon(&outline, 0.0, scenes.ink(|s| ridge::colour(s, kick)));
            renderer.batch(&self.ridge);
        }
        let dances = self.moves().is_some_and(|m| m.before_the_floor());
        if !dances && renderer.layer(Layer::Cover) {
            dim(light.cover);
            self.draw_cover(renderer, scenes);
        }
        dim(light.text);
        if let (Some((words, down)), true) = (self.title(), renderer.layer(Layer::Title)) {
            let (fitted, lines) = &words.title;
            let x = layout.x(title::X);
            let ink = scenes.ink(|s| mix(s.title, s.title_tick, self.tick));
            for (line, y) in lines.iter().zip(title::baselines(layout, fitted)) {
                if let Some(line) = line {
                    line.draw(renderer, (x, y + down), ink);
                }
            }
        }
        dim(light.floor);
        if renderer.layer(Layer::Floor) {
            let (whole, played) = floor::rects(layout, view.progress);
            self.floor.clear();
            self.floor
                .rect(whole, 0.0, scenes.ink(|s| floor::colours(s, kick).0));
            if played.w > 0.0 {
                self.floor
                    .rect(played, 0.0, scenes.ink(|s| floor::colours(s, kick).1));
            }
            for runner in self.kicks.runners(layout) {
                self.floor.rect(runner, 0.0, scenes.ink(|s| s.t));
            }
            let reacting = &self.reacting;
            let hand = scenes.ink(|s| s.hand(reacting.energy));
            // The markers were placed on the stage at rest.
            let moved = -SLIDE * self.aside;
            for marker in reacting.markers.iter().flatten() {
                let marker = marker.shifted(moved);
                let r = marker.h / 2.0;
                let y = marker.y + r;
                let (a, b) = ((marker.x + r, y), (marker.x + marker.w - r, y));
                self.floor.capsule(a, b, r, 0.0, hand);
            }
            if let Some(line) = reacting.line {
                self.floor.rect(line, 0.0, scenes.ink(|s| s.known));
            }
            renderer.batch(&self.floor);
        }
        if dances && renderer.layer(Layer::Cover) {
            dim(light.cover);
            self.draw_cover(renderer, scenes);
            dim(light.floor);
        }
        if let (Some(seek), true) = (seek, renderer.layer(Layer::Floor)) {
            self.draw_seek(renderer, fonts, scenes, seek)?;
            dim(light.floor);
        }
        dim(light.text);
        if self.change.texts() && renderer.layer(Layer::Texts) {
            let places = texts::places(layout).lowered(away(self.aside));
            let mark = texts::mark(self.mode);
            let colour = scenes.ink(|s| line_colour(s, self.settled));
            let at = places.knowledge;
            draw_mark(&mut self.back, renderer, (at, colour, light.text), mark);
            // For the moment the old words still stand, so do the old time and line.
            if !self.change.outdated() {
                write_texts(
                    &mut self.labels,
                    (renderer, fonts),
                    view,
                    self.knowledge.text(),
                )?;
            }
            draw_texts(
                &mut self.labels,
                (renderer, fonts),
                (scenes, self.settled),
                (places.time, texts::words_at(places.knowledge, mark)),
            );
            if let Some(texts) = &self.shown.texts {
                if let Some(artist) = &texts.artist {
                    artist.draw(renderer, places.artist, scenes.ink(|s| s.artist));
                }
                if let Some(album) = &texts.album {
                    album.draw(renderer, places.album, scenes.ink(|s| s.album));
                }
            }
        }
        dim(light.figure);
        if renderer.layer(Layer::Figure) {
            self.front.clear();
            self.figure.draw(&mut self.front, layout.figure(), scenes);
            renderer.batch(&self.front);
        }
        if renderer.layer(Layer::Mist) {
            self.fog.clear();
            self.mist.draw(&mut self.fog, layout, scenes, self.energy);
            renderer.batch(&self.fog);
        }
        Ok(())
    }

    /// The seek on the floor: the lit stretch under the floor's veil, handle and label at full
    /// light (they are controls). Leaves the veil off.
    fn draw_seek(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        scenes: Scenes,
        seek: &Seek,
    ) -> Result<(), String> {
        let (layout, kick) = (self.layout, self.kicks.level());
        self.floor.clear();
        if let Some(from) = seek.from {
            let lit = |s: &Scene| {
                let played = floor::colours(s, kick).1;
                set_luma(played, luma(played) + controls::STRETCH_LIFT)
            };
            let stretch = controls::stretch(layout, from, seek.ratio);
            self.floor.rect(stretch, 0.0, scenes.ink(lit));
            renderer.batch(&self.floor);
            self.floor.clear();
        }
        renderer.set_veil(0.0);
        let light = tint(CREAM, 1.0);
        self.floor
            .rect(controls::handle(layout, seek.ratio), 0.0, light);
        let (label, ascent) = &mut self.seek;
        let size = controls::LABEL_SIZE;
        label.set_face(renderer, fonts, Face::Display, size, &seek.text, INK)?;
        let ascent = *ascent.get_or_insert_with(|| fonts.ascent(Face::Display, size) as f32);
        let Some(texture) = &label.texture else {
            renderer.batch(&self.floor);
            return Ok(());
        };
        let pill = controls::label(layout, seek.ratio, texture.width as f32);
        let r = controls::LABEL.radius.min(pill.h / 2.0);
        let y = pill.y + pill.h / 2.0;
        let (a, b) = ((pill.x + r, y), (pill.x + pill.w - r, y));
        self.floor.capsule(a, b, r, 0.0, light);
        renderer.batch(&self.floor);
        let at = Rect {
            x: pill.x + controls::LABEL.inset,
            y: (layout.plane() + controls::LABEL.baseline - ascent).round(),
            w: texture.width as f32,
            h: texture.height as f32,
        };
        renderer.draw(texture, at, tint(label.color(), 1.0));
        Ok(())
    }

    /// Puts the sky's dots into its batch, and over them the cut-outs around the cover and, where
    /// it is drawn, the figure.
    fn lay_sky(&mut self, scenes: Scenes) {
        self.sky.clear();
        let (layout, grow) = (self.layout, self.change.dots());
        match &self.shown.dots {
            None => {}
            Some(Dots::Cover(sky)) => {
                sky.draw(&mut self.sky, layout, &self.swell, grow, Side::Both);
            }
            Some(Dots::Sleeve(zones)) => {
                let (old, new) = (sleeve_colours(scenes.old), sleeve_colours(scenes.new));
                let sides = if old == new {
                    [Some((old, Side::Both)), None]
                } else {
                    [Some((old, Side::Old)), Some((new, Side::New))]
                };
                for (kept, side) in self.sleeves.iter_mut().zip(sides) {
                    let Some((colours, side)) = side else {
                        continue;
                    };
                    if kept.as_ref().is_none_or(|(made, _)| *made != colours) {
                        *kept = Some((colours, Sky::sleeve(zones, colours)));
                    }
                    if let Some((_, sky)) = kept {
                        sky.draw(&mut self.sky, layout, &self.swell, grow, side);
                    }
                }
            }
        }
        if self.rest > 0.0 {
            // The empty screen's dots, as they shrink away.
            self.empty.rest(&mut self.sky, layout, smooth(self.rest));
        }
        if let Some(moves) = self.moves() {
            cover::cut_out(&mut self.sky, layout, &moves, scenes.ink(|s| s.sky));
        }
        self.figure.cut_out(&mut self.sky, layout.figure(), scenes);
    }

    /// The cover, or the sleeve with its initials.
    fn draw_cover(&mut self, renderer: &Renderer, scenes: Scenes) {
        let (Some(front), Some(moves)) = (&self.shown.front, self.moves()) else {
            return;
        };
        let (rect, pivot, degrees) = cover::placed(self.layout, &moves);
        match front {
            Stands::Cover(texture) => {
                renderer.draw_tilted(texture, rect, (pivot, degrees), [1.0; 4]);
            }
            Stands::Sleeve(initials) => {
                let (field, wedge) = cover::sleeve(self.layout, &moves);
                let ink = |part: usize| scenes.ink(|s| sleeve_colours(s)[part]);
                self.back.clear();
                self.back.polygon(&field, 0.0, ink(0));
                self.back.polygon(&wedge, 0.0, ink(1));
                renderer.batch(&self.back);
                if let Some(Text { texture, ascent }) = initials {
                    let size = (texture.width as f32, texture.height as f32);
                    let rect = cover::letters(self.layout, &moves, size, *ascent);
                    renderer.draw_tilted(texture, rect, (pivot, degrees), ink(2));
                }
            }
        }
        if let Some(band) = cover::band(self.layout, &moves) {
            self.back.clear();
            let light = tint([255; 3], cover::BAND_LIGHT * self.gain);
            self.back.polygon(band.points(), 0.0, light);
            renderer.brighten(&self.back);
        }
    }
}

/// The pause's bars at `at` in `colour`, under the text's veil (`text`), or the offline dot at its
/// full red.
fn draw_mark(
    batch: &mut Batch,
    renderer: &Renderer,
    (at, colour, text): (texts::At, Ink, f32),
    mark: Option<Mark>,
) {
    batch.clear();
    match mark {
        None => return,
        Some(Mark::Pause) => {
            for bar in texts::bars(at) {
                batch.rect(bar, 0.0, colour);
            }
        }
        // A lost link is never a long pause: the dot is never dimmed.
        Some(Mark::Offline) => {
            renderer.set_veil(0.0);
            batch.disc(texts::dot(at), texts::DOT, 0.0, tint(DANGER, 1.0));
        }
    }
    renderer.batch(batch);
    renderer.set_veil(1.0 - text);
}

/// Writes time, total and the knowledge line into their labels.
fn write_texts(
    labels: &mut Labels,
    (renderer, fonts): (&Renderer, &Fonts),
    view: &View,
    line: &str,
) -> Result<(), String> {
    // Drawn with inks of their own: the labels' colour stays white.
    let white = [255; 3];
    let [time_words, total_words] = &mut labels.words;
    let time = view
        .position_ms
        .map_or("", |position| words(time_words, position, texts::time));
    let total = match (view.position_ms, view.duration_ms) {
        (Some(_), Some(duration)) => words(total_words, duration, texts::total),
        _ => "",
    };
    let face = Face::Display;
    let size = texts::TIME_SIZE;
    labels
        .time
        .set_face(renderer, fonts, face, size, time, white)?;
    labels
        .total
        .set(renderer, fonts, texts::TOTAL_SIZE, total, white)?;
    labels.line.set_tracked(
        renderer,
        fonts,
        Face::Sans,
        texts::KNOWLEDGE_SIZE,
        texts::tracking(),
        line,
        white,
    )
}

/// Draws time, total and the knowledge line, which has settled so far, with the baselines of time
/// and line at `time` and `line`.
fn draw_texts(
    labels: &mut Labels,
    (renderer, fonts): (&Renderer, &Fonts),
    (scenes, settled): (Scenes, f32),
    (time, line): (texts::At, texts::At),
) {
    let [time_ascent, total_ascent, line_ascent] = &mut labels.ascents;
    let end = put(
        renderer,
        (fonts, time_ascent),
        (&labels.time, scenes.ink(|s| s.artist)),
        Face::Display,
        time,
    );
    put(
        renderer,
        (fonts, total_ascent),
        (&labels.total, scenes.ink(|s| s.album)),
        Face::Sans,
        (end + texts::TOTAL_GAP, time.1),
    );
    put(
        renderer,
        (fonts, line_ascent),
        (&labels.line, scenes.ink(|s| line_colour(s, settled))),
        Face::Sans,
        line,
    );
}

/// How far past its own height the title or the cover sinks, so that nothing looks out.
const BELOW: f32 = 30.0;

/// The mode the stage is in when the view goes from `before` to `now`: a pause lets a track change
/// come to its end first.
fn held_mode(settled: bool, before: Mode, now: Mode) -> Mode {
    match (before, now) {
        (Mode::Playing, Mode::Paused) if !settled => before,
        _ => now,
    }
}

/// `moves` with the cover sunk as far as `light` says.
fn sunk(moves: Moves, light: Light) -> Moves {
    Moves {
        sink: moves.sink + light.sink * cover::SIDE,
        ..moves
    }
}

/// A figure x in px on the stage at rest.
fn rest_x(x: f32) -> f32 {
    Layout { dx: 0.0, dy: 0.0 }.figure().x(x)
}

/// The mist a beat sends where the hand landed, once the beats are locked.
fn burst(landing: Option<Landing>, facts: &Facts) -> Option<Burst> {
    let (landing, beat) = (landing?, facts.beats[0]?);
    (facts.source != Source::Onsets).then_some(Burst {
        x: rest_x(landing.x),
        age: landing.age,
        strength: beat.strength,
        known: beat.downbeat,
        id: beat.id,
    })
}

/// The figure's pose: in the splash it flies it, on a screen without a track only up to the
/// landing; otherwise the mode's.
fn figure_pose(splash: Option<Splash>, empty: bool, mode: Mode) -> Pose {
    match splash {
        Some(splash) if !(splash.over() || empty && splash.landed()) => Pose::Splash,
        _ => pose(mode),
    }
}

/// The figure conducts while a track plays and rests otherwise.
fn pose(mode: Mode) -> Pose {
    match mode {
        Mode::Playing => Pose::Live,
        Mode::Paused | Mode::Offline => Pose::Rest,
        Mode::Brand(_) => Pose::Logo,
    }
}

/// The sleeve's field, wedge and letters in the track's colours.
fn sleeve_colours(scene: &Scene) -> [[u8; 3]; 3] {
    [
        set_luma(scene.floor_played, cover::SLEEVE_Y),
        set_luma(scene.floor_played, cover::WEDGE_Y),
        set_luma(scene.t, colours::TEXT_Y),
    ]
}

/// The knowledge line's colour, `settled` of the way from fresh to rest, also for `PAUSED` and
/// `OFFLINE`: the track's colours whenever there are some (the maintainer, 2026-12-16).
fn line_colour(scene: &Scene, settled: f32) -> [u8; 3] {
    mix(scene.knowledge, scene.knowledge_rest, settled)
}

/// Draws `label` in `ink` with its baseline at `at`; where it ends on the right.
/// `ascent` is that of the label's face and size, kept once known.
fn put(
    renderer: &Renderer,
    (fonts, ascent): (&Fonts, &mut Option<f32>),
    (label, ink): (&Label, Ink),
    face: Face,
    at: (f32, f32),
) -> f32 {
    let Some(texture) = &label.texture else {
        return at.0;
    };
    let ascent = *ascent.get_or_insert_with(|| fonts.ascent(face, label.size()) as f32);
    let rect = Rect {
        x: at.0,
        y: at.1 - ascent,
        w: texture.width as f32,
        h: texture.height as f32,
    };
    renderer.draw(texture, rect, ink);
    rect.x + rect.w
}

#[cfg(test)]
mod tests {
    use super::super::colours::without_track;
    use super::*;
    use crate::screen::Screen;
    use std::sync::Arc;
    use std::time::Duration;

    #[test]
    fn a_locked_landing_sends_mist_from_the_hand_s_place() {
        use super::super::hand::{Landing, AXIS};
        use super::super::wave::tests::beat;
        let landing = Landing {
            x: AXIS + 10.0,
            age: 0.02,
            touched: true,
        };
        let mut facts = beat(7, 0.02, 0.8, None);
        facts.beats[0] = facts.beats[0].map(|b| crate::music::Beat {
            downbeat: true,
            ..b
        });
        let rest = Layout::at(0.0).figure();
        let got = burst(Some(landing), &facts).expect("a burst");
        assert_eq!(
            got,
            Burst {
                x: Layout { dx: 0.0, dy: 0.0 }.figure().x(AXIS + 10.0),
                age: 0.02,
                strength: 0.8,
                known: true,
                id: 7,
            }
        );
        assert!(got.x > rest.x - 100.0, "in px, not in figure units");
        assert_eq!(burst(None, &facts), None);
        facts.source = crate::music::Source::Onsets;
        assert_eq!(burst(Some(landing), &facts), None, "not locked");
    }

    /// Text at half its size per character.
    fn width(_: Face, size: i32, text: &str) -> i32 {
        text.chars().count() as i32 * size / 2
    }

    fn raster(face: Face, size: i32, text: &str) -> Result<Option<Line>, String> {
        let w = width(face, size, text) as u32;
        Ok((w > 0).then(|| Line {
            image: Rgba {
                width: w,
                height: size as u32,
                data: vec![255; (w * size as u32 * 4) as usize],
            },
            ascent: size as f32 * 0.8,
        }))
    }

    fn view(mode: Mode) -> View {
        let mut view = Screen::new().view(Instant::now());
        view.mode = mode;
        view.title = "Harbour".into();
        view.artist = "The Quays".into();
        view.album = "Low Tide".into();
        view.cover_id = 3;
        view
    }

    fn plan_of(content: Content) -> Plan {
        compose(content, &width, &mut raster).unwrap()
    }

    #[test]
    fn the_controls_stand_on_the_brand_s_floor_without_a_track() {
        let now = Instant::now();
        let mut stage = Stage::new(now);
        let mut empty = view(Mode::Playing);
        empty.mode = Mode::Brand(Empty::Nothing);
        stage.step(now, &empty, None);
        assert_eq!(stage.ground(&empty), without_track().floor);
    }

    #[test]
    fn the_offline_cover_sinks_by_half_its_side() {
        use super::super::dim::{OFFLINE, PAUSED};
        let moves = Moves {
            sink: 3.0,
            ..Moves::REST
        };
        assert_eq!(sunk(moves, OFFLINE).sink, 3.0 + cover::SIDE / 2.0);
        assert_eq!(sunk(moves, PAUSED), moves);
    }

    #[test]
    fn a_touch_reaches_the_stage_s_dim() {
        use super::super::dim::{LONG_DIM, LONG_PAUSE, PAUSED};
        let now = Instant::now();
        let mut stage = Stage::new(now);
        let paused = view(Mode::Paused);
        stage.step(now, &paused, None);
        assert!(!stage.asleep());
        stage.quiet_for(LONG_PAUSE, Mode::Paused);
        assert!(stage.asleep());
        assert_eq!(stage.light.cover, PAUSED.cover * LONG_DIM, "at once");
        assert!(stage.touch());
        assert!(!stage.asleep());
    }

    fn empty_view(kind: Empty) -> View {
        let mut view = view(Mode::Brand(kind));
        view.server = "192.0.2.10:8927".into();
        view.player = "Living Room".into();
        view
    }

    #[test]
    fn an_empty_screen_has_its_title_hint_and_identity() {
        let plan = plan_of(Content::of(&empty_view(Empty::Nothing)));
        assert_eq!(plan.title.0.lines, ["NOTHING", "PLAYING"]);
        assert!(plan.cut_out.is_some());
        assert!(plan.front.is_none() && plan.artist.is_none());
        assert!(plan.hint.len() > 1, "wrapped into the column");
        for line in plan.hint.iter().flatten() {
            assert!(line.image.width as i32 <= title::COLUMN);
        }
        assert!(plan.identity.is_some());
    }

    #[test]
    fn the_restart_body_is_wider_and_long_names_are_cut() {
        let restart = plan_of(Content::of(&empty_view(Empty::Restart)));
        let widest = restart
            .hint
            .iter()
            .flatten()
            .map(|l| l.image.width as i32)
            .max();
        assert!(widest > Some(title::COLUMN) && widest <= Some(empty::BODY_WIDTH));
        let mut long = empty_view(Empty::Nothing);
        long.player = "n".repeat(200);
        let mut shown = String::new();
        compose(Content::of(&long), &width, &mut |face, size, s| {
            if size == empty::IDENTITY_SIZE {
                shown = s.to_owned();
            }
            raster(face, size, s)
        })
        .unwrap();
        assert!(shown.ends_with('\u{2026}'), "{shown}");
        let room = title::COLUMN - empty::IDENTITY_WORDS as i32;
        let cut = width(Face::Sans, empty::IDENTITY_SIZE, &shown);
        // The room is used up to the last letter that fits.
        assert!(
            cut <= room && cut > room - 2 * empty::IDENTITY_SIZE,
            "{cut}"
        );
    }

    #[test]
    fn a_new_kind_or_server_wants_new_words() {
        let mut stage = Stage::new(Instant::now());
        let mut v = empty_view(Empty::Connecting);
        v.server = String::new();
        assert!(stage.wants(&v).is_some());
        assert!(stage.wants(&v).is_none());
        v.server = "192.0.2.10:8927".into();
        assert!(stage.wants(&v).is_some());
        v.mode = Mode::Brand(Empty::Nothing);
        assert!(stage.wants(&v).is_some());
        // Words the last track left in the view do not matter to an empty screen.
        v.title = "Another".into();
        assert!(stage.wants(&v).is_none());
    }

    #[test]
    fn a_track_s_late_plan_is_dropped_on_an_empty_screen() {
        let mut stage = Stage::new(Instant::now());
        let track = stage.wants(&view(Mode::Playing)).unwrap();
        stage.wants(&empty_view(Empty::Nothing));
        assert!(!stage.accepts(&plan_of(track)));
    }

    #[test]
    fn a_palette_or_state_change_wants_no_new_plan() {
        let mut stage = Stage::new(Instant::now());
        let playing = view(Mode::Playing);
        assert!(stage.wants(&playing).is_some());
        assert!(stage.wants(&playing).is_none(), "asked for once");
        let mut paused = view(Mode::Paused);
        paused.scene = crate::plane::colours::derive(None);
        assert!(stage.wants(&paused).is_none());
    }

    #[test]
    fn a_new_track_or_cover_wants_one() {
        let mut stage = Stage::new(Instant::now());
        let mut v = view(Mode::Playing);
        stage.wants(&v);
        v.track += 1;
        assert!(stage.wants(&v).is_some());
        v.cover = cover_image();
        assert!(stage.wants(&v).is_some());
        v.cover_id += 1;
        assert!(stage.wants(&v).is_some());
        assert!(stage.wants(&v).is_none());
    }

    #[test]
    fn only_the_plan_last_asked_for_is_taken() {
        let mut stage = Stage::new(Instant::now());
        let mut v = view(Mode::Playing);
        let first = stage.wants(&v).unwrap();
        v.track += 1;
        let second = stage.wants(&v).unwrap();
        assert!(!stage.accepts(&plan_of(first)));
        assert!(stage.accepts(&plan_of(second)));
    }

    #[test]
    fn the_plan_keeps_every_line_in_its_column() {
        let mut v = view(Mode::Playing);
        v.title = "word ".repeat(80);
        v.artist = "a".repeat(200);
        v.album = "b".repeat(200);
        v.cover = Cover::Image(Arc::new(Rgba {
            width: 900,
            height: 700,
            data: vec![0; 900 * 700 * 4],
        }));
        let plan = plan_of(Content::of(&v));
        let (fitted, lines) = &plan.title;
        assert!(lines.len() <= title::LINES);
        for line in lines.iter().flatten() {
            assert!(line.image.width as i32 <= title::COLUMN, "{fitted:?}");
        }
        for line in [&plan.artist, &plan.album].into_iter().flatten() {
            assert!(line.image.width as i32 <= title::COLUMN);
        }
        let Some(Front::Cover { image, .. }) = plan.front else {
            panic!("no cover");
        };
        assert_eq!((image.width, image.height), (560, 560));
    }

    #[test]
    fn an_empty_album_makes_no_picture() {
        let mut v = view(Mode::Playing);
        v.album = String::new();
        let plan = plan_of(Content::of(&v));
        assert!(plan.album.is_none());
        assert!(plan.artist.is_some());
    }

    #[test]
    fn a_sleeve_has_the_artist_s_initials_and_their_dots() {
        let mut v = view(Mode::Playing);
        v.cover = Cover::Sleeve;
        let sleeve = |v: &View| match plan_of(Content::of(v)).front {
            Some(Front::Sleeve { initials, zones }) => (initials, zones),
            _ => panic!("no sleeve"),
        };
        let (letters, zones) = sleeve(&v);
        // "The Quays": two letters in the test's font.
        let letters = letters.unwrap();
        assert_eq!(letters.image.width as i32, cover::INITIALS_SIZE);
        assert!(zones == Zones::of(Some((&letters.image, letters.ascent))));
        v.artist = String::new();
        let (letters, zones) = sleeve(&v);
        assert!(letters.is_none() && zones == Zones::of(None));
    }

    #[test]
    fn a_recorded_session_has_a_stage_with_known_beats() {
        use crate::session::Player;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/session");
        let base = Instant::now();
        let mut player = Player::open(&dir, base).unwrap();
        let mut stage = Stage::new(player.at(0.0));
        let mut view = None;
        for ms in (0..21_000_u32).step_by(20) {
            let now = player.at(f64::from(ms));
            let v = player.view(now).unwrap();
            player.listen(now, v.playing);
            stage.step(now, &v, player.facts());
            view = Some(v);
        }
        let view = view.unwrap();
        assert!(idle(&view).is_none() && stage.wants(&view).is_some());
        assert_eq!(pose(view.mode), Pose::Live);
        assert!(
            stage.knowledge.text().starts_with("BEATS KNOWN · 4/4"),
            "{}",
            stage.knowledge.text()
        );
    }

    #[test]
    fn a_recorded_session_kicks_the_floor_and_lights_a_known_one() {
        use crate::react::Intensity;
        use crate::session::Player;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/session");
        for (reaction, reacts) in [(Intensity::Lively, true), (Intensity::Off, false)] {
            let mut player = Player::open(&dir, Instant::now()).unwrap();
            let mut stage = Stage::new(player.at(0.0));
            let (mut kicked, mut lit, mut rose) = (false, false, false);
            for ms in (0..21_000_u32).step_by(20) {
                let now = player.at(f64::from(ms));
                let mut v = player.view(now).unwrap();
                v.beat_reaction = reaction;
                player.listen(now, v.playing);
                stage.step(now, &v, player.facts());
                kicked |= stage.kicks.level() > 0.0;
                lit |= stage.reacting.line.is_some();
                rose |= stage.reacting.heights.iter().any(|&h| h > ridge::MIN);
            }
            assert_eq!(
                (kicked, lit, rose),
                (reacts, reacts, reacts),
                "{reaction:?}"
            );
        }
    }

    #[test]
    fn the_time_is_written_anew_only_when_its_second_changes() {
        let mut slot = (None, String::new());
        assert_eq!(words(&mut slot, 61_000, texts::time), "1:01");
        let made = slot.1.as_ptr();
        assert_eq!(words(&mut slot, 61_999, texts::time), "1:01");
        assert_eq!(slot.1.as_ptr(), made, "the same words are kept");
        assert_eq!(words(&mut slot, 62_000, texts::time), "1:02");
    }

    #[test]
    fn the_knowledge_line_goes_from_fresh_to_rest() {
        let scene = crate::plane::colours::derive(None);
        assert_eq!(line_colour(&scene, 0.0), scene.knowledge);
        assert_eq!(line_colour(&scene, 1.0), scene.knowledge_rest);
    }

    /// A cover with a bright and a dark half, in colour.
    fn cover_image() -> Cover {
        let pixel = |i: usize| {
            if i % 200 < 100 {
                [230, 90, 60, 255]
            } else {
                [20, 60, 90, 255]
            }
        };
        Cover::Image(Arc::new(Rgba {
            width: 200,
            height: 200,
            data: (0..200 * 200).flat_map(pixel).collect(),
        }))
    }

    /// The parts of `plan` as `take` makes them, without textures.
    fn parts_of(plan: Plan) -> Parts {
        let (front, dots) = match plan.front {
            None => (None, None),
            Some(Front::Cover { sky, .. }) => (Some(Stands::Sleeve(None)), Some(Dots::Cover(sky))),
            Some(Front::Sleeve { zones, .. }) => {
                (Some(Stands::Sleeve(None)), Some(Dots::Sleeve(zones)))
            }
        };
        Parts {
            words: Some(Words {
                title: (plan.title.0, Vec::new()),
                cut_out: None,
                hint: Vec::new(),
                identity: None,
            }),
            texts: Some(Texts {
                artist: None,
                album: None,
            }),
            front,
            dots,
        }
    }

    /// Makes what `view` wants, as the worker and `take` do, without textures.
    fn supply(stage: &mut Stage, view: &View) {
        let Some(content) = stage.wants(view) else {
            return;
        };
        let plan = plan_of(content);
        assert!(stage.accepts(&plan));
        stage.wanted = None;
        match plan.subject.clone() {
            Subject::Track(track, art) => stage.next = Some((track, art, parts_of(plan))),
            Subject::Empty(idle) => {
                stage.idle = parts_of(plan).words.map(|words| (idle, words));
            }
        }
        assert!(stage.wants(view).is_none(), "asked for twice");
    }

    /// `stage` with `view` for `ms` at 50 frames a second from `from`; when it ends.
    fn run(stage: &mut Stage, view: &View, from: Instant, ms: u64) -> Instant {
        for at in (20..=ms).step_by(20) {
            supply(stage, view);
            stage.step(from + Duration::from_millis(at), view, None);
        }
        from + Duration::from_millis(ms)
    }

    /// A stage with `view` on it.
    fn standing(view: &View) -> (Stage, Instant) {
        let start = Instant::now();
        let mut stage = Stage::new(start);
        let now = run(&mut stage, view, start, 40);
        assert!(stage.ready(view));
        (stage, now)
    }

    /// The next track after `view`, with a cover of its own.
    fn next_track(view: &View) -> View {
        let mut next = view.clone();
        next.track += 1;
        next.title = "Another one".into();
        next.cover = cover_image();
        next.cover_id += 1;
        next
    }

    fn scene_of(primary: [u8; 3]) -> Scene {
        crate::plane::colours::derive(Some(&crate::status::Colors {
            primary: Some(primary),
            ..Default::default()
        }))
    }

    #[test]
    fn while_the_art_is_awaited_only_the_texts_are_made_and_shown() {
        let mut v = view(Mode::Playing);
        v.cover = cover_image();
        let (mut stage, now) = standing(&v);
        let mut next = next_track(&v);
        next.awaiting = true;
        // Only the texts under the plane: neither the title's pictures nor the cover's.
        let plan = plan_of(stage.wants(&next).unwrap());
        assert!(plan.artist.is_some() && plan.album.is_some());
        assert!(plan.front.is_none() && plan.title.1.is_empty());
        assert!(stage.wants(&next).is_none());
        stage.wanted = None;
        run(&mut stage, &next, now, 400);
        let shown = |stage: &Stage| stage.change.texts() && !stage.change.outdated();
        assert!(shown(&stage) && stage.wants(&next).is_none());
        assert!(stage.title().is_none() && stage.moves().is_none());
        next.awaiting = false;
        let plan = plan_of(stage.wants(&next).unwrap());
        assert!(plan.front.is_some() && !plan.title.1.is_empty());
    }

    #[test]
    fn the_knowledge_line_is_as_new_once_the_next_track_s_texts_show() {
        let mut v = view(Mode::Playing);
        v.cover = cover_image();
        let (mut stage, now) = standing(&v);
        let now = run(&mut stage, &v, now, 10_000);
        assert_eq!(stage.settled, 1.0);
        let mut next = next_track(&v);
        next.awaiting = true;
        let now = run(&mut stage, &next, now, 320);
        assert_eq!(stage.settled, 1.0);
        run(&mut stage, &next, now, 60);
        assert_eq!(stage.settled, 0.0);
    }

    #[test]
    fn a_swap_takes_only_its_part() {
        let mut v = view(Mode::Playing);
        v.cover = cover_image();
        let (mut stage, now) = standing(&v);
        assert!(stage.next.is_none(), "all of it stands");
        let mut next = next_track(&v);
        next.title = "word ".repeat(20);
        let old = stage.shown.words.as_ref().unwrap().title.0.clone();
        // The old ones are still sinking: nothing on the stage has changed.
        let now = run(&mut stage, &next, now, 300);
        assert_eq!(stage.shown.words.as_ref().unwrap().title.0, old);
        let parts = |stage: &Stage| {
            let next = stage.next.as_ref().map(|n| &n.2);
            next.map(|n| (n.words.is_some(), n.front.is_some(), n.dots.is_some()))
        };
        assert_eq!(parts(&stage), Some((true, true, true)));
        // The cover rises, then the title; the dots follow once the old ones are gone.
        let now = run(&mut stage, &next, now, 80);
        assert_eq!(parts(&stage), Some((true, false, true)));
        assert!(!stage.ready(&next));
        let now = run(&mut stage, &next, now, 120);
        assert_eq!(parts(&stage), Some((false, false, false)));
        assert_ne!(stage.shown.words.as_ref().unwrap().title.0, old);
        assert!(stage.ready(&next) && stage.wants(&next).is_none());
        run(&mut stage, &next, now, 1500);
        assert!(stage.next.is_none() && stage.wants(&next).is_none());
    }

    #[test]
    fn a_cover_swapped_in_place_brings_its_own_dots() {
        let mut v = view(Mode::Playing);
        v.cover = Cover::Sleeve;
        let (mut stage, now) = standing(&v);
        let now = run(&mut stage, &v, now, 2_000);
        assert!(matches!(stage.shown.dots, Some(Dots::Sleeve(..))));
        // The late artwork, in the same colours: no circle runs that keeps the change going.
        v.cover = cover_image();
        v.cover_id += 2;
        let now = run(&mut stage, &v, now, 40);
        assert!(stage.change.shows(&Target::of(&v)), "the cover is swapped");
        assert!(matches!(stage.shown.dots, Some(Dots::Sleeve(..))));
        run(&mut stage, &v, now, 3_000);
        assert!(matches!(stage.shown.dots, Some(Dots::Cover(_))));
        assert!(stage.next.is_none() && stage.wants(&v).is_none());
    }

    #[test]
    fn the_cover_and_the_title_sink_below_the_floor_and_come_back() {
        let mut v = view(Mode::Playing);
        v.cover = cover_image();
        let (mut stage, mut now) = standing(&v);
        let next = next_track(&v);
        assert_eq!(stage.moves(), Some(Moves::REST));
        assert_eq!(stage.title().map(|t| t.1), Some(0.0));
        let (mut deepest, mut gone) = ((0.0_f32, 0.0_f32), false);
        for _ in 0..100 {
            now = run(&mut stage, &next, now, 20);
            gone |= stage.title().is_none();
            deepest.0 = deepest.0.max(stage.moves().map_or(0.0, |m| m.sink));
            if let Some((words, sunk)) = stage.title() {
                let fitted = &words.title.0;
                let height = title::pitch(fitted.size) * fitted.lines.len() as f32;
                assert!(sunk <= height + BELOW, "{sunk} of {height}");
            }
            deepest.1 = deepest.1.max(stage.title().map_or(0.0, |t| t.1));
        }
        assert_eq!(deepest.0, cover::SIDE + BELOW, "just out of sight");
        let fitted = &stage.shown.words.as_ref().unwrap().title.0;
        let height = title::pitch(fitted.size) * fitted.lines.len() as f32;
        assert!(gone && deepest.1 > height, "{deepest:?} of {height}");
        assert_eq!(stage.moves(), Some(Moves::REST));
        assert_eq!(stage.title().map(|t| t.1), Some(0.0));
    }

    #[test]
    fn only_a_cover_from_under_the_floor_begins_upright() {
        let mut v = view(Mode::Playing);
        v.cover = Cover::Sleeve;
        let (mut stage, _) = standing(&v);
        let dancing = Moves {
            degrees: 2.0,
            ..Moves::REST
        };
        stage.moves = dancing;
        stage.change(0.02, &v);
        assert_eq!(stage.moves, dancing, "nothing changes");
        // The late artwork takes the sleeve's place in the middle of its dance.
        v.cover = cover_image();
        v.cover_id += 2;
        supply(&mut stage, &v);
        stage.change(0.02, &v);
        assert!(stage.change.shows(&Target::of(&v)));
        assert_eq!(stage.moves, dancing, "in place");
        let next = next_track(&v);
        supply(&mut stage, &next);
        stage.change(0.02, &next);
        assert_eq!(stage.moves, dancing, "it sinks as it stands");
        stage.change(0.5, &next);
        assert_eq!(stage.moves, Moves::REST);
    }

    #[test]
    fn the_empty_screen_s_words_stand_only_for_it_and_without_the_sheet() {
        let nothing = empty_view(Empty::Nothing);
        let (stage, _) = standing(&nothing);
        assert!(idle_words(&stage.idle, Empty::Nothing, 0.0).is_some());
        assert!(
            idle_words(&stage.idle, Empty::Restart, 0.0).is_none(),
            "another screen's"
        );
        assert!(idle_words(&stage.idle, Empty::Nothing, 0.01).is_none());
    }

    #[test]
    fn cover_and_title_sink_as_the_sheet_comes_in() {
        let mut v = view(Mode::Playing);
        v.cover = cover_image();
        let (mut stage, _) = standing(&v);
        let height = {
            let fitted = &stage.shown.words.as_ref().unwrap().title.0;
            title::pitch(fitted.size) * fitted.lines.len() as f32
        };
        stage.aside = 0.5;
        assert_eq!(stage.moves().unwrap().sink, (cover::SIDE + BELOW) / 2.0);
        assert_eq!(stage.title().unwrap().1, (height + BELOW) / 2.0);
        stage.aside = 1.0;
        assert!(stage.moves().unwrap().sink > cover::SIDE);
        assert!(stage.title().unwrap().1 > height);
        stage.aside = 0.0;
        assert_eq!(stage.moves(), Some(Moves::REST));
    }

    #[test]
    fn without_a_splash_the_track_after_an_empty_screen_stands_at_once() {
        let mut v = view(Mode::Playing);
        v.cover = cover_image();
        let (mut stage, now) = standing(&v);
        let nothing = empty_view(Empty::Nothing);
        let now = run(&mut stage, &nothing, now, 400);
        assert_eq!(stage.showing, Some(Empty::Nothing));
        assert!(stage.ready(&nothing) && !stage.ready(&v));
        assert!(stage.shown.words.is_none() && stage.shown.front.is_none());
        // The same track again: made anew, and it stands without a rise.
        run(&mut stage, &v, now, 100);
        assert!(stage.ready(&v) && stage.change.settled());
        assert!(stage.idle.is_none() && stage.showing.is_none());
    }

    /// A stage after its splash, with `view` on it.
    fn after_the_splash(view: &View) -> (Stage, Instant) {
        let start = Instant::now();
        let mut stage = Stage::with_splash(start);
        let now = run(&mut stage, view, start, 2_600);
        assert!(!stage.splashing());
        (stage, now)
    }

    #[test]
    fn playing_to_nothing_sinks_then_shows_the_words() {
        use super::super::change::COVER_SINKS;
        let mut v = view(Mode::Playing);
        v.cover = cover_image();
        let (mut stage, now) = after_the_splash(&v);
        assert!(stage.change.settled());
        let nothing = empty_view(Empty::Nothing);
        let sinks = (COVER_SINKS * 1000.0) as u64;
        let now = run(&mut stage, &nothing, now, sinks - 40);
        assert_eq!(stage.showing, None, "the cover is still on its way down");
        assert_eq!(stage.hints, 0.0, "no hints on the way down");
        assert!(stage.change.cover().is_some_and(|sunk| sunk > 0.0));
        assert_eq!(stage.mode, Mode::Brand(Empty::Nothing));
        assert_eq!(
            stage.rest, 0.0,
            "the resting dots wait for the empty screen"
        );
        let now = run(&mut stage, &nothing, now, 80);
        assert_eq!(stage.showing, Some(Empty::Nothing));
        assert!(stage.shown.front.is_none());
        assert!(stage.rest > 0.0 && stage.rest < 0.25, "{}", stage.rest);
        run(&mut stage, &nothing, now, 440);
        assert_eq!(stage.rest, 1.0, "grown in 450 ms");
    }

    #[test]
    fn nothing_to_playing_keeps_the_words_for_fifty_ms() {
        let nothing = empty_view(Empty::Nothing);
        let (mut stage, now) = after_the_splash(&nothing);
        assert_eq!(stage.showing, Some(Empty::Nothing));
        let mut v = view(Mode::Playing);
        v.cover = cover_image();
        assert_eq!(stage.rest, 1.0);
        let now = run(&mut stage, &v, now, 20);
        assert_eq!(stage.showing, Some(Empty::Nothing));
        assert!(stage.rest < 1.0, "they shrink from the title event");
        let now = run(&mut stage, &v, now, 60);
        assert_eq!(stage.showing, None);
        assert!(
            stage.change.cover().is_some_and(|sunk| sunk > 0.5),
            "it rises"
        );
        assert!(stage.rest > 0.0, "still shrinking on the track's stage");
        run(&mut stage, &v, now, 1_000);
        assert!(stage.change.settled() && stage.idle.is_none());
        assert_eq!(stage.rest, 0.0);
    }

    #[test]
    fn a_frame_of_exactly_fifty_ms_ends_the_words() {
        let nothing = empty_view(Empty::Nothing);
        let (mut stage, now) = after_the_splash(&nothing);
        let mut v = view(Mode::Playing);
        v.cover = cover_image();
        supply(&mut stage, &v);
        stage.step(now + Duration::from_millis(50), &v, None);
        assert_eq!(stage.showing, None);
    }

    #[test]
    fn the_music_s_facts_wait_for_the_track_s_stage() {
        let mut loud = Facts::quiet();
        loud.energy = 0.7;
        let heard = |stage: &mut Stage, v: &View, now: Instant| {
            supply(stage, v);
            stage.step(now, v, Some((loud, None)));
            stage.reacting.energy
        };
        let mut v = view(Mode::Playing);
        v.cover = cover_image();
        let (mut stage, now) = after_the_splash(&v);
        let now = now + Duration::from_millis(20);
        assert_eq!(heard(&mut stage, &v, now), 0.7, "on the track's stage");
        // On the way down to an empty screen, and in the moment its words stay.
        let nothing = empty_view(Empty::Nothing);
        let now = now + Duration::from_millis(20);
        assert_eq!(heard(&mut stage, &nothing, now), 0.0);
        assert_eq!(stage.showing, None);
        let now = run(&mut stage, &nothing, now, 1_000);
        assert_eq!(heard(&mut stage, &v, now + Duration::from_millis(20)), 0.0);
        assert!(stage.showing.is_some());
    }

    #[test]
    fn the_resting_dots_lie_in_the_sky() {
        let nothing = empty_view(Empty::Nothing);
        let (mut stage, _) = standing(&nothing);
        assert_eq!(stage.rest, 1.0);
        stage.lay_sky((&nothing.scene).into());
        let mut dots = Batch::default();
        stage.empty.rest(&mut dots, stage.layout, 1.0);
        let n = dots.vertices().len();
        assert!(n > 0);
        assert_eq!(stage.sky.vertices()[..n], *dots.vertices());
    }

    #[test]
    fn an_empty_screen_with_nothing_before_stands_with_all_its_dots() {
        let nothing = empty_view(Empty::Nothing);
        let start = Instant::now();
        let mut stage = Stage::new(start);
        run(&mut stage, &nothing, start, 20);
        assert_eq!(stage.showing, Some(Empty::Nothing));
        assert_eq!(stage.rest, 1.0);
    }

    #[test]
    fn empty_to_empty_is_still_a_cut() {
        let (mut stage, now) = after_the_splash(&empty_view(Empty::Nothing));
        run(&mut stage, &empty_view(Empty::Connecting), now, 20);
        assert_eq!(stage.showing, Some(Empty::Connecting));
    }

    #[test]
    fn a_track_back_soon_never_shows_the_empty_words() {
        let mut v = view(Mode::Playing);
        v.cover = cover_image();
        let (mut stage, now) = after_the_splash(&v);
        let nothing = empty_view(Empty::Nothing);
        let mut now = now;
        for _ in 0..10 {
            now = run(&mut stage, &nothing, now, 20);
            assert_eq!(stage.showing, None);
            assert_eq!(stage.rest, 0.0);
        }
        for _ in 0..60 {
            now = run(&mut stage, &v, now, 20);
            assert_eq!(stage.showing, None);
        }
        assert!(stage.change.settled() && stage.ready(&v));
    }

    #[test]
    fn nothing_during_the_splash_ends_on_the_empty_screen() {
        let mut v = view(Mode::Playing);
        v.cover = cover_image();
        let start = Instant::now();
        let mut stage = Stage::with_splash(start);
        let now = run(&mut stage, &v, start, 1_000);
        let nothing = empty_view(Empty::Nothing);
        run(&mut stage, &nothing, now, 1_600);
        assert!(!stage.splashing());
        assert_eq!(stage.showing, Some(Empty::Nothing));
        assert_eq!(stage.change.scenes(), (&without_track(), &without_track()));
    }

    #[test]
    fn the_mode_stays_playing_until_the_change_ends() {
        use Mode::{Offline, Paused, Playing};
        assert_eq!(held_mode(false, Playing, Paused), Playing);
        assert_eq!(held_mode(true, Playing, Paused), Paused);
        assert_eq!(held_mode(false, Playing, Offline), Offline);
        assert_eq!(held_mode(false, Paused, Playing), Playing);
        assert_eq!(held_mode(false, Paused, Paused), Paused);
        let mut v = view(Playing);
        v.cover = cover_image();
        let (mut stage, now) = standing(&v);
        let mut next = next_track(&v);
        let now = run(&mut stage, &next, now, 100);
        next.mode = Paused;
        let now = run(&mut stage, &next, now, 100);
        assert_eq!(stage.mode, Playing);
        run(&mut stage, &next, now, 2000);
        assert_eq!(stage.mode, Paused);
    }

    #[test]
    fn the_circle_grows_around_the_figure_and_ends() {
        let mut v = view(Mode::Playing);
        v.cover = cover_image();
        v.scene = scene_of([200, 40, 40]);
        let (mut stage, now) = standing(&v);
        assert_eq!(stage.circle().radius, 0.0);
        v.scene = scene_of([40, 80, 220]);
        let now = run(&mut stage, &v, now, 200);
        let circle = stage.circle();
        assert!(circle.radius > 100.0 && circle.radius < 1000.0);
        let field = stage.layout.figure();
        assert_eq!(circle.centre, (field.x, field.plane));
        run(&mut stage, &v, now, 600);
        assert_eq!(stage.circle().radius, 0.0);
    }

    fn dots_of(sky: &Sky, layout: Layout, grow: f32, side: Side) -> Vec<crate::batch::Vertex> {
        let mut batch = Batch::default();
        sky.draw(&mut batch, layout, &Swell::new(), grow, side);
        batch.vertices().to_vec()
    }

    #[test]
    fn the_sky_holds_the_dots_of_the_cover_or_of_the_sleeve() {
        let mut v = view(Mode::Playing);
        v.cover = cover_image();
        let mut empty = Stage::new(Instant::now());
        empty.lay_sky((&v.scene).into());
        let mut figure = Batch::default();
        let scene = Scenes::from(&v.scene);
        empty
            .figure
            .cut_out(&mut figure, empty.layout.figure(), scene);
        assert_eq!(
            empty.sky.vertices(),
            figure.vertices(),
            "no cover yet, no dots"
        );
        let (mut stage, _) = standing(&v);
        stage.lay_sky((&v.scene).into());
        let Some(Dots::Cover(sky)) = &stage.shown.dots else {
            panic!("the cover's dots");
        };
        let own = dots_of(sky, stage.layout, 1.0, Side::Both);
        assert_eq!(stage.sky.vertices()[..own.len()], own);
        // The sleeve's, in the scene's colours: in a circle each side has its own.
        v.cover = Cover::Sleeve;
        let (mut stage, _) = standing(&v);
        let Some(Dots::Sleeve(zones)) = &stage.shown.dots else {
            panic!("the sleeve's dots");
        };
        let zones = zones.clone();
        let (old, new) = (scene_of([200, 40, 40]), scene_of([40, 80, 220]));
        let dots = |scene: &Scene, side| {
            let sky = Sky::sleeve(&zones, sleeve_colours(scene));
            dots_of(&sky, stage.layout, 1.0, side)
        };
        let (alone, outside, inside) = (
            dots(&old, Side::Both),
            dots(&old, Side::Old),
            dots(&new, Side::New),
        );
        let after = dots(&new, Side::Both);
        stage.lay_sky((&old).into());
        assert_eq!(stage.sky.vertices()[..alone.len()], alone);
        let both = Scenes {
            old: &old,
            new: &new,
        };
        stage.lay_sky(both);
        let n = outside.len();
        assert_eq!(stage.sky.vertices()[..n], outside);
        assert_eq!(stage.sky.vertices()[n..n + inside.len()], inside);
        stage.lay_sky((&new).into());
        assert_eq!(stage.sky.vertices()[..after.len()], after);
        // Marked, to see that the next frame does not make them again.
        let marked = Sky::sleeve(&zones, sleeve_colours(&old));
        stage.sleeves[0].as_mut().unwrap().1 = marked;
        stage.lay_sky((&new).into());
        assert_eq!(stage.sky.vertices()[..alone.len()], alone);
    }

    #[test]
    fn the_plan_brings_the_cover_s_dots_and_the_title_s_cut_out() {
        let mut v = view(Mode::Playing);
        v.title = "Low tide at the harbour".into();
        v.cover = cover_image();
        let plan = plan_of(Content::of(&v));
        let Cover::Image(image) = &v.cover else {
            unreachable!()
        };
        let Some(Front::Cover { sky, .. }) = &plan.front else {
            panic!("no cover");
        };
        assert!(*sky == Sky::of(image));
        let cut = plan.cut_out.unwrap();
        let (fitted, lines) = &plan.title;
        assert!(lines.len() > 1);
        // The test's letters fill their lines: from the first line's top to the last one's bottom.
        let size = fitted.size as f32;
        let first = title::baselines(Layout::at(0.0), fitted).next().unwrap();
        let top = first - PLANE - size * 0.8;
        let bottom = size * 0.2;
        let around = |a: f32, b: f32| (a - b).abs() <= cutout::CLEAR + 2.0;
        assert!(cut.top < top && around(cut.top, top), "{} {top}", cut.top);
        let end = cut.top + cut.image.height as f32;
        assert!(end > bottom && around(end, bottom), "{end} {bottom}");
        assert!(cut.left < 0.0 && around(cut.left, 0.0));
        v.title = String::new();
        v.cover = Cover::Sleeve;
        let plan = plan_of(Content::of(&v));
        assert!(plan.cut_out.is_none());
    }

    #[test]
    fn the_sleeve_has_the_track_s_hue_at_its_own_brightnesses() {
        let colours = crate::status::Colors {
            primary: Some([200, 40, 40]),
            ..Default::default()
        };
        let [field, wedge, letters] =
            sleeve_colours(&crate::plane::colours::derive(Some(&colours)));
        for (colour, y) in [
            (field, cover::SLEEVE_Y),
            (wedge, cover::WEDGE_Y),
            (letters, colours::TEXT_Y),
        ] {
            assert!(
                (crate::palette::luma(colour) - y).abs() < 1.5,
                "{colour:?} for {y}"
            );
            assert!(colour[0] > colour[1] && colour[0] > colour[2], "{colour:?}");
        }
    }

    #[test]
    fn no_dot_comes_near_the_cover_or_the_figure() {
        use crate::batch::tests::top;
        let mut v = view(Mode::Playing);
        v.cover = cover_image();
        let (mut stage, _) = standing(&v);
        let [r, g, b] = v.scene.sky;
        let free = |at, sky: &Batch| top(sky, at).is_none_or(|c| c == [r, g, b, 255]);
        for (dx, dy) in [(0.0, 0.0), (32.0, 12.0), (-32.0, -12.0), (32.0, -12.0)] {
            stage.layout = Layout { dx, dy };
            stage.lay_sky((&v.scene).into());
            let cover = cover::rect(stage.layout);
            for i in 0..=80 {
                let along = i as f32 * 7.0;
                let (left, right) = (cover.x - 6.0, cover.x + cover.w + 6.0);
                for at in [
                    (left, cover.y + along),
                    (right, cover.y + along),
                    (cover.x + along, cover.y - 6.0),
                    (cover.x + along, cover.y + along),
                ] {
                    assert!(free(at, &stage.sky), "{at:?} at {dx}, {dy}");
                }
            }
            // The T: 5 px past either end of its bar and beside the stem's sides.
            let field = stage.layout.figure();
            let mut own = Batch::default();
            stage.figure.draw(&mut own, field, &v.scene);
            let mut seen = 0;
            for (x, y) in crate::batch::tests::grid((field.x, field.plane - 20.0), 180.0, 6.0) {
                if y < field.plane && top(&own, (x, y)).is_some() {
                    seen += 1;
                    for at in [(x - 5.0, y), (x + 5.0, y), (x, y - 5.0)] {
                        assert!(free(at, &stage.sky), "{at:?} at {dx}, {dy}");
                    }
                }
            }
            assert!(seen > 20, "the figure rises above the plane");
        }
    }

    #[test]
    fn frame_zero_is_the_logo_alone() {
        use super::super::figure::Field;
        use super::super::splash::START_PLANE;
        let now = Instant::now();
        let mut stage = Stage::with_splash(now);
        stage.step(now, &empty_view(Empty::Waiting), None);
        assert!(stage.splashing());
        let field = Field {
            x: CENTRE,
            plane: START_PLANE,
            ..Layout::at(0.0).figure()
        };
        assert_eq!(stage.layout().figure(), field);
        let drawn = |figure: &Figure| {
            let mut batch = Batch::default();
            figure.draw(&mut batch, field, &without_track());
            batch.vertices().to_vec()
        };
        assert_eq!(drawn(&stage.figure), drawn(&Figure::logo()));
        let splash = stage.splash.expect("a splash");
        assert!(splash.line(stage.layout()).is_none() && splash.floor(stage.layout()).is_none());
        assert_eq!(splash.front(), 0.0);
    }

    #[test]
    fn the_splash_holds_the_track_until_it_ends() {
        use super::super::splash::ENDS;
        let mut v = view(Mode::Playing);
        v.cover = cover_image();
        let start = Instant::now();
        let mut stage = Stage::with_splash(start);
        let end = (ENDS * 1000.0) as u64;
        let now = run(&mut stage, &v, start, end - 20);
        assert!(stage.splashing());
        assert!(!stage.change.texts() && stage.change.cover().is_none());
        run(&mut stage, &v, now, 100);
        assert!(!stage.splashing());
        assert!(stage.change.texts() && stage.change.cover().is_some());
    }

    #[test]
    fn a_skip_cuts_to_the_end() {
        let start = Instant::now();
        let mut stage = Stage::with_splash(start);
        let nothing = empty_view(Empty::Nothing);
        let now = run(&mut stage, &nothing, start, 200);
        stage.skip(&nothing);
        run(&mut stage, &nothing, now, 20);
        assert!(!stage.splashing());
        assert_eq!(stage.layout().plane(), Layout::at(0.22).plane());
        let mut a = Batch::default();
        stage
            .figure
            .draw(&mut a, stage.layout().figure(), &without_track());
        let mut b = Batch::default();
        Figure::logo().draw(&mut b, stage.layout().figure(), &without_track());
        assert_eq!(a.vertices(), b.vertices(), "the logo at once");
    }

    #[test]
    fn the_splash_plays_once() {
        let start = Instant::now();
        let mut stage = Stage::with_splash(start);
        let nothing = empty_view(Empty::Nothing);
        let now = run(&mut stage, &nothing, start, 2_000);
        assert!(!stage.splashing());
        stage.touch();
        run(&mut stage, &nothing, now + Duration::from_secs(10), 100);
        assert!(!stage.splashing());
    }

    #[test]
    fn the_figure_flies_the_splash_until_it_ends_or_lands_on_an_empty_screen() {
        use super::super::splash::{ENDS, LANDS};
        let at = |u: f32| {
            let mut splash = Splash::new();
            splash.step(u);
            Some(splash)
        };
        let early = (LANDS / 2.0, true);
        let landed = ((LANDS + ENDS) / 2.0, true);
        let over = (ENDS + 0.1, false);
        let cases = [
            (early, true, Pose::Splash),
            ((early.0, false), false, Pose::Splash),
            (landed, true, Pose::Logo),
            ((landed.0, false), false, Pose::Splash),
            (over, false, Pose::Live),
        ];
        for ((u, _), empty, want) in cases {
            let mode = if empty {
                Mode::Brand(Empty::Nothing)
            } else {
                Mode::Playing
            };
            assert_eq!(figure_pose(at(u), empty, mode), want, "{u} {empty}");
        }
        assert_eq!(figure_pose(None, false, Mode::Paused), Pose::Rest);
    }

    #[test]
    fn the_splash_stage_s_figure_flies_the_splash() {
        let start = Instant::now();
        let mut stage = Stage::with_splash(start);
        let mut figure = Figure::splash();
        let nothing = empty_view(Empty::Nothing);
        let quiet = Facts::quiet();
        for ms in (0..=600).step_by(20) {
            let now = start + Duration::from_millis(ms);
            stage.step(now, &nothing, None);
            figure.step(now, &quiet, None, 1.0, Pose::Splash);
        }
        let drawn = |figure: &Figure| {
            let mut batch = Batch::default();
            figure.draw(&mut batch, Layout::at(0.0).figure(), &without_track());
            batch.vertices().to_vec()
        };
        assert_eq!(drawn(&stage.figure), drawn(&figure));
    }
}
