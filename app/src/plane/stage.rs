//! The stage of a track: what its elements need made ahead (the cover and the lines of text, on
//! the worker), the textures of the track on screen, the figure and the knowledge line, and the
//! frame in the order of the design: sky with its cut-outs, ridge, cover, title, floor with what
//! moves on it, texts, figure.

use std::time::Instant;

use super::colours::{without_track, Scene};
use super::cover::{Groove, Moves};
use super::cutout::{self, CutOut};
use super::dim::{Dim, Light};
use super::empty;
use super::empty_draw::{self, EmptyScreen};
use super::figure::{Figure, Pose};
use super::floor::Kicks;
use super::hand::Landing;
use super::knowledge::Knowledge;
use super::layout::{Layout, PLANE};
use super::legend::Visit;
use super::mist::{Burst, Mist};
use super::sky::Sky;
use super::texts::Mark;
use super::title::{self, Fitted};
use super::wave::Swell;
use super::{cover, floor, ridge, texts};
use crate::art;
use crate::bar::Place;
use crate::batch::Batch;
use crate::colours::DANGER;
use crate::draw::{tint, Rect, Renderer, Texture};
use crate::label::Label;
use crate::layers::Layer;
use crate::music::{Facts, Source};
use crate::palette::{mix, scale, set_luma};
use crate::pixels::Rgba;
use crate::react::BANDS;
use crate::screen::{Cover, Empty, Mode, View};
use crate::text::{Face, Fonts};
use crate::wrap;

/// Where the intro's figure lands (left, top, side), the colours it settles into and the alpha its
/// stroke ends at.
pub type FigureTarget = ((f32, f32, f32), [u8; 3], [u8; 3], f32);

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

/// What the worker makes pictures of: a track's words and its cover, or an empty screen's words.
#[derive(Clone)]
pub struct Content {
    /// The empty screen; `None` for a track.
    pub empty: Option<Idle>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover: Cover,
    pub cover_id: u64,
}

impl Content {
    /// The content `view` shows.
    pub fn of(view: &View) -> Self {
        match idle(view) {
            Some(idle) => Self {
                title: empty::copy(idle.kind, &idle.server, &idle.player)
                    .title
                    .to_owned(),
                empty: Some(idle),
                artist: String::new(),
                album: String::new(),
                cover: Cover::Sleeve,
                cover_id: 0,
            },
            None => Self {
                empty: None,
                title: view.title.clone(),
                artist: view.artist.clone(),
                album: view.album.clone(),
                cover: view.cover.clone(),
                cover_id: view.cover_id,
            },
        }
    }

    /// Whether `view` shows this content: the same words and the same cover.
    fn shown_by(&self, view: &View) -> bool {
        self.words_of(view) && (self.empty.is_some() || self.cover_id == view.cover_id)
    }

    /// Whether these words are drawn for `view`, also while its new ones are on the way.
    fn drawn_for(&self, view: &View) -> bool {
        match idle(view) {
            Some(idle) => self.empty.as_ref().is_some_and(|e| e.kind == idle.kind),
            None => self.words_of(view),
        }
    }

    fn words_of(&self, view: &View) -> bool {
        let idle = idle(view);
        self.empty == idle
            && (idle.is_some()
                || (self.title == view.title
                    && self.artist == view.artist
                    && self.album == view.album))
    }

    fn same(&self, other: &Content) -> bool {
        (&self.empty, &self.title, &self.artist, &self.album)
            == (&other.empty, &other.title, &other.artist, &other.album)
            && self.cover_id == other.cover_id
    }
}

/// A line of text in white and how far its baseline lies below its top.
pub struct Line {
    pub image: Rgba,
    pub ascent: f32,
}

