//! The empty screens: what they say and where each piece sits. Pure; `scene` draws it.

use crate::draw::Rect;
use crate::screen::Empty;

const WIDTH: f32 = 1920.0;
const HEIGHT: f32 = 1080.0;
pub const SYMBOL: f32 = 200.0;
const AFTER_SYMBOL: f32 = 44.0;
const AFTER_TITLE: f32 = 18.0;
const AFTER_HINT: f32 = 44.0;
pub const DOT: f32 = 14.0;
const DOT_GAP: f32 = 10.0;
const BEFORE_DOTS: f32 = 16.0;
pub const IDENTITY_DOT: f32 = 16.0;
const IDENTITY_GAP: f32 = 16.0;

/// The words of one empty screen.
#[derive(Debug, PartialEq, Eq)]
pub struct Words {
    pub title: &'static str,
    pub hint: String,
    /// "{player} · {server}", or what is known of it.
    pub identity: Option<String>,
    /// The three pulsing dots after the title.
    pub dots: bool,
    /// The identity dot is neon (connected) instead of sand.
    pub neon: bool,
}

pub fn copy(kind: Empty, server: &str, player: &str) -> Words {
    let (title, hint, dots) = match kind {
        Empty::Waiting => ("WAITING FOR TAKT", "Starting up".to_owned(), true),
        Empty::Connecting => (
            "CONNECTING",
            if server.is_empty() {
                "Looking for Music Assistant".to_owned()
            } else {
                format!("Looking for Music Assistant at {server}")
            },
            true,
        ),
        Empty::Nothing => (
            "NOTHING PLAYING",
            "Start something from Music Assistant on your phone".to_owned(),
            false,
        ),
        Empty::Error => (
            "SOMETHING WENT WRONG",
            "Takt keeps trying. Check Music Assistant".to_owned(),
            false,
        ),
    };
    let identity = match (player.is_empty(), server.is_empty()) {
        (true, true) => None,
        (false, true) => Some(player.to_owned()),
        (true, false) => Some(server.to_owned()),
        (false, false) => Some(format!("{player} · {server}")),
    };
    Words {
        title,
        hint,
        identity,
        dots,
        neon: kind == Empty::Nothing,
    }
}

/// Where the pieces go, from the sizes of the rendered texts (width, height).
#[derive(Debug)]
pub struct Column {
    pub symbol: Rect,
    pub title: Rect,
    /// The three dots, left to right.
    pub dots: [Rect; 3],
    pub hint: Rect,
    pub identity_dot: Rect,
    pub identity: Rect,
}

