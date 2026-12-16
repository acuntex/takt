//! The texts under the plane: the time and the knowledge line below the cover, artist and album
//! below the title. Sizes and baselines; the words come from the view and from `knowledge`.

use super::layout::Layout;
use super::{cover, title};
use crate::dock_draw::clock;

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

pub fn places(layout: Layout) -> Places {
    let below = |x: f32, by: f32| (layout.x(x), layout.plane() + by);
    Places {
        time: below(cover::X, TIME_BELOW),
        knowledge: below(cover::X, KNOWLEDGE_BELOW),
        artist: below(title::X, ARTIST_BELOW),
        album: below(title::X, ALBUM_BELOW),
    }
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
}
