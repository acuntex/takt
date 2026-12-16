//! The stage of a track: what its elements need made ahead (the cover and the lines of text, on
//! the worker), the textures of the track on screen, the figure and the knowledge line, and the
//! frame in the order of the design: sky, cover, title, floor, texts, figure.

use std::time::Instant;

use super::colours::Scene;
use super::figure::{Figure, Pose};
use super::knowledge::Knowledge;
use super::layout::Layout;
use super::title::{self, Fitted};
use super::{cover, floor, texts};
use crate::art;
use crate::bar::Place;
use crate::batch::Batch;
use crate::draw::{tint, Rect, Renderer, Texture};
use crate::label::Label;
use crate::layers::Layer;
use crate::music::Facts;
use crate::palette::{mix, set_luma};
use crate::pixels::Rgba;
use crate::scene::FigureTarget;
use crate::screen::{Cover, Mode, View};
use crate::text::{Face, Fonts};
use crate::wrap;

/// What the worker makes pictures of: a track's words and its cover.
#[derive(Clone)]
pub struct Content {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover: Cover,
    pub cover_id: u64,
}

/// Whether `view` has a track, so the stage draws it.
pub fn shows(view: &View) -> bool {
    match view.mode {
        Mode::Playing | Mode::Paused | Mode::Offline => true,
        Mode::Brand(_) => false,
    }
}

impl Content {
    /// The content `view` shows; `None` without a track.
    pub fn of(view: &View) -> Option<Self> {
        shows(view).then(|| Self {
            title: view.title.clone(),
            artist: view.artist.clone(),
            album: view.album.clone(),
            cover: view.cover.clone(),
            cover_id: view.cover_id,
        })
    }

    /// Whether `view` shows this content: the same words and the same cover.
    fn shown_by(&self, view: &View) -> bool {
        self.words_of(view) && self.cover_id == view.cover_id
    }

    fn words_of(&self, view: &View) -> bool {
        self.title == view.title && self.artist == view.artist && self.album == view.album
    }

    fn same(&self, other: &Content) -> bool {
        (&self.title, &self.artist, &self.album, self.cover_id)
            == (&other.title, &other.artist, &other.album, other.cover_id)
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
    pub title: (Fitted, Vec<Option<Line>>),
    pub artist: Option<Line>,
    pub album: Option<Line>,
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
    let cover = match &content.cover {
        Cover::Image(image) => Some(art::downscale(image, cover::SIDE as u32)),
        Cover::Sleeve => None,
    };
    let fitted = title::fit(&content.title, &|size, s| width(Face::Display, size, s));
    let mut lines = Vec::with_capacity(fitted.lines.len());
    for line in &fitted.lines {
        lines.push(raster(Face::Display, fitted.size, line)?);
    }
    let mut one = |size: i32, text: &str| {
        let fitted = wrap::ellipsize(text, title::COLUMN, &|s| width(Face::Sans, size, s));
        raster(Face::Sans, size, &fitted)
    };
    let artist = one(texts::ARTIST_SIZE, &content.artist)?;
    let album = one(texts::ALBUM_SIZE, &content.album)?;
    Ok(Plan {
        content,
        cover,
        title: (fitted, lines),
        artist,
        album,
    })
}

/// A line of text on the GPU.
struct Text {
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

