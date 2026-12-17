//! The key hints at the bottom: a key cap (an outline pill with the key) and what it does. Where
//! they stand; the stage draws them.

use super::controls::{self, Glyph};
use crate::anim::Curve;
use crate::screen::Empty;

/// The key a cap shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cap {
    Ok,
    Back,
    LeftRight,
    Up,
    Down,
    UpDown,
}

impl Cap {
    /// The word on the cap; none for the arrows.
    pub fn word(self) -> Option<&'static str> {
        match self {
            Cap::Ok => Some("OK"),
            Cap::Back => Some("BACK"),
            Cap::LeftRight | Cap::Up | Cap::Down | Cap::UpDown => None,
        }
    }

    /// The arrows on the cap, left to right.
    pub fn arrows(self) -> &'static [Glyph] {
        match self {
            Cap::LeftRight => &[Glyph::Left, Glyph::Right],
            Cap::Up => &[Glyph::Up],
            Cap::Down => &[Glyph::Down],
            Cap::UpDown => &[Glyph::Up, Glyph::Down],
            Cap::Ok | Cap::Back => &[],
        }
    }

    /// The cap's width around a word `word` wide; the arrows have their own.
    pub fn width(self, word: f32) -> f32 {
        match self.word() {
            Some(_) => word + 2.0 * SIDE,
            None => self.arrows().len() as f32 * ARROW_PITCH + ARROWS_PAD,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Item {
    pub cap: Cap,
    pub word: &'static str,
}

const fn item(cap: Cap, word: &'static str) -> Item {
    Item { cap, word }
}

/// Under the screen with nothing playing.
pub const NOTHING: [Item; 2] = [item(Cap::Ok, "SETTINGS"), item(Cap::Back, "EXIT")];
/// Under the restart hint.
pub const RESTART: [Item; 3] = [
    item(Cap::LeftRight, "CHOOSE"),
    item(Cap::Ok, "PRESS"),
    item(Cap::Back, "NOT NOW"),
];

/// Under a track, after it begins, a change or a wake.
pub const PLAYING: [Item; 1] = [item(Cap::Ok, "CONTROLS")];
/// Beside the open controls: on the row (without SEEK when the track has no length), on the seek,
/// without a track; and BACK at [`CLOSE_X`].
pub const ROW: [Item; 3] = [
    item(Cap::LeftRight, "CHOOSE"),
    item(Cap::Ok, "PRESS"),
    item(Cap::Up, "SEEK"),
];
pub const ROW_NO_SEEK: [Item; 2] = [item(Cap::LeftRight, "CHOOSE"), item(Cap::Ok, "PRESS")];
pub const SEEK: [Item; 2] = [item(Cap::LeftRight, "10 S"), item(Cap::Down, "BUTTONS")];
pub const INERT: [Item; 2] = [item(Cap::Ok, "OPEN"), item(Cap::Back, "CLOSE")];
pub const CLOSE: [Item; 1] = [item(Cap::Back, "CLOSE")];
pub const CLOSE_X: f32 = 1236.0;

/// Under the settings sheet.
pub const SHEET: [Item; 4] = [
    item(Cap::UpDown, "ROW"),
    item(Cap::LeftRight, "CHANGE"),
    item(Cap::Ok, "PRESS"),
    item(Cap::Back, "CLOSE"),
];

/// The text sizes of the cap and of the word, and their letter spacing in px.
pub const CAP_SIZE: i32 = 26;
pub const WORD_SIZE: i32 = 28;
pub const TRACK: i32 = 2;
/// The row's middle, the cap's height and outline, and the left and right edges of the screen's
/// hints.
pub const Y: f32 = 975.0;
pub const HEIGHT: f32 = 50.0;
pub const OUTLINE: f32 = 2.0;
pub const LEFT: f32 = 96.0;
pub const RIGHT: f32 = 1824.0;
/// From the cap's edge to its word; the arrows' pitch, half side and room in their cap.
const SIDE: f32 = 20.0;
pub const ARROW_PITCH: f32 = 34.0;
pub const ARROW: f32 = 10.0;
pub const ARROW_X: f32 = 30.0;
const ARROWS_PAD: f32 = 26.0;
/// From the cap to the word, and from the word to the next cap.
const AFTER_CAP: f32 = 12.0;
const AFTER_WORD: f32 = 34.0;

/// How long a screen's hints stay after it appears (ms), before they leave: the OLED panel is
/// protected (S 9).
const STAY_MS: f32 = 6000.0;

/// What a screen's hints are for: an empty screen, or a track by its id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    Empty(Empty),
    Track(u64),
}

/// The screen that is up and since when, for the hints' time; and since when the controls are
/// gone again, while the hints come back.
#[derive(Debug, Default)]
pub struct Visit {
    up: Option<(Seen, f32)>,
    covered: bool,
    back: Option<f32>,
}

impl Visit {
    /// The screen up at `seconds`, `None` without hints; how far its hints are in, 0 to 1: in over
    /// [`controls::IN_MS`], out over [`controls::OUT_MS`] after six seconds.
    pub fn shows(&mut self, seen: Option<Seen>, seconds: f32) -> f32 {
        self.up = seen.map(|kind| match self.up {
            Some((up, since)) if up == kind => (up, since),
            _ => (kind, seconds),
        });
        self.up.map_or(0.0, |(_, since)| {
            controls::shown((seconds - since) * 1000.0, STAY_MS + controls::OUT_MS)
        })
    }

    /// After waking: the hints of the screen up come again from `seconds`.
    pub fn renew(&mut self, seconds: f32) {
        if let Some((_, since)) = &mut self.up {
            *since = seconds;
        }
    }

    /// The hints' amount `own` under controls or Settings that are `cover` in: gone in the frame
    /// they begin to rise, back only once they are gone, sliding in over [`controls::IN_MS`] if
    /// some of their six seconds are left.
    pub fn give_way(&mut self, own: f32, cover: f32, seconds: f32) -> f32 {
        if cover > 0.0 {
            self.covered = true;
            return 0.0;
        }
        if std::mem::take(&mut self.covered) {
            self.back = Some(seconds);
        }
        let rise = self.back.map_or(1.0, |back| {
            Curve::Out.at(((seconds - back) * 1000.0 / controls::IN_MS).min(1.0))
        });
        own.min(rise)
    }
}

/// Where each item's cap and word start, from the widths of cap and word. The row starts at
/// `edge`, or ends there when `right`.
pub fn place(widths: &[(f32, f32)], edge: f32, right: bool) -> Vec<(f32, f32)> {
    let whole: f32 = widths
        .iter()
        .map(|(cap, word)| cap + AFTER_CAP + word + AFTER_WORD)
        .sum();
    let mut x = if right {
        edge - whole + AFTER_WORD
    } else {
        edge
    };
    widths
        .iter()
        .map(|(cap, word)| {
            let at = (x, x + cap + AFTER_CAP);
            x = at.1 + word + AFTER_WORD;
            at
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTHS: [(f32, f32); 3] = [(94.0, 120.0), (80.0, 90.0), (110.0, 130.0)];

    #[test]
    fn hints_slide_in_and_leave_after_six_seconds() {
        let mut visit = Visit::default();
        let nothing = Some(Seen::Empty(Empty::Nothing));
        assert_eq!(visit.shows(nothing, 10.0), 0.0, "it begins below");
        assert_eq!(visit.shows(nothing, 10.25), 1.0, "in after 250 ms");
        assert_eq!(visit.shows(nothing, 15.9), 1.0);
        let leaving = visit.shows(nothing, 16.1);
        assert!(leaving > 0.0 && leaving < 1.0, "on its way out: {leaving}");
        assert_eq!(visit.shows(nothing, 16.2), 0.0, "gone after 200 ms");
        assert_eq!(visit.shows(nothing, 60.0), 0.0, "and stays away");
        visit.shows(Some(Seen::Empty(Empty::Restart)), 60.1);
        assert_eq!(
            visit.shows(Some(Seen::Empty(Empty::Restart)), 61.0),
            1.0,
            "another screen"
        );
        visit.shows(None, 70.0);
        visit.shows(Some(Seen::Empty(Empty::Restart)), 71.0);
        assert_eq!(
            visit.shows(Some(Seen::Empty(Empty::Restart)), 72.0),
            1.0,
            "back after a while without hints"
        );
    }

    #[test]
    fn a_track_change_and_a_wake_bring_the_hint_back() {
        let mut visit = Visit::default();
        visit.shows(Some(Seen::Track(1)), 0.0);
        assert_eq!(
            visit.shows(Some(Seen::Track(1)), 1.0),
            1.0,
            "a track first stands"
        );
        assert_eq!(visit.shows(Some(Seen::Track(1)), 30.0), 0.0);
        visit.shows(Some(Seen::Track(2)), 30.0);
        assert_eq!(
            visit.shows(Some(Seen::Track(2)), 31.0),
            1.0,
            "after a track change"
        );
        assert_eq!(visit.shows(Some(Seen::Track(2)), 60.0), 0.0);
        visit.renew(60.0);
        assert_eq!(visit.shows(Some(Seen::Track(2)), 61.0), 1.0, "after waking");
    }

    #[test]
    fn a_hint_gives_way_to_the_controls() {
        let mut visit = Visit::default();
        let track = Some(Seen::Track(1));
        let at = |visit: &mut Visit, seconds: f32, cover: f32| {
            let own = visit.shows(track, seconds);
            visit.give_way(own, cover, seconds)
        };
        assert_eq!(at(&mut visit, 0.0, 0.0), 0.0);
        assert_eq!(at(&mut visit, 1.0, 0.0), 1.0);
        assert_eq!(
            at(&mut visit, 1.1, 0.1),
            0.0,
            "a cut as the controls begin to rise"
        );
        assert_eq!(at(&mut visit, 1.5, 1.0), 0.0);
        assert_eq!(at(&mut visit, 2.0, 0.5), 0.0, "not while they leave");
        assert_eq!(at(&mut visit, 2.2, 0.0), 0.0, "only once they are gone");
        let rising = at(&mut visit, 2.3, 0.0);
        assert!(rising > 0.0 && rising < 1.0, "then it slides in: {rising}");
        assert_eq!(at(&mut visit, 2.45, 0.0), 1.0, "over 250 ms");
        at(&mut visit, 3.0, 1.0);
        assert_eq!(at(&mut visit, 7.0, 0.0), 0.0, "its six seconds are over");
        assert_eq!(at(&mut visit, 8.0, 0.0), 0.0);
    }

    #[test]
    fn up_and_down_share_one_cap_as_wide_as_left_and_right() {
        assert_eq!(Cap::UpDown.word(), None);
        assert_eq!(Cap::UpDown.arrows(), [Glyph::Up, Glyph::Down]);
        assert_eq!(Cap::UpDown.width(0.0), Cap::LeftRight.width(0.0));
        assert_eq!(SHEET.map(|i| i.word), ["ROW", "CHANGE", "PRESS", "CLOSE"]);
    }

    fn end(at: &[(f32, f32)]) -> f32 {
        at.last().unwrap().1 + WIDTHS.last().unwrap().1
    }

    #[test]
    fn a_row_starts_or_ends_at_its_edge() {
        let left = place(&WIDTHS, LEFT, false);
        assert_eq!(left[0].0, LEFT);
        let right = place(&WIDTHS, RIGHT, true);
        assert!((end(&right) - RIGHT).abs() < 1e-3, "{}", end(&right));
        assert!((end(&left) - left[0].0 - (end(&right) - right[0].0)).abs() < 1e-3);
    }

    #[test]
    fn no_word_touches_the_cap_after_it() {
        let at = place(&WIDTHS, LEFT, false);
        for (i, (cap, word)) in WIDTHS.iter().enumerate() {
            assert_eq!(at[i].1, at[i].0 + cap + AFTER_CAP);
            if let Some(next) = at.get(i + 1) {
                assert_eq!(next.0, at[i].1 + word + AFTER_WORD);
            }
        }
    }

    #[test]
    fn a_word_s_cap_is_as_wide_as_the_word_needs_and_the_arrows_have_their_own() {
        assert_eq!(Cap::Ok.width(40.0), 40.0 + 2.0 * SIDE);
        assert_eq!(Cap::LeftRight.width(0.0), Cap::LeftRight.width(500.0));
        // Two arrows a pitch each and the room beside them.
        assert_eq!(Cap::LeftRight.width(0.0), 94.0);
        assert_eq!(Cap::Up.width(0.0), 60.0, "one arrow");
        assert_eq!(Cap::Down.width(99.0), Cap::Up.width(0.0));
        assert_eq!(
            (Cap::Back.word(), Cap::LeftRight.word()),
            (Some("BACK"), None)
        );
    }
}
