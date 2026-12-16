//! The texts under the plane: the time and the knowledge line below the cover, artist and album
//! below the title. Sizes and baselines; the words come from the view and from `knowledge`.

use super::layout::Layout;
use super::{cover, title};
use crate::dock_draw::clock;
use crate::draw::Rect;
use crate::screen::Mode;

/// Anton for the time; the body face for the rest.
pub const TIME_SIZE: i32 = 68;
pub const TOTAL_SIZE: i32 = 34;
/// From the end of the time to the total.
pub const TOTAL_GAP: f32 = 18.0;
pub const ARTIST_SIZE: i32 = 44;
pub const ALBUM_SIZE: i32 = 34;
pub const KNOWLEDGE_SIZE: i32 = 28;
/// The knowledge line's letter spacing per size.
pub const TRACKING: f32 = 0.08;
/// Baselines below the plane.
const TIME_BELOW: f32 = 156.0;
const KNOWLEDGE_BELOW: f32 = 210.0;
const ARTIST_BELOW: f32 = 150.0;
const ALBUM_BELOW: f32 = 204.0;

/// Where a text starts: its left edge and its baseline.
pub type At = (f32, f32);

/// The four texts' places.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Places {
    pub time: At,
    pub knowledge: At,
    pub artist: At,
    pub album: At,
}

impl Places {
    /// All four `by` px further down, off the screen for the settings sheet.
    pub fn lowered(self, by: f32) -> Self {
        let down = |(x, y): At| (x, y + by);
        Self {
            time: down(self.time),
            knowledge: down(self.knowledge),
            artist: down(self.artist),
            album: down(self.album),
        }
    }
}

pub fn places(layout: Layout) -> Places {
    let below = |x: f32, by: f32| (layout.x(x), layout.plane() + by);
    Places {
        time: below(cover::X, TIME_BELOW),
        knowledge: below(cover::X, KNOWLEDGE_BELOW),
        artist: below(title::X, ARTIST_BELOW),
        album: below(title::X, ALBUM_BELOW),
    }
}

/// What stands before the knowledge line in place of nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// Two bars before `PAUSED`.
    Pause,
    /// A red dot before `OFFLINE · RECONNECTING`.
    Offline,
}

/// The pause's bars: each this wide and high, this far apart.
pub const BAR: (f32, f32) = (8.0, 22.0);
pub const BAR_GAP: f32 = 6.0;
/// The offline dot's radius.
pub const DOT: f32 = 10.0;
/// From the line's start to its words, after each mark.
const AFTER_PAUSE: f32 = 38.0;
const AFTER_DOT: f32 = 34.0;

/// The mark of `mode`, if it has one.
pub fn mark(mode: Mode) -> Option<Mark> {
    match mode {
        Mode::Paused => Some(Mark::Pause),
        Mode::Offline => Some(Mark::Offline),
        Mode::Playing | Mode::Brand(_) => None,
    }
}

/// The pause's two bars with the line's baseline at `at`.
pub fn bars((x, y): At) -> [Rect; 2] {
    let bar = |x| Rect {
        x,
        y: y - BAR.1,
        w: BAR.0,
        h: BAR.1,
    };
    [bar(x), bar(x + BAR.0 + BAR_GAP)]
}

/// The offline dot's centre with the line's baseline at `at`.
pub fn dot((x, y): At) -> (f32, f32) {
    (x + DOT, y - DOT)
}

/// Where the line's words start, with `mark` before them.
pub fn words_at((x, y): At, mark: Option<Mark>) -> At {
    let after = match mark {
        None => 0.0,
        Some(Mark::Pause) => AFTER_PAUSE,
        Some(Mark::Offline) => AFTER_DOT,
    };
    (x + after, y)
}

/// The time played.
pub fn time(position_ms: u64) -> String {
    clock(position_ms)
}

/// The track's length after the time.
pub fn total(duration_ms: u64) -> String {
    format!("/ {}", clock(duration_ms))
}

/// The knowledge line's spacing in whole pixels.
pub fn tracking() -> i32 {
    (TRACKING * KNOWLEDGE_SIZE as f32).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pause_or_a_lost_link_marks_the_line() {
        use crate::screen::Empty;
        assert_eq!(mark(Mode::Paused), Some(Mark::Pause));
        assert_eq!(mark(Mode::Offline), Some(Mark::Offline));
        assert_eq!(mark(Mode::Playing), None);
        assert_eq!(mark(Mode::Brand(Empty::Nothing)), None);
    }

    #[test]
    fn the_marks_stand_on_the_baseline_before_the_words() {
        let at = (96.0, 810.0);
        let [a, b] = bars(at);
        assert_eq!((a.x, a.w, a.h), (at.0, BAR.0, BAR.1));
        assert_eq!(a.y + a.h, at.1, "standing on the baseline");
        assert_eq!((b.x, b.y, b.w, b.h), (a.x + BAR.0 + BAR_GAP, a.y, a.w, a.h));
        assert_eq!(dot(at), (at.0 + DOT, at.1 - DOT));
        assert_eq!(words_at(at, None), at);
        assert_eq!(words_at(at, Some(Mark::Pause)), (at.0 + AFTER_PAUSE, at.1));
        assert_eq!(words_at(at, Some(Mark::Offline)), (at.0 + AFTER_DOT, at.1));
        // The words clear the marks.
        assert!(words_at(at, Some(Mark::Pause)).0 > b.x + b.w);
        assert!(words_at(at, Some(Mark::Offline)).0 > dot(at).0 + DOT);
    }

    #[test]
    fn the_line_is_spaced_by_two_pixels() {
        assert_eq!(tracking(), 2);
    }

    #[test]
    fn time_and_total_read_as_the_reference() {
        assert_eq!(time(0), "0:00");
        assert_eq!(time(61_999), "1:01");
        assert_eq!(total(3_725_000), "/ 1:02:05");
    }

    #[test]
    fn the_texts_stand_under_cover_and_title_and_drift_with_the_stage() {
        let rest = places(Layout { dx: 0.0, dy: 0.0 });
        let moved = places(Layout {
            dx: -30.0,
            dy: 10.0,
        });
        assert_eq!(rest.time.0, cover::X);
        assert_eq!(rest.knowledge.0, cover::X);
        assert_eq!(rest.artist.0, title::X);
        assert_eq!(rest.album.0, title::X);
        // Each below the one above it, all below the plane.
        assert!(rest.time.1 > crate::plane::layout::PLANE);
        assert!(rest.knowledge.1 > rest.time.1);
        assert!(rest.album.1 > rest.artist.1);
        assert_eq!(moved.time, (rest.time.0 - 30.0, rest.time.1 + 10.0));
        assert_eq!(moved.album, (rest.album.0 - 30.0, rest.album.1 + 10.0));
    }

    #[test]
    fn lowered_texts_keep_their_places_across_and_go_down_together() {
        let rest = places(Layout { dx: 3.0, dy: 2.0 });
        let low = rest.lowered(100.0);
        assert_eq!(low.time, (rest.time.0, rest.time.1 + 100.0));
        assert_eq!(low.knowledge, (rest.knowledge.0, rest.knowledge.1 + 100.0));
        assert_eq!(low.artist, (rest.artist.0, rest.artist.1 + 100.0));
        assert_eq!(low.album, (rest.album.0, rest.album.1 + 100.0));
    }
}