    /// Drawn with its baseline at `(x, y)`.
    fn draw(&self, renderer: &Renderer, (x, y): (f32, f32), colour: [u8; 3]) {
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
struct Shown {
    content: Content,
    cover: Option<Texture>,
    title: (Fitted, Vec<Option<Text>>),
    artist: Option<Text>,
    album: Option<Text>,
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
    layout: Layout,
    shown: Option<Shown>,
    /// The content the worker was last asked for, until its plan is taken.
    wanted: Option<Content>,
    figure: Figure,
    knowledge: Knowledge,
    /// How far the knowledge line has settled.
    settled: f32,
    last: Option<Instant>,
    labels: Labels,
    /// The sleeve, the floor and the figure: one batch each, kept for their memory.
    back: Batch,
    floor: Batch,
    front: Batch,
}

impl Stage {
    pub fn new(origin: Instant) -> Self {
        Self {
            origin,
            layout: Layout::at(0.0),
            shown: None,
            wanted: None,
            figure: Figure::new(),
            knowledge: Knowledge::new(),
            settled: 0.0,
            last: None,
            labels: Labels {
                time: Label::new(),
                total: Label::new(),
                line: Label::new(),
                words: Default::default(),
                ascents: [None; 3],
            },
            back: Batch::default(),
            floor: Batch::default(),
            front: Batch::default(),
        }
    }

    /// The content `view` needs pictures for, once: neither on screen nor asked for already.
    pub fn wants(&mut self, view: &View) -> Option<Content> {
        if !shows(view) {
            return None;
        }
        if self.ready(view) {
            // Back to what is on screen: a plan on its way is not wanted any more.
            self.wanted = None;
            return None;
        }
        if self.wanted.as_ref().is_some_and(|w| w.shown_by(view)) {
            return None;
        }
        let content = Content::of(view)?;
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
            title: (
                fitted,
                lines.into_iter().map(|l| Text::of(renderer, l)).collect(),
            ),
            artist: Text::of(renderer, plan.artist),
            album: Text::of(renderer, plan.album),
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
        self.layout = Layout::at(now.saturating_duration_since(self.origin).as_secs_f32());
        if let Some((facts, place)) = &facts {
            let gain = view.beat_reaction.gain();
            self.figure.step(now, facts, *place, gain, pose(view.mode));
        }
        self.settled = self.knowledge.step(dt, view.mode, facts.as_ref()).1;
    }

    /// Where the old intro's figure lands: the new figure's logo square, in its colours.
    pub fn flight_target(&self, view: &View) -> FigureTarget {
        let field = self.layout.figure();
        let side = 100.0 * field.unit;
        let left = field.x - side / 2.0;
        let top = field.plane - 25.0 * field.unit;
        ((left, top, side), view.scene.t, view.scene.hand_low, 1.0)
    }

    /// The frame. `figure` false leaves the figure out (the old intro's flight is on its way).
    pub fn draw(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        view: &View,
        figure: bool,
    ) -> Result<(), String> {
        let (scene, layout) = (&view.scene, self.layout);
        renderer.clear(scene.sky);
        self.draw_cover(renderer, view);
        let shown = self.shown.as_ref().filter(|s| s.content.words_of(view));
        if let (Some(shown), true) = (shown, renderer.layer(Layer::Title)) {
            let (fitted, lines) = &shown.title;
            let x = layout.x(title::X);
            for (line, y) in lines.iter().zip(title::baselines(layout, fitted)) {
                if let Some(line) = line {
                    line.draw(renderer, (x, y), scene.title);
                }
            }
        }
        if renderer.layer(Layer::Floor) {
            let (whole, played) = floor::rects(layout, view.progress);
            self.floor.clear();
            self.floor.rect(whole, 0.0, tint(scene.floor, 1.0));
            if played.w > 0.0 {
                self.floor.rect(played, 0.0, tint(scene.floor_played, 1.0));
            }
            renderer.batch(&self.floor);
        }
        if renderer.layer(Layer::Texts) {
            let line = (self.knowledge.text(), self.settled);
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
        if figure && renderer.layer(Layer::Figure) {
            self.front.clear();
            self.figure.draw(&mut self.front, layout.figure(), scene);
            renderer.batch(&self.front);
        }
        Ok(())
    }

    /// The cover of `view`, or its sleeve.
    fn draw_cover(&mut self, renderer: &Renderer, view: &View) {
        if !renderer.layer(Layer::Cover) {
            return;
        }
        let shown = self.shown.as_ref();
        match pick_cover(shown.map(|s| &s.content), view) {
            Pick::Nothing => {}
            Pick::Shown => {
                if let Some(texture) = shown.and_then(|s| s.cover.as_ref()) {
                    renderer.draw(texture, cover::rect(self.layout), [1.0; 4]);
                }
            }
            Pick::Sleeve => {
                let (field, wedge) = cover::sleeve(self.layout);
                let shade = |y| tint(set_luma(view.scene.floor_played, y), 1.0);
                self.back.clear();
                self.back.rect(field, 0.0, shade(cover::SLEEVE_Y));
                self.back.polygon(&wedge, 0.0, shade(cover::WEDGE_Y));
                renderer.batch(&self.back);
            }
        }
    }
}

/// Time, total and the knowledge line (its words and how far they settled); the time only once
/// the track's words are on screen.
fn draw_texts(
    labels: &mut Labels,
    (renderer, fonts): (&Renderer, &Fonts),
    view: &View,
    (layout, shown): (Layout, bool),
    (line, settled): (&str, f32),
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
        knowledge_colour(scene, settled),
    )?;
    put(
        renderer,
        (fonts, &mut labels.ascents[2]),
        &labels.line,
        Face::Sans,
        places.knowledge,
    );
    Ok(())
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
    match (shown, &view.cover) {
        (Some(c), _) if c.cover_id == view.cover_id || c.words_of(view) => match c.cover {
            Cover::Image(_) => Pick::Shown,
            Cover::Sleeve => Pick::Sleeve,
        },
        (_, Cover::Sleeve) => Pick::Sleeve,
        (_, Cover::Image(_)) => Pick::Nothing,
    }
}

/// The knowledge line's colour, `settled` of the way from fresh to rest.
fn knowledge_colour(scene: &Scene, settled: f32) -> [u8; 3] {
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
    fn only_a_screen_with_a_track_has_content() {
        assert!(Content::of(&view(Mode::Playing)).is_some());
        assert!(Content::of(&view(Mode::Paused)).is_some());
        assert!(Content::of(&view(Mode::Offline)).is_some());
        let empty = Mode::Brand(crate::screen::Empty::Nothing);
        assert!(Content::of(&view(empty)).is_none());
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
        let plan = plan_of(Content::of(&v).unwrap());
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
        let plan = plan_of(Content::of(&v).unwrap());
        assert!(plan.cover.is_none() && plan.album.is_none());
        assert!(plan.artist.is_some());
    }

    #[test]
    fn the_words_of_an_older_track_are_not_the_view_s() {
        let content = Content::of(&view(Mode::Playing)).unwrap();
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
        let shown = Content::of(&old).unwrap();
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
        let shown = Content::of(&sleeve).unwrap();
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
            title: (title::fit("", &|_, _| 0), Vec::new()),
            artist: None,
            album: None,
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
        assert!(shows(&view) && stage.wants(&view).is_some());
        assert_eq!(pose(view.mode), Pose::Live);
        assert!(
            stage.knowledge.text().starts_with("BEATS KNOWN · 4/4"),
            "{}",
            stage.knowledge.text()
        );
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
        assert_eq!(knowledge_colour(&scene, 0.0), scene.knowledge);
        assert_eq!(knowledge_colour(&scene, 1.0), scene.knowledge_rest);
    }
}
