//! Where the settings sheet and About stand, for drawing and hit test alike. The stage moves aside
//! for them by the same share.

use crate::draw::{Rect, WIDTH};
use crate::settings::Row;

/// The sheet's hard left edge when it is in, and how far the stage moves left for it.
pub const SHEET_X: f32 = 800.0;
pub const SLIDE: f32 = 480.0;
/// The content's edges, and the title's baseline.
pub const CONTENT_X: f32 = 880.0;
pub const CONTENT_RIGHT: f32 = 1824.0;
pub const TITLE_Y: f32 = 112.0;
/// Six rows from one template: PIN, Server, Player name, TV audio delay, beat reaction, About.
pub const ROWS: usize = 6;
/// Where each row stands, top to bottom: drawing and hit test take them by name.
pub const PIN: usize = 0;
pub const SERVER: usize = 1;
pub const NAME: usize = 2;
pub const DELAY: usize = 3;
pub const REACTION: usize = 4;
pub const ABOUT: usize = 5;
/// The rows with a stepper.
pub const STEPPERS: [usize; 2] = [DELAY, REACTION];
pub const ROW_H: f32 = 104.0;
const FIRST_ROW: f32 = 150.0;
/// From a row's top to its label and to its value.
pub const LABEL_DOWN: f32 = 20.0;
pub const VALUE_DOWN: f32 = 52.0;
/// The one help line's baseline, 40 px under the last row; the legends' middle.
pub const HELP_Y: f32 = FIRST_ROW + ROW_H * ROWS as f32 + 40.0;
pub const LEGEND_Y: f32 = 1000.0;
/// A button, the value pill of a stepper, and an arrow's place at each end of the pill.
const BUTTON: (f32, f32) = (200.0, 72.0);
const PILL_W: f32 = 300.0;
const ARROW_W: f32 = 72.0;
const BUTTON_GAP: f32 = 24.0;
/// How far a focused row's fill reaches past the content, and its corners.
const FILL_OUT: f32 = 22.0;
pub const FILL_RADIUS: f32 = 16.0;
const DONE_Y: f32 = 872.0;
/// The room the caret takes after a draft.
const CARET_ROOM: f32 = 15.0;

/// The sheet's left edge, `open` of the way in (0 to 1).
pub fn left(open: f32) -> f32 {
    WIDTH as f32 + (SHEET_X - WIDTH as f32) * open
}

pub fn row_top(row: usize) -> f32 {
    FIRST_ROW + ROW_H * row as f32
}

/// The fill behind a focused stepper row.
pub fn row_fill(row: usize) -> Rect {
    Rect {
        x: CONTENT_X - FILL_OUT,
        y: row_top(row) + 2.0,
        w: CONTENT_RIGHT - CONTENT_X + 2.0 * FILL_OUT,
        h: ROW_H - 4.0,
    }
}

/// A control of width `w` centred in `row`, `from_right` px left of the content's edge.
fn control(row: usize, w: f32, from_right: f32) -> Rect {
    Rect {
        x: CONTENT_RIGHT - from_right - w,
        y: row_top(row) + (ROW_H - BUTTON.1) / 2.0,
        w,
        h: BUTTON.1,
    }
}

/// The button at the right of `row`: Reveal, Change, Open.
pub fn button(row: usize) -> Rect {
    control(row, BUTTON.0, 0.0)
}

/// Save, left of Cancel while the name is edited.
pub fn save_button() -> Rect {
    control(NAME, BUTTON.0, BUTTON.0 + BUTTON_GAP)
}

pub fn cancel_button() -> Rect {
    button(NAME)
}

/// The value of a stepper row with its two arrows.
pub fn value_pill(row: usize) -> Rect {
    control(row, PILL_W, 0.0)
}

pub fn arrow_less(row: usize) -> Rect {
    control(row, ARROW_W, PILL_W - ARROW_W)
}

pub fn arrow_more(row: usize) -> Rect {
    control(row, ARROW_W, 0.0)
}

pub fn done_button() -> Rect {
    Rect {
        x: CONTENT_X,
        y: DONE_Y,
        w: CONTENT_RIGHT - CONTENT_X,
        h: BUTTON.1,
    }
}