pub fn layout(title: (f32, f32), hint: (f32, f32), identity: Option<(f32, f32)>) -> Column {
    let identity_h = identity.map_or(0.0, |(_, h)| h);
    let tail = identity.map_or(0.0, |_| AFTER_HINT + identity_h);
    let total = SYMBOL + AFTER_SYMBOL + title.1 + AFTER_TITLE + hint.1 + tail;
    let mut y = (HEIGHT - total) / 2.0;
    let centred = |w: f32, y: f32, h: f32| Rect {
        x: (WIDTH - w) / 2.0,
        y,
        w,
        h,
    };
    let symbol = centred(SYMBOL, y, SYMBOL);
    y += SYMBOL + AFTER_SYMBOL;
    let title_rect = centred(title.0, y, title.1);
    let dot_y = y + title.1 / 2.0 - DOT / 2.0;
    let dot_x = title_rect.x + title.0 + BEFORE_DOTS;
    let dots = [0.0, 1.0, 2.0].map(|i| Rect {
        x: dot_x + i * (DOT + DOT_GAP),
        y: dot_y,
        w: DOT,
        h: DOT,
    });
    y += title.1 + AFTER_TITLE;
    let hint_rect = centred(hint.0, y, hint.1);
    y += hint.1 + AFTER_HINT;
    let (iw, ih) = identity.unwrap_or((0.0, 0.0));
    let whole = IDENTITY_DOT + IDENTITY_GAP + iw;
    let left = (WIDTH - whole) / 2.0;
    Column {
        symbol,
        title: title_rect,
        dots,
        hint: hint_rect,
        identity_dot: Rect {
            x: left,
            y: y + ih / 2.0 - IDENTITY_DOT / 2.0,
            w: IDENTITY_DOT,
            h: IDENTITY_DOT,
        },
        identity: Rect {
            x: left + IDENTITY_DOT + IDENTITY_GAP,
            y,
            w: iw,
            h: ih,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_has_its_words() {
        let c = copy(Empty::Connecting, "192.0.2.10:8927", "Living Room");
        assert_eq!(c.title, "CONNECTING");
        assert_eq!(c.hint, "Looking for Music Assistant at 192.0.2.10:8927");
        assert_eq!(c.identity.as_deref(), Some("Living Room · 192.0.2.10:8927"));
        assert!(c.dots && !c.neon);
        let c = copy(Empty::Nothing, "192.0.2.10:8927", "Living Room");
        assert_eq!(c.title, "NOTHING PLAYING");
        assert_eq!(c.hint, "Start something from Music Assistant on your phone");
        assert!(!c.dots && c.neon);
        let c = copy(Empty::Waiting, "", "");
        assert_eq!((c.title, c.dots), ("WAITING FOR TAKT", true));
        let c = copy(Empty::Error, "", "");
        assert_eq!((c.title, c.dots), ("SOMETHING WENT WRONG", false));
    }

    #[test]
    fn missing_identity_parts_are_left_out() {
        assert_eq!(copy(Empty::Nothing, "", "").identity, None);
        assert_eq!(
            copy(Empty::Nothing, "", "Living Room").identity.as_deref(),
            Some("Living Room")
        );
        let c = copy(Empty::Connecting, "", "Living Room");
        assert_eq!(c.hint, "Looking for Music Assistant");
        assert_eq!(
            copy(Empty::Nothing, "192.0.2.10:8927", "")
                .identity
                .as_deref(),
            Some("192.0.2.10:8927")
        );
    }

    #[test]
    fn the_column_is_centred_with_the_designed_gaps() {
        let c = layout((700.0, 130.0), (800.0, 46.0), Some((600.0, 36.0)));
        assert_eq!(c.symbol.h, 200.0);
        assert_eq!(c.symbol.x + c.symbol.w / 2.0, 960.0);
        assert_eq!(c.title.y - (c.symbol.y + c.symbol.h), 44.0);
        assert_eq!(c.hint.y - (c.title.y + c.title.h), 18.0);
        assert_eq!(c.identity.y - (c.hint.y + c.hint.h), 44.0);
        let top = c.symbol.y;
        let bottom = c.identity.y + c.identity.h;
        assert!((top - (1080.0 - bottom)).abs() < 0.01, "centred both ways");
        // The dots: 16 after the title, 14 wide, 10 apart, centred on the title's height.
        assert_eq!(c.dots[0].x, c.title.x + c.title.w + 16.0);
        assert_eq!(c.dots[1].x - c.dots[0].x, 24.0);
        assert_eq!(c.dots[0].y + 7.0, c.title.y + 65.0);
        // The identity row is centred as a whole: dot, 16, text.
        assert_eq!(c.identity_dot.x, (1920.0 - (16.0 + 16.0 + 600.0)) / 2.0);
        assert_eq!(c.identity.x, c.identity_dot.x + 32.0);
        assert_eq!(
            c.identity_dot.y + 8.0,
            c.identity.y + 18.0,
            "the dot sits on the middle of the text"
        );
    }

    #[test]
    fn without_an_identity_the_column_ends_at_the_hint() {
        let c = layout((700.0, 130.0), (800.0, 46.0), None);
        let bottom = c.hint.y + c.hint.h;
        assert!((c.symbol.y - (1080.0 - bottom)).abs() < 0.01);
    }
}
