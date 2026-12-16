//! The pixels of a playing scene that take time to make: the scaled cover, the room picture and
//! every line of text the scene on screen does not have yet, in white. They need no GL, so a worker
//! thread makes them (see `prep`) and the drawing loop only uploads them.

use std::collections::HashSet;

use crate::art;
use crate::palette::{mix, Palette};
use crate::pixels::Rgba;
use crate::scene::{
    caption_width, COLUMN_W, COVER, ROOM_H, ROOM_W, TITLE_LINE, TITLE_MAX_H, TITLE_SIZES,
};
use crate::screen::{Cover, Mode, View};
use crate::text::{Face, Fonts};
use crate::wrap;

/// What a playing scene is made from: a copy of the view's part that is `Send`.
#[derive(Clone)]
pub struct Spec {
    pub paused: bool,
    pub offline: bool,
    pub palette: Palette,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover: Cover,
}

impl Spec {
    /// `None` for the empty screens, which have no cover and no column to prepare.
    pub fn of(view: &View) -> Option<Self> {
        let (paused, offline) = match view.mode {
            Mode::Playing => (false, false),
            Mode::Paused => (true, false),
            Mode::Offline => (false, true),
            Mode::Brand(_) => return None,
        };
        Some(Self {
            paused,
            offline,
            palette: view.palette,
            title: view.title.clone(),
            artist: view.artist.clone(),
            album: view.album.clone(),
            cover: view.cover.clone(),
        })
    }
}

/// What identifies the picture of a line of text: face, size and string, not its colour.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Line {
    pub face: Face,
    pub size: i32,
    pub text: String,
}

/// A line of text of the scene: its colour, and its white picture unless the scene on screen has
/// that line already (`None`: take the texture from there).
pub struct Text {
    pub line: Line,
    pub color: [u8; 3],
    pub image: Option<Rgba>,
}

/// The finished pictures of one scene, in the order the scene places them.
pub struct Plan {
    /// Title and artist under the idle cover (none while offline).
    pub caption: Vec<Text>,
    pub room: Option<Rgba>,
    /// The cover scaled and rounded; or the sleeve's base and its white triangle.
    pub cover: Vec<Rgba>,
    pub album: Option<Text>,
    pub artist: Option<Text>,
    /// The title's lines (a blank one is `None`) and the height one line takes.
    pub title: Vec<Option<Text>>,
    pub slot: f32,
    pub state: Option<Text>,
}

/// An offline screen keeps no caption under the cover.
fn captioned(spec: &Spec) -> bool {
    !spec.offline
}

/// The corner radius of a cover `width` px wide: 10 px at the size it is drawn at.
fn corner_radius(width: u32) -> f32 {
    10.0 * width as f32 / COVER
}

/// The word of the status line.
fn state_word(spec: &Spec) -> &'static str {
    match (spec.offline, spec.paused) {
        (true, _) => "Offline \u{b7} reconnecting",
        (_, true) => "Paused",
        _ => "Playing",
    }
}

/// The height one title line takes at `size`.
fn line_slot(size: i32) -> f32 {
    size as f32 * TITLE_LINE
}

/// Measures text: face, size, string to width in pixels.
type Width<'a> = &'a dyn Fn(Face, i32, &str) -> i32;
/// Rasterises a line in white; `None` when there is nothing to draw.
type Raster<'a> = &'a mut dyn FnMut(&Line) -> Result<Option<Rgba>, String>;

/// The plan of `spec`; `known` are the lines the scene on screen has, which are not rasterised
/// again.
pub fn make(fonts: &Fonts, spec: &Spec, known: &HashSet<Line>) -> Result<Plan, String> {
    compose(
        spec,
        known,
        &|face, size, s| fonts.width(face, size, s),
        &mut |line| fonts.line(line.face, line.size, &line.text),
    )
}