/// The widest the player's name may be drawn, with the buttons beside it.
pub fn name_room(editing: bool) -> f32 {
    let button = if editing {
        save_button().x - CARET_ROOM
    } else {
        button(NAME).x
    };
    button - BUTTON_GAP - CONTENT_X
}

/// The control under a point of the sheet; `editing` while the name is being typed.
pub fn hit(x: f32, y: f32, editing: bool) -> Option<Row> {
    let name = if editing {
        [(save_button(), Row::Name), (cancel_button(), Row::Cancel)]
    } else {
        [(button(NAME), Row::Name), (button(NAME), Row::Name)]
    };
    [
        (button(PIN), Row::Pin),
        (arrow_less(DELAY), Row::Less),
        (arrow_more(DELAY), Row::More),
        (arrow_less(REACTION), Row::ReactLess),
        (arrow_more(REACTION), Row::ReactMore),
        (button(ABOUT), Row::About),
        (done_button(), Row::Done),
    ]
    .into_iter()
    .chain(name)
    .find(|(r, _)| r.contains(x, y))
    .map(|(_, row)| row)
}

/// About: the sheet in cream, everything centred.
pub mod about {
    use super::{SHEET_X, WIDTH};

    pub const MIDDLE: f32 = (SHEET_X + WIDTH as f32) / 2.0;
    /// The logo's top and bottom.
    pub const SYMBOL: (f32, f32) = (104.0, 216.0);
    /// Baselines: the wordmark, the tagline, the slogan, the name's two lines, the credits.
    pub const TITLE: f32 = 340.0;
    pub const TAGLINE: f32 = 400.0;
    /// The rule's top; it is 140 x 6 px.
    pub const RULE: f32 = 440.0;
    pub const SLOGAN: f32 = 545.0;
    pub const NAME: [f32; 2] = [618.0, 662.0];
    pub const CREDITS: [f32; 3] = [737.0, 777.0, 817.0];
}

/// About's Close button.
pub fn close_button() -> Rect {
    Rect {
        x: about::MIDDLE - 120.0,
        y: 862.0,
        w: 240.0,
        h: 76.0,
    }
}