/// The pictures of one content, made on the worker.
pub struct Plan {
    pub content: Content,
    /// The cover at its size; `None` for the sleeve.
    pub cover: Option<Rgba>,
    /// The cover's dots; `None` for the sleeve, whose colours are the scene's.
    pub sky: Option<Sky>,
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
    let (cover, sky) = match &content.cover {
        Cover::Image(image) => (
            Some(art::downscale(image, cover::SIDE as u32)),
            Some(Sky::of(image)),
        ),
        Cover::Sleeve => (None, None),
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
    if let Some(idle) = &content.empty {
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
        content,
        cover,
        sky,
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
    pub(super) fn draw(&self, renderer: &Renderer, (x, y): (f32, f32), colour: [u8; 3]) {
        let rect = Rect {
            x,
            y: y - self.ascent,
            w: self.texture.width as f32,
            h: self.texture.height as f32,
        };
        renderer.draw(&self.texture, rect, tint(colour, 1.0));
    }
}

/// The textures of the content on screen.
pub(super) struct Shown {
    content: Content,
    cover: Option<Texture>,
    sky: Option<Sky>,
    pub(super) title: (Fitted, Vec<Option<Text>>),
    /// The title's cut-out and its place, from the title's left edge and the plane.
    pub(super) cut_out: Option<(Texture, f32, f32)>,
    artist: Option<Text>,
    album: Option<Text>,
    pub(super) hint: Vec<Option<Text>>,
    pub(super) identity: Option<Text>,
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

pub struct Stage {
    /// The drift counts from here.
    origin: Instant,
    /// Since then, at this frame.
    seconds: f32,
    visit: Visit,
    empty: EmptyScreen,
    layout: Layout,
    shown: Option<Shown>,
    /// The content the worker was last asked for, until its plan is taken.
    wanted: Option<Content>,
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
    /// The sleeve's dots and the two colours they were made for.
    sleeve: Option<([[u8; 3]; 2], Sky)>,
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
            visit: Visit::default(),
            empty: EmptyScreen::new(),
            layout: Layout::at(0.0),
            shown: None,
            wanted: None,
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
            sleeve: None,
            sky: Batch::default(),
            ridge: Batch::default(),
            back: Batch::default(),
            floor: Batch::default(),
            front: Batch::default(),
            fog: Batch::default(),
        }
    }

    /// The content `view` needs pictures for, once: neither on screen nor asked for already.
    pub fn wants(&mut self, view: &View) -> Option<Content> {
        if self.ready(view) {
            // Back to what is on screen: a plan on its way is not wanted any more.
            self.wanted = None;
            return None;
        }
        if self.wanted.as_ref().is_some_and(|w| w.shown_by(view)) {
            return None;
        }
        let content = Content::of(view);
        self.wanted = Some(content.clone());
        Some(content)
    }

    /// Whether `plan` is the one last asked for; an older one is dropped.
    fn accepts(&self, plan: &Plan) -> bool {
        self.wanted.as_ref().is_some_and(|w| w.same(&plan.content))
    }

    /// Uploads `plan` and shows it at once, if it is the newest.
    pub fn take(&mut self, renderer: &Renderer, plan: Plan) {
        if !self.accepts(&plan) {
            return;
        }
        self.wanted = None;
        let (fitted, lines) = plan.title;
        self.shown = Some(Shown {
            content: plan.content,
            cover: plan.cover.map(|image| renderer.upload(&image)),
            sky: plan.sky,
            cut_out: plan
                .cut_out
                .map(|cut| (renderer.upload(&cut.image), cut.left, cut.top)),
            title: (
                fitted,
                lines.into_iter().map(|l| Text::of(renderer, l)).collect(),
            ),
            artist: Text::of(renderer, plan.artist),
            album: Text::of(renderer, plan.album),
            hint: plan
                .hint
                .into_iter()
                .map(|l| Text::of(renderer, l))
                .collect(),
            identity: Text::of(renderer, plan.identity),
        });
    }

    /// Whether everything `view` shows is on the stage.
    pub fn ready(&self, view: &View) -> bool {
        self.shown
            .as_ref()
            .is_some_and(|s| s.content.shown_by(view))
    }

    /// On to `now`.
    pub fn step(&mut self, now: Instant, view: &View, facts: Option<(Facts, Option<Place>)>) {
        let dt = self.last.map_or(0.0, |last| {
            now.saturating_duration_since(last).as_secs_f32()
        });
        self.last = Some(now);
        self.seconds = now.saturating_duration_since(self.origin).as_secs_f32();
        self.layout = Layout::at(self.seconds);
        // Nothing plays on an empty screen, whatever is left of the music's facts.
        let facts = facts.filter(|_| idle(view).is_none());
        let gain = view.beat_reaction.gain();
        let mut landing = None;
        if let Some((facts, place)) = &facts {
            landing = self.figure.step(now, facts, *place, gain, pose(view.mode));
            let playing = matches!(view.mode, Mode::Playing);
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
        self.settled = self.knowledge.step(dt, view.mode, facts.as_ref()).1;
        self.light = self.dim.step(dt, view.mode);
    }

    /// Input: whether it woke the screen from a long pause.
    pub fn touch(&mut self) -> bool {
        self.dim.touch()
    }

    /// Whether the screen rests after a long pause.
    pub fn asleep(&self) -> bool {
        self.dim.asleep()
    }

    /// In `mode` as if that many seconds without input had passed, for a still.
    pub fn quiet_for(&mut self, seconds: f32, mode: Mode) {
        self.light = self.dim.quiet_for(seconds, mode);
    }

    /// Where the stage stands in this frame.
    pub fn layout(&self) -> Layout {
        self.layout
    }

    /// How the cover stands this frame: its dance, sunk when the link is lost.
    fn moves(&self) -> Moves {
        sunk(self.moves, self.light)
    }

    /// Where the old intro's figure lands: the new figure's logo square, in its colours.
    pub fn flight_target(&self, view: &View) -> FigureTarget {
        let field = self.layout.figure();
        let side = 100.0 * field.unit;
        let scene = match view.mode {
            Mode::Brand(_) => without_track(),
            Mode::Playing | Mode::Paused | Mode::Offline => view.scene,
        };
        let left = field.x - side / 2.0;
        let top = field.plane - 25.0 * field.unit;
        ((left, top, side), scene.t, scene.hand_low, 1.0)
    }

    /// The frame. `figure` false leaves the figure out (the old intro's flight is on its way);
    /// `hints` false leaves out an empty screen's key hints (the controls or Settings are up).
    pub fn draw(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        view: &View,
        figure: bool,
        hints: bool,
    ) -> Result<(), String> {
        let kind = match view.mode {
            Mode::Brand(kind) => Some(kind),
            _ => None,
        };
        // Told of every frame, so that a screen that comes back shows its hints again.
        let fresh = self.visit.shows(kind, self.seconds);
        if let Some(kind) = kind {
            let frame = empty_draw::Frame {
                kind,
                layout: self.layout,
                seconds: self.seconds,
                shown: self.shown.as_ref().filter(|s| s.content.drawn_for(view)),
                figure,
                hints: hints && fresh,
            };
            return self.empty.draw(renderer, fonts, &frame);
        }
        let (scene, layout, light) = (&view.scene, self.layout, self.light);
        // Paused or offline, each part is drawn darker: an opaque multiply, never alpha.
        let dim = |factor: f32| renderer.set_veil(1.0 - factor);
        renderer.clear(scale(scene.sky, light.sky));
        dim(light.sky);
        let dots = renderer.layer(Layer::Sky);
        if dots {
            self.lay_sky(view, figure);
            renderer.batch(&self.sky);
        }
        let shown = self.shown.as_ref().filter(|s| s.content.words_of(view));
        let cut_out = shown.and_then(|s| s.cut_out.as_ref()).filter(|_| dots);
        if let Some((texture, left, top)) = cut_out {
            let rect = Rect {
                x: layout.x(title::X) + left,
                y: layout.plane() + top,
                w: texture.width as f32,
                h: texture.height as f32,
            };
            renderer.draw(texture, rect, tint(scene.sky, 1.0));
        }
        let kick = self.kicks.level();
        dim(light.floor);
        if renderer.layer(Layer::Ridge) {
            let outline = ridge::outline(layout, &self.reacting.heights);
            self.ridge.clear();
            self.ridge
                .polygon(&outline, 0.0, tint(ridge::colour(scene, kick), 1.0));
            renderer.batch(&self.ridge);
        }
        dim(light.cover);
        self.draw_cover(renderer, view);
        let shown = self.shown.as_ref().filter(|s| s.content.words_of(view));
        dim(light.text);
        if let (Some(shown), true) = (shown, renderer.layer(Layer::Title)) {
            let (fitted, lines) = &shown.title;
            let x = layout.x(title::X);
            for (line, y) in lines.iter().zip(title::baselines(layout, fitted)) {
                if let Some(line) = line {
                    line.draw(
                        renderer,
                        (x, y),
                        mix(scene.title, scene.title_tick, self.tick),
                    );
                }
            }
        }
        dim(light.floor);
        if renderer.layer(Layer::Floor) {
            let (whole, played) = floor::rects(layout, view.progress);
            let (flat, lit) = floor::colours(scene, kick);
            self.floor.clear();
            self.floor.rect(whole, 0.0, tint(flat, 1.0));
            if played.w > 0.0 {
                self.floor.rect(played, 0.0, tint(lit, 1.0));
            }
            for runner in self.kicks.runners(layout) {
                self.floor.rect(runner, 0.0, tint(scene.t, 1.0));
            }
            let reacting = &self.reacting;
            let hand = tint(scene.hand(reacting.energy), 1.0);
            for marker in reacting.markers.iter().flatten() {
                let r = marker.h / 2.0;
                let y = marker.y + r;
                let (a, b) = ((marker.x + r, y), (marker.x + marker.w - r, y));
                self.floor.capsule(a, b, r, 0.0, hand);
            }
            if let Some(line) = reacting.line {
                self.floor.rect(line, 0.0, tint(scene.known, 1.0));
            }
            renderer.batch(&self.floor);
        }
        dim(light.text);
        if renderer.layer(Layer::Texts) {
            let mark = texts::mark(view.mode);
            let at = texts::places(layout).knowledge;
            let colour = line_colour(scene, self.settled);
            draw_mark(&mut self.back, renderer, (at, colour, light.text), mark);
            let line = (self.knowledge.text(), self.settled, mark);
            draw_texts(
                &mut self.labels,
                (renderer, fonts),
                view,
                (layout, shown.is_some()),
                line,
            )?;
            if let Some(shown) = shown {
                let places = texts::places(layout);
                if let Some(artist) = &shown.artist {
                    artist.draw(renderer, places.artist, scene.artist);
                }
                if let Some(album) = &shown.album {
                    album.draw(renderer, places.album, scene.album);
                }
            }
        }
        dim(light.figure);
        if figure && renderer.layer(Layer::Figure) {
            self.front.clear();
            self.figure.draw(&mut self.front, layout.figure(), scene);
            renderer.batch(&self.front);
        }
        if renderer.layer(Layer::Mist) {
            self.fog.clear();
            self.mist.draw(&mut self.fog, layout, scene, self.energy);
            renderer.batch(&self.fog);
        }
        renderer.set_veil(0.0);
        Ok(())
    }

    /// Puts the sky's dots into its batch, and over them the cut-outs around the cover and, where
    /// it is drawn, the figure.
    fn lay_sky(&mut self, view: &View, figure: bool) {
        let content = self.shown.as_ref().map(|s| &s.content);
        self.sky.clear();
        match pick_dots(content, view) {
            Pick::Nothing => {}
            Pick::Shown => {
                if let Some(sky) = self.shown.as_ref().and_then(|s| s.sky.as_ref()) {
                    sky.draw(&mut self.sky, self.layout, &self.swell);
                }
            }
            Pick::Sleeve => {
                let colours = sleeve_colours(&view.scene);
                if self
                    .sleeve
                    .as_ref()
                    .is_none_or(|(made, _)| *made != colours)
                {
                    let [field, wedge] = colours;
                    self.sleeve = Some((colours, Sky::sleeve(field, wedge)));
                }
                if let Some((_, sky)) = &self.sleeve {
                    sky.draw(&mut self.sky, self.layout, &self.swell);
                }
            }
        }
        if pick_cover(content, view) != Pick::Nothing {
            let moves = self.moves();
            cover::cut_out(
                &mut self.sky,
                self.layout,
                &moves,
                tint(view.scene.sky, 1.0),
            );
        }
        if figure {
            let field = self.layout.figure();
            self.figure.cut_out(&mut self.sky, field, &view.scene);
        }
    }

    /// The cover of `view`, or its sleeve.
    fn draw_cover(&mut self, renderer: &Renderer, view: &View) {
        if !renderer.layer(Layer::Cover) {
            return;
        }
        let shown = self.shown.as_ref();
        let moves = self.moves();
        let pick = pick_cover(shown.map(|s| &s.content), view);
        match pick {
            Pick::Nothing => {}
            Pick::Shown => {
                if let Some(texture) = shown.and_then(|s| s.cover.as_ref()) {
                    let (rect, pivot, degrees) = cover::placed(self.layout, &moves);
                    renderer.draw_tilted(texture, rect, (pivot, degrees), [1.0; 4]);
                }
            }
            Pick::Sleeve => {
                let (field, wedge) = cover::sleeve(self.layout, &moves);
                let [flat, rising] = sleeve_colours(&view.scene).map(|c| tint(c, 1.0));
                self.back.clear();
                self.back.polygon(&field, 0.0, flat);
                self.back.polygon(&wedge, 0.0, rising);
                renderer.batch(&self.back);
            }
        }
        // The hat lights the cover, never the sky where none stands yet.
        let band = cover::band(self.layout, &moves).filter(|_| pick != Pick::Nothing);
        if let Some(band) = band {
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
    (at, colour, text): (texts::At, [u8; 3], f32),
    mark: Option<Mark>,
) {
    batch.clear();
    match mark {
        None => return,
        Some(Mark::Pause) => {
            for bar in texts::bars(at) {
                batch.rect(bar, 0.0, tint(colour, 1.0));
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

/// Time, total and the knowledge line (its words and how far they settled); the time only once
/// the track's words are on screen.
fn draw_texts(
    labels: &mut Labels,
    (renderer, fonts): (&Renderer, &Fonts),
    view: &View,
    (layout, shown): (Layout, bool),
    (line, settled, mark): (&str, f32, Option<Mark>),
) -> Result<(), String> {
    let scene = &view.scene;
    let places = texts::places(layout);
    let [time_words, total_words] = &mut labels.words;
    if let (Some(position), true) = (view.position_ms, shown) {
        let time = words(time_words, position, texts::time);
        labels.time.set_face(
            renderer,
            fonts,
            Face::Display,
            texts::TIME_SIZE,
            time,
            scene.artist,
        )?;
        let end = put(
            renderer,
            (fonts, &mut labels.ascents[0]),
            &labels.time,
            Face::Display,
            places.time,
        );
        if let Some(duration) = view.duration_ms {
            let total = words(total_words, duration, texts::total);
            labels
                .total
                .set(renderer, fonts, texts::TOTAL_SIZE, total, scene.album)?;
            let at = (end + texts::TOTAL_GAP, places.time.1);
            put(
                renderer,
                (fonts, &mut labels.ascents[1]),
                &labels.total,
                Face::Sans,
                at,
            );
        }
    }
    labels.line.set_tracked(
        renderer,
        fonts,
        Face::Sans,
        texts::KNOWLEDGE_SIZE,
        texts::tracking(),
        line,
        line_colour(scene, settled),
    )?;
    put(
        renderer,
        (fonts, &mut labels.ascents[2]),
        &labels.line,
        Face::Sans,
        texts::words_at(places.knowledge, mark),
    );
    Ok(())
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

/// The figure conducts while a track plays and rests otherwise.
fn pose(mode: Mode) -> Pose {
    match mode {
        Mode::Playing => Pose::Live,
        Mode::Paused | Mode::Offline | Mode::Brand(_) => Pose::Rest,
    }
}

/// What stands where the cover goes.
#[derive(Debug, PartialEq)]
enum Pick {
    /// The picture of the content on the stage.
    Shown,
    Sleeve,
    Nothing,
}

/// The cover to draw for `view` while `shown` is on the stage: the shown picture as long as it is
/// this track's or its successor is not made yet (the words still match), so a new cover replaces
/// the old one without a gap; else the sleeve if the view has one.
fn pick_cover(shown: Option<&Content>, view: &View) -> Pick {
    // An empty screen's words have no cover.
    let shown = shown.filter(|c| c.empty.is_none());
    match (shown, &view.cover) {
        (Some(c), _) if c.cover_id == view.cover_id || c.words_of(view) => match c.cover {
            Cover::Image(_) => Pick::Shown,
            Cover::Sleeve => Pick::Sleeve,
        },
        (_, Cover::Sleeve) => Pick::Sleeve,
        (_, Cover::Image(_)) => Pick::Nothing,
    }
}

/// Whose dots fill the sky: those of what stands where the cover goes; while nothing stands there
/// (the next cover is not made yet) the old ones stay, so that the sky does not go dark and back.
fn pick_dots(shown: Option<&Content>, view: &View) -> Pick {
    let shown = shown.filter(|c| c.empty.is_none());
    match (pick_cover(shown, view), shown.map(|c| &c.cover)) {
        (Pick::Nothing, Some(Cover::Image(_))) => Pick::Shown,
        (Pick::Nothing, Some(Cover::Sleeve)) => Pick::Sleeve,
        (pick, _) => pick,
    }
}

/// The sleeve's field and wedge in the track's colours.
fn sleeve_colours(scene: &Scene) -> [[u8; 3]; 2] {
    [cover::SLEEVE_Y, cover::WEDGE_Y].map(|y| set_luma(scene.floor_played, y))
}

/// The knowledge line's colour, `settled` of the way from fresh to rest, also for `PAUSED` and
/// `OFFLINE`: the track's colours whenever there are some (the maintainer, 2026-12-16).
fn line_colour(scene: &Scene, settled: f32) -> [u8; 3] {
    mix(scene.knowledge, scene.knowledge_rest, settled)
}

/// Draws `label` with its baseline at `at`; where it ends on the right.
/// `ascent` is that of the label's face and size, kept once known.
fn put(
    renderer: &Renderer,
    (fonts, ascent): (&Fonts, &mut Option<f32>),
    label: &Label,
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
    renderer.draw(texture, rect, tint(label.color(), 1.0));
    rect.x + rect.w
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::Screen;
    use std::sync::Arc;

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
    fn a_late_name_keeps_the_screen_s_words_until_the_new_ones_are_made() {
        let shown = Content::of(&empty_view(Empty::Nothing));
        let mut renamed = empty_view(Empty::Nothing);
        renamed.player = "Kitchen".into();
        assert!(shown.drawn_for(&renamed));
        assert!(!shown.words_of(&renamed), "they are made anew");
        assert!(!shown.drawn_for(&empty_view(Empty::Connecting)));
        assert!(!shown.drawn_for(&view(Mode::Playing)));
    }

    #[test]
    fn an_empty_screen_has_its_title_hint_and_identity() {
        let plan = plan_of(Content::of(&empty_view(Empty::Nothing)));
        assert_eq!(plan.title.0.lines, ["NOTHING", "PLAYING"]);
        assert!(plan.cut_out.is_some());
        assert!(plan.cover.is_none() && plan.sky.is_none() && plan.artist.is_none());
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
    fn the_flight_to_an_empty_screen_lands_in_the_brand_s_colours() {
        let stage = Stage::new(Instant::now());
        let (_, t, hand, _) = stage.flight_target(&empty_view(Empty::Nothing));
        assert_eq!((t, hand), (crate::colours::CREAM, crate::colours::NEON));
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
    fn a_new_title_or_cover_wants_one() {
        let mut stage = Stage::new(Instant::now());
        let mut v = view(Mode::Playing);
        stage.wants(&v);
        v.title = "Another".into();
        assert!(stage.wants(&v).is_some());
        v.cover_id += 1;
        assert!(stage.wants(&v).is_some());
    }

    #[test]
    fn only_the_plan_last_asked_for_is_taken() {
        let mut stage = Stage::new(Instant::now());
        let mut v = view(Mode::Playing);
        let first = stage.wants(&v).unwrap();
        v.title = "Another".into();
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
        let cover = plan.cover.unwrap();
        assert_eq!((cover.width, cover.height), (560, 560));
    }

    #[test]
    fn a_sleeve_and_an_empty_album_make_no_picture() {
        let mut v = view(Mode::Playing);
        v.album = String::new();
        v.cover = Cover::Sleeve;
        let plan = plan_of(Content::of(&v));
        assert!(plan.cover.is_none() && plan.album.is_none());
        assert!(plan.artist.is_some());
    }

    #[test]
    fn the_words_of_an_older_track_are_not_the_view_s() {
        let content = Content::of(&view(Mode::Playing));
        let mut next = view(Mode::Playing);
        assert!(content.shown_by(&next));
        next.title = "Another".into();
        assert!(!content.words_of(&next) && !content.shown_by(&next));
        let mut art = view(Mode::Playing);
        art.cover_id += 1;
        assert!(content.words_of(&art) && !content.shown_by(&art));
    }

    #[test]
    fn the_flight_lands_on_the_figure_s_logo_square() {
        let stage = Stage::new(Instant::now());
        let v = view(Mode::Playing);
        let ((left, top, side), t, hand, alpha) = stage.flight_target(&v);
        let field = Layout::at(0.0).figure();
        assert!(
            (left + side / 2.0 - field.x).abs() < 1e-3,
            "centred on the axis"
        );
        // The bar's top edge, 25 of the logo's 100 units, lies on the plane.
        assert!((top + side * 0.25 - field.plane).abs() < 1e-3);
        assert!((side - 100.0 * field.unit).abs() < 1e-3);
        assert_eq!((t, hand, alpha), (v.scene.t, v.scene.hand_low, 1.0));
    }

    #[test]
    fn a_new_cover_replaces_the_old_without_a_gap() {
        let image = || Cover::Image(Arc::new(Rgba::default()));
        let mut old = view(Mode::Playing);
        old.cover = image();
        let shown = Content::of(&old);
        // The same track's next picture, still being made: the old one stays.
        let mut art = view(Mode::Playing);
        art.cover = image();
        art.cover_id += 2;
        assert_eq!(pick_cover(Some(&shown), &art), Pick::Shown);
        // A new title with its new picture, neither made yet: nothing old stands under it.
        art.title = "Another".into();
        assert_eq!(pick_cover(Some(&shown), &art), Pick::Nothing);
        // A new title without art: its sleeve at once.
        art.cover = Cover::Sleeve;
        assert_eq!(pick_cover(Some(&shown), &art), Pick::Sleeve);
        assert_eq!(pick_cover(None, &old), Pick::Nothing);
        // A shown sleeve stays until the picture is made.
        let mut sleeve = view(Mode::Playing);
        sleeve.cover = Cover::Sleeve;
        let shown = Content::of(&sleeve);
        assert_eq!(pick_cover(Some(&shown), &old), Pick::Sleeve);
    }

    #[test]
    fn a_return_to_the_shown_track_drops_the_plan_on_its_way() {
        let mut stage = Stage::new(Instant::now());
        let a = view(Mode::Playing);
        let first = stage.wants(&a).unwrap();
        stage.wanted = None;
        stage.shown = Some(Shown {
            content: first,
            cover: None,
            sky: None,
            cut_out: None,
            title: (title::fit("", &|_, _| 0), Vec::new()),
            artist: None,
            album: None,
            hint: Vec::new(),
            identity: None,
        });
        let mut b = view(Mode::Playing);
        b.title = "Another".into();
        let next = stage.wants(&b).unwrap();
        assert!(stage.wants(&a).is_none());
        assert!(
            !stage.accepts(&plan_of(next)),
            "B's plan would hide A's words"
        );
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
            player.react(now, v.playing, false);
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
                player.react(now, v.playing, false);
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

    /// `stage` with the content of `view` on it, as after `take`, without textures.
    fn put_on(stage: &mut Stage, view: &View) {
        let plan = plan_of(Content::of(view));
        stage.shown = Some(Shown {
            content: plan.content,
            cover: None,
            sky: plan.sky,
            cut_out: None,
            title: (plan.title.0, Vec::new()),
            artist: None,
            album: None,
            hint: Vec::new(),
            identity: None,
        });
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
        assert_eq!(plan.sky, Some(Sky::of(image)));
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
        assert!(plan.sky.is_none() && plan.cut_out.is_none());
    }

    #[test]
    fn the_dots_are_those_of_the_cover_shown_and_stay_until_the_next() {
        let mut old = view(Mode::Playing);
        old.cover = cover_image();
        let shown = Content::of(&old);
        assert_eq!(pick_dots(Some(&shown), &old), Pick::Shown);
        assert_eq!(pick_dots(None, &old), Pick::Nothing);
        // The next track, its picture not made yet: the cover is gone, the old dots are not.
        let mut next = view(Mode::Playing);
        next.title = "Another".into();
        next.cover = cover_image();
        next.cover_id += 1;
        assert_eq!(pick_cover(Some(&shown), &next), Pick::Nothing);
        assert_eq!(pick_dots(Some(&shown), &next), Pick::Shown);
        next.cover = Cover::Sleeve;
        assert_eq!(pick_dots(Some(&shown), &next), Pick::Sleeve);
        // After a sleeve its dots stay just so.
        let sleeve = Content::of(&next);
        next.title = "A third".into();
        next.cover = cover_image();
        next.cover_id += 1;
        assert_eq!(pick_dots(Some(&sleeve), &next), Pick::Sleeve);
    }

    #[test]
    fn the_sleeve_has_the_track_s_hue_at_its_own_brightnesses() {
        let colours = crate::status::Colors {
            primary: Some([200, 40, 40]),
            ..Default::default()
        };
        let [field, wedge] = sleeve_colours(&crate::plane::colours::derive(Some(&colours)));
        for (colour, y) in [(field, cover::SLEEVE_Y), (wedge, cover::WEDGE_Y)] {
            assert!(
                (crate::palette::luma(colour) - y).abs() < 1.5,
                "{colour:?} for {y}"
            );
            assert!(colour[0] > colour[1] && colour[0] > colour[2], "{colour:?}");
        }
    }

    #[test]
    fn the_sky_holds_the_dots_of_the_cover_or_of_the_sleeve() {
        let mut v = view(Mode::Playing);
        v.cover = cover_image();
        let mut stage = Stage::new(Instant::now());
        stage.lay_sky(&v, false);
        assert!(stage.sky.vertices().is_empty(), "no cover yet, no dots");
        put_on(&mut stage, &v);
        let dots = |sky: &Sky| {
            let mut batch = Batch::default();
            sky.draw(&mut batch, Layout::at(0.0), &Swell::new());
            batch.vertices().to_vec()
        };
        stage.lay_sky(&v, false);
        let own = dots(stage.shown.as_ref().unwrap().sky.as_ref().unwrap());
        assert_eq!(stage.sky.vertices()[..own.len()], own);
        // The sleeve's, in the scene's colours, and anew only for others.
        v.cover = Cover::Sleeve;
        v.cover_id += 1;
        put_on(&mut stage, &v);
        for primary in [[200, 40, 40], [40, 80, 220]] {
            let colours = crate::status::Colors {
                primary: Some(primary),
                ..Default::default()
            };
            v.scene = crate::plane::colours::derive(Some(&colours));
            stage.lay_sky(&v, false);
            let [field, wedge] = sleeve_colours(&v.scene);
            let sleeve = dots(&Sky::sleeve(field, wedge));
            assert_eq!(stage.sky.vertices()[..sleeve.len()], sleeve);
            let kept = stage.sleeve.as_ref().unwrap();
            assert_eq!(kept.0, [field, wedge]);
            // Marked, to see that the next frame does not make it again.
            stage.sleeve.as_mut().unwrap().1 = Sky::sleeve(wedge, field);
            stage.lay_sky(&v, false);
            let marked = dots(&Sky::sleeve(wedge, field));
            assert_eq!(stage.sky.vertices()[..marked.len()], marked);
        }
    }

    #[test]
    fn no_dot_comes_near_the_cover_or_the_figure() {
        use crate::batch::tests::top;
        let mut v = view(Mode::Playing);
        v.cover = cover_image();
        let mut stage = Stage::new(Instant::now());
        put_on(&mut stage, &v);
        let [r, g, b] = v.scene.sky;
        let free = |at, sky: &Batch| top(sky, at).is_none_or(|c| c == [r, g, b, 255]);
        for (dx, dy) in [(0.0, 0.0), (32.0, 12.0), (-32.0, -12.0), (32.0, -12.0)] {
            stage.layout = Layout { dx, dy };
            stage.lay_sky(&v, true);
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
        // Without the figure its place has dots.
        let with = stage.sky.vertices().len();
        stage.lay_sky(&v, false);
        assert!(stage.sky.vertices().len() < with);
    }
}