/// One line of text in `color`: rasterised only when the scene on screen lacks it.
fn text(
    known: &HashSet<Line>,
    raster: Raster,
    line: Line,
    color: [u8; 3],
) -> Result<Option<Text>, String> {
    if known.contains(&line) {
        return Ok(Some(Text {
            line,
            color,
            image: None,
        }));
    }
    Ok(raster(&line)?.map(|image| Text {
        line,
        color,
        image: Some(image),
    }))
}

fn compose(
    spec: &Spec,
    known: &HashSet<Line>,
    width: Width,
    raster: Raster,
) -> Result<Plan, String> {
    let p = &spec.palette;
    let mut line = |face, size, text: &str, color| {
        let key = Line {
            face,
            size,
            text: text.to_owned(),
        };
        self::text(known, &mut *raster, key, color)
    };
    let mut caption = Vec::new();
    if captioned(spec) {
        let w = caption_width();
        let title_text = spec.title.to_uppercase();
        let title = wrap::ellipsize(&title_text, w, &|s: &str| width(Face::Display, 36, s));
        let artist = wrap::ellipsize(&spec.artist, w, &|s: &str| width(Face::Sans, 24, s));
        caption.extend(
            [
                line(Face::Display, 36, &title, p.text)?,
                line(Face::Sans, 24, &artist, mix(p.text, p.bg, 0.25))?,
            ]
            .into_iter()
            .flatten(),
        );
    }

    let (room, cover) = match &spec.cover {
        Cover::Image(image) => {
            let room = art::room_picture(image, ROOM_W, ROOM_H);
            let mut square = art::downscale(image, COVER as u32);
            let radius = corner_radius(square.width);
            art::round_corners(&mut square, radius);
            (Some(room), vec![square])
        }
        Cover::Sleeve => {
            let mut base = art::sleeve(COVER as u32, mix(p.pri, [0, 0, 0], 0.35), p.bg);
            art::round_corners(&mut base, 10.0);
            (None, vec![base, art::triangle(48, 86)])
        }
    };

    let upper = spec.title.to_uppercase();
    let fitted = wrap::fit(
        &upper,
        &TITLE_SIZES,
        COLUMN_W,
        TITLE_MAX_H,
        TITLE_LINE,
        &|size, s| width(Face::Display, size, s),
    );
    let sans = |size: i32, text: &str| {
        let w = |s: &str| width(Face::Sans, size, s);
        wrap::ellipsize(text, COLUMN_W, &w)
    };
    let artist = line(Face::Sans, 46, &sans(46, &spec.artist), p.text)?;
    let album = line(
        Face::Sans,
        30,
        &sans(30, &spec.album),
        mix(p.text, p.bg, 0.4),
    )?;
    let mut title = Vec::new();
    for text in &fitted.lines {
        title.push(line(Face::Display, fitted.size, text, p.text)?);
    }
    let word = state_word(spec);
    // The word is sand; only the glyph carries the accent.
    let state = line(Face::Sans, 32, word, mix(p.text, p.bg, 0.25))?;
    Ok(Plan {
        caption,
        room,
        cover,
        album,
        artist,
        title,
        slot: line_slot(fitted.size),
        state,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::Empty;

    fn view(mode: Mode) -> View {
        let mut view = crate::screen::Screen::new().view(std::time::Instant::now());
        view.mode = mode;
        view.title = "Harbour".into();
        view
    }

    #[test]
    fn the_empty_screens_have_no_spec() {
        assert!(Spec::of(&view(Mode::Brand(Empty::Waiting))).is_none());
    }

    #[test]
    fn paused_and_offline_set_their_own_flag() {
        let spec = |mode| Spec::of(&view(mode)).unwrap();
        assert!(!spec(Mode::Playing).paused && !spec(Mode::Playing).offline);
        assert!(spec(Mode::Paused).paused && !spec(Mode::Paused).offline);
        assert!(spec(Mode::Offline).offline && !spec(Mode::Offline).paused);
        assert_eq!(spec(Mode::Playing).title, "Harbour");
    }

    #[test]
    fn the_status_word_and_the_caption_follow_the_mode() {
        let spec = |mode| Spec::of(&view(mode)).unwrap();
        assert_eq!(state_word(&spec(Mode::Playing)), "Playing");
        assert_eq!(state_word(&spec(Mode::Paused)), "Paused");
        assert_eq!(
            state_word(&spec(Mode::Offline)),
            "Offline \u{b7} reconnecting"
        );
        assert!(captioned(&spec(Mode::Playing)) && captioned(&spec(Mode::Paused)));
        assert!(!captioned(&spec(Mode::Offline)));
    }

    impl Plan {
        /// Every line of text, in no particular order.
        fn texts(&self) -> impl Iterator<Item = &Text> {
            self.caption
                .iter()
                .chain(&self.album)
                .chain(&self.artist)
                .chain(self.title.iter().flatten())
                .chain(&self.state)
        }
    }

    /// Text at half its size per character.
    fn width(_: Face, size: i32, text: &str) -> i32 {
        text.chars().count() as i32 * size / 2
    }

    /// A white picture of the line's size; none for blank text.
    fn raster(line: &Line) -> Result<Option<Rgba>, String> {
        let (width, height) = (
            width(line.face, line.size, &line.text) as u32,
            line.size as u32,
        );
        Ok((width > 0).then(|| Rgba {
            width,
            height,
            data: vec![255; (width * height * 4) as usize],
        }))
    }

    fn track() -> Spec {
        let mut view = view(Mode::Playing);
        view.artist = "The Quays".into();
        view.album = "Low Tide".into();
        Spec::of(&view).unwrap()
    }

    /// The plan of `spec` when the scene on screen has `known`, and the lines it rasterised.
    fn plan_of(spec: &Spec, known: &HashSet<Line>) -> (Plan, Vec<Line>) {
        let mut made = Vec::new();
        let plan = compose(spec, known, &width, &mut |line| {
            made.push(line.clone());
            raster(line)
        })
        .unwrap();
        (plan, made)
    }

    #[test]
    fn another_palette_with_the_same_texts_asks_for_no_new_raster_and_no_new_upload() {
        let spec = track();
        let (first, made) = plan_of(&spec, &HashSet::new());
        // Caption title and artist, artist, album, one title line, the state word.
        assert_eq!(made.len(), 6);
        assert!(first.texts().all(|text| text.image.is_some()));
        let known: HashSet<Line> = first.texts().map(|text| text.line.clone()).collect();

        let mut other = spec.clone();
        other.palette.text = [1, 2, 3];
        let (second, made) = plan_of(&other, &known);
        assert!(made.is_empty(), "rasterised {made:?}");
        assert!(second.texts().all(|text| text.image.is_none()), "an upload");
        assert_eq!(second.texts().count(), 6);
        // The colours come from the new palette.
        assert_eq!(second.title[0].as_ref().unwrap().color, [1, 2, 3]);
        assert_eq!(second.artist.as_ref().unwrap().color, [1, 2, 3]);
    }

    #[test]
    fn a_line_the_scene_on_screen_lacks_is_rasterised() {
        let spec = track();
        let (first, _) = plan_of(&spec, &HashSet::new());
        let known: HashSet<Line> = first.texts().map(|text| text.line.clone()).collect();
        let mut other = spec.clone();
        other.album = "High Tide".into();
        let (second, made) = plan_of(&other, &known);
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].text, "High Tide");
        assert!(second.album.unwrap().image.is_some());
    }

    #[test]
    fn a_blank_line_is_no_text() {
        let mut spec = track();
        spec.album = String::new();
        let (plan, _) = plan_of(&spec, &HashSet::new());
        assert!(plan.album.is_none());
    }

    #[test]
    fn the_corner_and_the_line_slot_scale_with_their_size() {
        assert_eq!(corner_radius(COVER as u32), 10.0);
        assert_eq!(corner_radius(2 * COVER as u32), 20.0);
        assert_eq!(line_slot(100), 100.0 * TITLE_LINE);
    }
}
