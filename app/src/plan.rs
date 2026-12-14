//! The pixels of a playing scene that take time to make: the scaled cover, the room picture and
//! every line of text. They need no GL, so a worker thread makes them (see `prep`) and the
//! drawing loop only uploads them.

use crate::art;
use crate::palette::{mix, Palette};
use crate::pixels::Rgba;
use crate::scene::{
    caption_width, rgba, COLUMN_W, COVER, ROOM_H, ROOM_W, TITLE_LINE, TITLE_MAX_H, TITLE_SIZES,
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

/// The finished pictures of one scene, in the order the scene places them.
pub struct Plan {
    /// Title and artist under the idle cover (none while offline).
    pub caption: Vec<Rgba>,
    pub room: Option<Rgba>,
    /// The cover scaled and rounded; or the sleeve's base and its triangle.
    pub cover: Vec<Rgba>,
    pub album: Option<Rgba>,
    pub artist: Option<Rgba>,
    /// The title's lines (a blank one is `None`) and the height one line takes.
    pub title: Vec<Option<Rgba>>,
    pub slot: f32,
    pub state: Option<Rgba>,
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

pub fn make(fonts: &Fonts, spec: &Spec) -> Result<Plan, String> {
    let p = &spec.palette;
    let mut caption = Vec::new();
    if captioned(spec) {
        let width = caption_width();
        let title_text = spec.title.to_uppercase();
        let title = wrap::ellipsize(&title_text, width, &|s: &str| {
            fonts.width(Face::Display, 36, s)
        });
        let artist = wrap::ellipsize(&spec.artist, width, &|s: &str| {
            fonts.width(Face::Sans, 24, s)
        });
        caption.extend(
            [
                fonts.line(Face::Display, 36, &title, rgba(p.text))?,
                fonts.line(Face::Sans, 24, &artist, rgba(mix(p.text, p.bg, 0.25)))?,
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
            (None, vec![base, art::triangle(48, 86, p.acc)])
        }
    };

    let upper = spec.title.to_uppercase();
    let fitted = wrap::fit(
        &upper,
        &TITLE_SIZES,
        COLUMN_W,
        TITLE_MAX_H,
        TITLE_LINE,
        &|size, s| fonts.width(Face::Display, size, s),
    );
    let sans = |size: i32, text: &str| {
        let w = |s: &str| fonts.width(Face::Sans, size, s);
        wrap::ellipsize(text, COLUMN_W, &w)
    };
    let artist = fonts.line(Face::Sans, 46, &sans(46, &spec.artist), rgba(p.text))?;
    let album = fonts.line(
        Face::Sans,
        30,
        &sans(30, &spec.album),
        rgba(mix(p.text, p.bg, 0.4)),
    )?;
    let mut title = Vec::new();
    for line in &fitted.lines {
        title.push(fonts.line(Face::Display, fitted.size, line, rgba(p.text))?);
    }
    let word = state_word(spec);
    // The word is sand; only the glyph carries the accent.
    let state = fonts.line(Face::Sans, 32, word, rgba(mix(p.text, p.bg, 0.25)))?;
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

    #[test]
    fn the_corner_and_the_line_slot_scale_with_their_size() {
        assert_eq!(corner_radius(COVER as u32), 10.0);
        assert_eq!(corner_radius(2 * COVER as u32), 20.0);
        assert_eq!(line_slot(100), 100.0 * TITLE_LINE);
    }
}
