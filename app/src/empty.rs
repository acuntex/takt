//! The empty screens: what they say and where each piece sits. Pure; `scene` draws it.

use crate::draw::Rect;
use crate::screen::Empty;

const WIDTH: f32 = 1920.0;
const HEIGHT: f32 = 1080.0;
pub const SYMBOL: f32 = 200.0;
const AFTER_SYMBOL: f32 = 44.0;
const AFTER_TITLE: f32 = 18.0;
const AFTER_HINT: f32 = 44.0;
const AFTER_BODY: f32 = 56.0;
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
        Empty::Restart => (
            "TAKT NEEDS ONE RESTART",
            "The player is not running yet. Reboot the TV once to finish the installation; after \
             that Music Assistant can stream to Takt without opening this app."
                .to_owned(),
            false,
        ),
        Empty::Stalled => (
            "WAITING FOR TAKT",
            "Not running yet. Reboot the TV once to finish the installation".to_owned(),
            true,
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
    /// The lines of the body: just `hint`, or the restart screen's wrapped paragraph.
    pub body: Vec<Rect>,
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
        body: vec![hint_rect],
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

/// The restart hint's two buttons, side by side under the body, and the failure note below them.
/// Fixed: the body is three lines at 1200 px, and the column is centred for that.
pub const BUTTONS: [Rect; 2] = [
    Rect {
        x: 644.0,
        y: 803.0,
        w: 300.0,
        h: 72.0,
    },
    Rect {
        x: 976.0,
        y: 803.0,
        w: 300.0,
        h: 72.0,
    },
];
pub const NOTE_Y: f32 = 907.0;
/// The body's width, and the distance from one body line to the next.
pub const BODY_WIDTH: i32 = 1200;
const BODY_PITCH: f32 = 52.0;
/// Where the body starts when it has three lines of 46: the column's top is 205.
const BODY_LINES: f32 = 3.0;

/// The restart screen's column: the symbol, the title and the wrapped body (no dots, no identity).
pub fn restart_layout(title: (f32, f32), lines: &[(f32, f32)]) -> Column {
    let line_h = lines.first().map_or(0.0, |l| l.1);
    let body = (BODY_LINES - 1.0) * BODY_PITCH + line_h;
    let total = SYMBOL + AFTER_SYMBOL + title.1 + AFTER_TITLE + body + AFTER_BODY + BUTTONS[0].h;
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
    y += title.1 + AFTER_TITLE;
    let lines = lines
        .iter()
        .enumerate()
        .map(|(i, (w, h))| centred(*w, y + i as f32 * BODY_PITCH, *h))
        .collect();
    let none = Rect {
        x: 0.0,
        y: 0.0,
        w: 0.0,
        h: 0.0,
    };
    Column {
        symbol,
        title: title_rect,
        dots: [none; 3],
        hint: none,
        body: lines,
        identity_dot: none,
        identity: none,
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

    #[test]
    fn restart_copy_has_the_title_and_the_body_of_the_design() {
        let c = copy(Empty::Restart, "", "");
        assert_eq!(c.title, "TAKT NEEDS ONE RESTART");
        assert_eq!(
            c.hint,
            "The player is not running yet. Reboot the TV once to finish the installation; after \
             that Music Assistant can stream to Takt without opening this app."
        );
        assert!(!c.dots && c.identity.is_none());
    }

    #[test]
    fn waiting_after_not_now_says_not_running_yet() {
        let c = copy(Empty::Stalled, "", "");
        assert_eq!(c.title, "WAITING FOR TAKT");
        assert_eq!(
            c.hint,
            "Not running yet. Reboot the TV once to finish the installation"
        );
        assert!(c.dots);
    }

    #[test]
    fn the_restart_column_puts_the_body_lines_52_apart_and_the_buttons_at_y803() {
        let lines = [(1100.0, 46.0), (1150.0, 46.0), (600.0, 46.0)];
        let c = restart_layout((1000.0, 130.0), &lines);
        assert_eq!(c.symbol.y, 205.0);
        assert_eq!(c.title.y, 449.0);
        let ys: Vec<f32> = c.body.iter().map(|r| r.y).collect();
        assert_eq!(ys, [597.0, 649.0, 701.0]);
        assert_eq!(c.body[0].x, (1920.0 - 1100.0) / 2.0, "each line centred");
        let at = |r: &Rect| (r.x, r.y, r.w, r.h);
        assert_eq!(at(&BUTTONS[0]), (644.0, 803.0, 300.0, 72.0));
        assert_eq!(at(&BUTTONS[1]), (976.0, 803.0, 300.0, 72.0));
        assert_eq!(NOTE_Y, 907.0);
        let last = c.body[2].y + c.body[2].h;
        assert_eq!(
            BUTTONS[0].y - last,
            56.0,
            "56 between the body and the buttons"
        );
    }
}