/// About's only target.
pub fn about_hit(x: f32, y: f32) -> Option<Row> {
    close_button().contains(x, y).then_some(Row::Close)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::{HEIGHT, WIDTH};

    fn middle(r: Rect) -> (f32, f32) {
        (r.x + r.w / 2.0, r.y + r.h / 2.0)
    }

    fn at(r: Rect, editing: bool) -> Option<Row> {
        let (x, y) = middle(r);
        hit(x, y, editing)
    }

    #[test]
    fn the_sheet_comes_in_from_the_right_edge() {
        assert_eq!(left(0.0), WIDTH as f32);
        assert_eq!(left(1.0), SHEET_X);
        for share in [0.0, 0.25, 0.5, 1.0] {
            assert!(left(share) <= WIDTH as f32 - SLIDE * share, "{share}");
        }
    }

    #[test]
    fn the_pointer_finds_every_control_and_nothing_else() {
        assert_eq!(at(button(PIN), false), Some(Row::Pin));
        assert_eq!(at(button(NAME), false), Some(Row::Name));
        assert_eq!(at(button(ABOUT), false), Some(Row::About));
        assert_eq!(at(arrow_less(DELAY), false), Some(Row::Less));
        assert_eq!(at(arrow_more(DELAY), false), Some(Row::More));
        assert_eq!(at(arrow_less(REACTION), false), Some(Row::ReactLess));
        assert_eq!(at(arrow_more(REACTION), false), Some(Row::ReactMore));
        assert_eq!(at(done_button(), false), Some(Row::Done));
        // While the name is edited: Save left of Cancel, as Left and Right move between them.
        assert_eq!(at(save_button(), true), Some(Row::Name));
        assert_eq!(at(cancel_button(), true), Some(Row::Cancel));
        assert!(save_button().x + save_button().w < cancel_button().x);
        assert_eq!(hit(SHEET_X - 1.0, middle(button(PIN)).1, false), None);
        assert_eq!(hit(CONTENT_X + 5.0, row_top(0) + 5.0, false), None);
        let (value_x, value_y) = middle(value_pill(DELAY));
        assert_eq!(hit(value_x, value_y, false), None, "the value itself");
    }

    #[test]
    fn six_rows_one_template_then_the_help_line_done_and_the_legends() {
        for row in 0..ROWS {
            assert_eq!(row_top(row), row_top(0) + ROW_H * row as f32);
        }
        assert_eq!(HELP_Y, row_top(ROWS) + 40.0);
        assert!(done_button().y > HELP_Y);
        let cap = crate::plane::legend::HEIGHT;
        assert!(done_button().y + done_button().h < LEGEND_Y - cap / 2.0);
        assert!(LEGEND_Y + cap / 2.0 <= HEIGHT as f32 - 54.0, "safe area");
        assert!(CONTENT_RIGHT <= WIDTH as f32 - 96.0, "safe area");
    }

    #[test]
    fn controls_end_at_the_right_edge_and_are_centred_in_their_rows() {
        for (row, r) in [
            (PIN, button(PIN)),
            (NAME, button(NAME)),
            (ABOUT, button(ABOUT)),
        ] {
            assert_eq!(r.x + r.w, CONTENT_RIGHT);
            assert_eq!(middle(r).1, row_top(row) + ROW_H / 2.0);
        }
        for row in STEPPERS {
            let pill = value_pill(row);
            assert_eq!(pill.x + pill.w, CONTENT_RIGHT);
            assert_eq!(middle(pill).1, row_top(row) + ROW_H / 2.0);
            assert_eq!(arrow_less(row).x, pill.x);
            assert_eq!(arrow_more(row).x + arrow_more(row).w, pill.x + pill.w);
        }
    }

    #[test]
    fn a_row_s_fill_reaches_past_the_content_and_stays_off_the_rules() {
        for row in STEPPERS {
            let fill = row_fill(row);
            assert_eq!(fill.x, CONTENT_X - 22.0);
            assert_eq!(fill.x + fill.w, CONTENT_RIGHT + 22.0);
            assert_eq!(fill.y, row_top(row) + 2.0);
            assert_eq!(fill.y + fill.h, row_top(row + 1) - 2.0);
        }
    }

    #[test]
    fn done_spans_the_content() {
        let done = done_button();
        assert_eq!((done.x, done.x + done.w), (CONTENT_X, CONTENT_RIGHT));
    }

    #[test]
    fn a_focused_value_and_its_ring_stay_in_the_row_s_fill() {
        use crate::button::{Shape, GROW, RING_GAP};
        for row in STEPPERS {
            let pill = Shape::pill(value_pill(row)).scaled(1.0 + GROW);
            let out = pill.radius + RING_GAP;
            let fill = row_fill(row);
            assert!(pill.a.0 - out >= fill.x && pill.b.0 + out <= fill.x + fill.w);
            assert!(pill.a.1 - out >= fill.y && pill.a.1 + out <= fill.y + fill.h);
            assert!(fill.x >= SHEET_X && fill.x + fill.w <= WIDTH as f32);
        }
    }

    #[test]
    fn the_name_leaves_room_for_the_draft_left_of_save() {
        assert!(name_room(true) >= 400.0);
        assert!(name_room(false) > name_room(true));
        // The caret and the gap to Save.
        assert_eq!(CONTENT_X + name_room(true), save_button().x - 15.0 - 24.0);
    }

    #[test]
    fn about_runs_top_to_bottom_without_touching() {
        let ys = [
            about::SYMBOL.0,
            about::SYMBOL.1,
            about::TITLE,
            about::TAGLINE,
            about::RULE,
            about::SLOGAN,
            about::NAME[0],
            about::NAME[1],
            about::CREDITS[0],
            about::CREDITS[2],
        ];
        assert!(ys.windows(2).all(|w| w[0] < w[1]), "{ys:?}");
        let close = close_button();
        assert!(close.y > about::CREDITS[2]);
        assert!(close.y + close.h < LEGEND_Y - crate::plane::legend::HEIGHT / 2.0);
        assert_eq!(about::MIDDLE, 1360.0);
        assert_eq!(middle(close).0, about::MIDDLE);
    }

    #[test]
    fn about_takes_the_pointer_on_close_only() {
        let (x, y) = middle(close_button());
        assert_eq!(about_hit(x, y), Some(Row::Close));
        assert_eq!(about_hit(close_button().x - 1.0, y), None);
        assert_eq!(about_hit(SHEET_X + 5.0, 5.0), None);
    }
}
