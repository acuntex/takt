//! Draws the settings sheet from its model: header, six rows, the help line, Done and the key
//! hints. Where everything stands is `sheet`; flat shapes go into one batch, texts over it.

use std::time::Instant;

use crate::batch::Batch;
use crate::button::{self, button_scale, Feel, Rest, Shape, FOCUS, FOCUS_MS};
use crate::colours::{CREAM, DANGER, INK, NEON, SAND};
use crate::draw::{tint, Rect, Renderer};
use crate::label::Label;
use crate::palette::mix;
use crate::plane::controls::{self, Glyph};
use crate::plane::legend;
use crate::plane::legend_draw::Legends;
use crate::react::Intensity;
use crate::screen::Link;
use crate::settings::{Row, LEVELS, MAX_DELAY_MS};
use crate::sheet::{self, CONTENT_RIGHT, CONTENT_X, HELP_Y, ROWS};
use crate::text::{Face, Fonts};
use crate::wrap::ellipsize;

const TITLE_SIZE: i32 = 64;
/// From the title to the player and version beside it.
const AFTER_TITLE: f32 = 36.0;
const LABEL_SIZE: i32 = 26;
const LABEL_TRACKING: i32 = 3;
const VALUE_SIZE: i32 = 36;
const NOTE_SIZE: i32 = 26;
const BUTTON_SIZE: i32 = 30;
const PIN_SIZE: i32 = 60;
const PIN_TRACKING: i32 = 7;
/// The PIN's hidden dots: radius, pitch, and their middle under the value's top.
const PIN_DOT: f32 = 9.0;
const PIN_PITCH: f32 = 44.0;
const PIN_MIDDLE: f32 = 22.0;
/// The revealed digits' baseline under the value's top.
const PIN_BASELINE: f32 = 48.0;
/// The server's widest address before an ellipsis.
const SERVER_MAX_W: i32 = 640;
const LINK_DOT: f32 = 8.0;
const RULE: f32 = 2.0;
/// A stepper's arrows: half their size.
const ARROW: f32 = 13.0;
/// The caret, and how long it is on and off.
const CARET: (f32, f32) = (3.0, 36.0);
const CARET_MS: f32 = 500.0;
const UNDERLINE: f32 = 3.0;
/// Shares of cream on the sheet: the rules, the focused row, a button's outline, the help line
/// and the legends.
const RULE_MIX: f32 = 0.12;
const ROW_MIX: f32 = 0.10;
const OUTLINE_MIX: f32 = 0.4;
const HELP_MIX: f32 = 0.62;
const LEGEND_MIX: f32 = 0.55;
/// A resting arrow's share of sand; at a range's end it is fainter still.
const ARROW_MIX: f32 = 0.45;
const END_MIX: f32 = 0.2;
/// The share of ink of an arrow at a range's end on the focused pill.
const END_INK: f32 = 0.35;
const OUTLINE: f32 = 2.0;

/// What the drawing needs from the app each frame.
pub struct Show<'a> {
    pub now: Instant,
    /// 0 closed, 1 open: the sheet slides in from the right.
    pub amount: f32,
    pub focus: Row,
    pub pressed: Option<Row>,
    /// The PIN's digits when revealed and known.
    pub pin: Option<&'a str>,
    pub revealed: bool,
    pub server: &'a str,
    pub link: Link,
    pub player: &'a str,
    /// The name being typed, while the keyboard is open.
    pub draft: Option<&'a str>,
    /// Whether the "Saved" note shows.
    pub saved: bool,
    pub delay_ms: u16,
    pub reaction: Intensity,
    /// The app's version.
    pub version: &'a str,
}

/// The line beside the title: the player, once it is known, and the version,
/// with a long name cut so that the line keeps within `room`.
fn header(player: &str, version: &str, room: i32, width: &dyn Fn(&str) -> i32) -> String {
    if player.is_empty() {
        return format!("Takt {version}");
    }
    let rest = format!(" \u{b7} Takt {version}");
    format!("{}{rest}", ellipsize(player, room - width(&rest), width))
}

/// The note under the rows: the focused row's, the edit's, or that the name was saved.
fn help_for(show: &Show) -> &'static str {
    if show.draft.is_some() {
        return "Save sends it with the PIN; Back cancels";
    }
    if show.saved {
        return "Saved \u{b7} restart the player to apply";
    }
    match show.focus {
        Row::Pin => "Needed to change settings from a phone or laptop",
        Row::Name => "Takes effect after a restart",
        Row::Delay => "Left / Right in 10 ms steps \u{b7} applies at once",
        Row::Reaction => "How strongly the picture moves with the music",
        Row::About => "What Takt is, and credits",
        _ => "",
    }
}

/// Whether the caret shows `ms` into an edit: a cut, half a second on and off.
fn caret_on(ms: f32) -> bool {
    ms.rem_euclid(2.0 * CARET_MS) < CARET_MS
}

/// A rectangle with round corners, as two bars and four discs.
fn rounded(batch: &mut Batch, r: Rect, radius: f32, colour: [u8; 3]) {
    let ink = tint(colour, 1.0);
    let across = Rect {
        y: r.y + radius,
        h: r.h - 2.0 * radius,
        ..r
    };
    let down = Rect {
        x: r.x + radius,
        w: r.w - 2.0 * radius,
        ..r
    };
    batch.rect(across, 0.0, ink);
    batch.rect(down, 0.0, ink);
    for x in [r.x + radius, r.x + r.w - radius] {
        for y in [r.y + radius, r.y + r.h - radius] {
            batch.disc((x, y), radius, 0.0, ink);
        }
    }
}

/// A label with its left edge at `x`, on a baseline or from a top.
fn on_baseline(renderer: &Renderer, fonts: &Fonts, label: &Label, face: Face, (x, y): (f32, f32)) {
    let top = y - fonts.ascent(face, label.size()) as f32;
    from_top(renderer, label, (x, top));
}

fn from_top(renderer: &Renderer, label: &Label, (x, y): (f32, f32)) {
    if let Some(t) = &label.texture {
        let (w, h) = (t.width as f32, t.height as f32);
        let at = Rect {
            x,
            y: y.round(),
            w,
            h,
        };
        renderer.draw(t, at, tint(label.color(), 1.0));
    }
}

/// A label in the middle of a button as it is drawn, scaled with it.
pub fn on_button(renderer: &Renderer, label: &Label, drawn: Shape, height: f32) {
    let Some(t) = &label.texture else {
        return;
    };
    let scale = drawn.radius / (height / 2.0);
    let (w, h) = (t.width as f32 * scale, t.height as f32 * scale);
    let (mx, my) = drawn.middle();
    let at = Rect {
        x: (mx - w / 2.0).round(),
        y: (my - h / 2.0).round(),
        w,
        h,
    };
    renderer.draw(t, at, tint(label.color(), 1.0));
}

fn width(label: &Label) -> f32 {
    label.texture.as_ref().map_or(0.0, |t| t.width as f32)
}

pub struct SettingsArt {
    batch: Batch,
    title: Label,
    sub: Label,
    labels: [Label; ROWS],
    pin: Label,
    server: Label,
    link: Label,
    name: Label,
    delay: Label,
    reaction: Label,
    about: Label,
    /// Reveal, Change, Open and Done, then Cancel.
    words: [Label; 5],
    help: Label,
    legends: Legends,
    /// The focus and the press of each row's control, at `row as usize`.
    feel: [Feel; Row::COUNT],
    /// When the current name edit began, for the caret.
    edit_since: Option<Instant>,
}

impl SettingsArt {
    pub fn build(now: Instant) -> Self {
        Self {
            batch: Batch::default(),
            title: Label::new(),
            sub: Label::new(),
            labels: std::array::from_fn(|_| Label::new()),
            pin: Label::new(),
            server: Label::new(),
            link: Label::new(),
            name: Label::new(),
            delay: Label::new(),
            reaction: Label::new(),
            about: Label::new(),
            words: std::array::from_fn(|_| Label::new()),
            help: Label::new(),
            legends: Legends::new(),
            feel: [Feel::new(now); Row::COUNT],
            edit_since: None,
        }
    }

    pub fn draw(&mut self, renderer: &Renderer, fonts: &Fonts, show: &Show) -> Result<(), String> {
        if show.amount <= 0.0 {
            return Ok(());
        }
        let now = show.now;
        for (row, feel) in [
            Row::Pin,
            Row::Name,
            Row::Cancel,
            Row::Delay,
            Row::Less,
            Row::More,
            Row::Done,
            Row::Reaction,
            Row::ReactLess,
            Row::ReactMore,
            Row::About,
        ]
        .map(|row| (row, row as usize))
        {
            let held = show.pressed == Some(row);
            self.feel[feel].set(now, show.focus == row, held, FOCUS_MS);
        }
        // Everything moves in with the sheet's left edge.
        let dx = sheet::left(show.amount) - sheet::SHEET_X;
        let shifted = |r: Rect| Rect { x: r.x + dx, ..r };
        let x = CONTENT_X + dx;
        let editing = show.draft.is_some();

        self.batch.clear();
        self.batch.rect(
            Rect {
                x: sheet::SHEET_X + dx,
                y: 0.0,
                w: crate::draw::WIDTH as f32 - sheet::SHEET_X,
                h: crate::draw::HEIGHT as f32,
            },
            0.0,
            tint(INK, 1.0),
        );
        for row in sheet::STEPPERS {
            let focus = self.focus_of(row, now);
            if focus > 0.0 {
                let colour = mix(INK, FOCUS, ROW_MIX * focus);
                rounded(
                    &mut self.batch,
                    shifted(sheet::row_fill(row)),
                    sheet::FILL_RADIUS,
                    colour,
                );
            }
        }
        for row in 0..=ROWS {
            let rule = Rect {
                x,
                y: sheet::row_top(row),
                w: CONTENT_RIGHT - CONTENT_X,
                h: RULE,
            };
            // The focused row's fill has no lines across it.
            let covered = sheet::STEPPERS
                .into_iter()
                .any(|r| (row == r || row == r + 1) && self.focus_of(r, now) >= 1.0);
            if !covered {
                self.batch
                    .rect(rule, 0.0, tint(mix(INK, CREAM, RULE_MIX), 1.0));
            }
        }

        // The buttons: Reveal, Change or Save, Open, Done, and Cancel while editing.
        let name_button = if editing {
            sheet::save_button()
        } else {
            sheet::button(sheet::NAME)
        };
        let buttons = [
            Some((sheet::button(sheet::PIN), Row::Pin)),
            Some((name_button, Row::Name)),
            Some((sheet::button(sheet::ABOUT), Row::About)),
            Some((sheet::done_button(), Row::Done)),
            editing.then(|| (sheet::cancel_button(), Row::Cancel)),
        ];
        let mut drawn = [None; 5];
        let rest = Rest {
            fill: INK,
            outline: mix(INK, CREAM, OUTLINE_MIX),
            width: OUTLINE,
        };
        for (slot, entry) in drawn.iter_mut().zip(buttons) {
            if let Some((rect, row)) = entry {
                let feel = &self.feel[row as usize];
                let state = (feel.focused(now), feel.held(now));
                let shape = Shape::pill(shifted(rect));
                let shape = button::draw(&mut self.batch, shape, rest, FOCUS, state);
                *slot = Some((shape, rect.h, state.0));
            }
        }

        // The steppers: the value's pill takes the focus, its arrows with it.
        let at = LEVELS.iter().position(|l| *l == show.reaction).unwrap_or(1);
        let steppers = [
            (
                sheet::DELAY,
                [Row::Less, Row::More],
                [show.delay_ms > 0, show.delay_ms < MAX_DELAY_MS],
            ),
            (
                sheet::REACTION,
                [Row::ReactLess, Row::ReactMore],
                [at > 0, at + 1 < LEVELS.len()],
            ),
        ];
        for (row, arrows, live) in steppers {
            let focus = self.focus_of(row, now);
            let rest = Rest {
                fill: mix(INK, FOCUS, ROW_MIX * focus),
                outline: INK,
                width: 0.0,
            };
            let pill = shifted(sheet::value_pill(row));
            let shape = button::draw(
                &mut self.batch,
                Shape::pill(pill),
                rest,
                FOCUS,
                (focus, 0.0),
            );
            let (mx, my) = shape.middle();
            let reach = shape.radius / (pill.h / 2.0);
            for (side, glyph) in [(0, Glyph::Left), (1, Glyph::Right)] {
                let target = if side == 0 {
                    sheet::arrow_less(row)
                } else {
                    sheet::arrow_more(row)
                };
                let off = shifted(target).x + target.w / 2.0 - (pill.x + pill.w / 2.0);
                let held = self.feel[arrows[side] as usize].held(now);
                let colour = if live[side] {
                    mix(mix(INK, SAND, ARROW_MIX), INK, focus)
                } else {
                    mix(mix(INK, SAND, END_MIX), mix(FOCUS, INK, END_INK), focus)
                };
                let size = ARROW * button_scale(0.0, held, 0.0);
                for part in controls::glyph(glyph, (mx + off * reach, my), size) {
                    self.batch.polygon(&part, 0.0, tint(colour, 1.0));
                }
            }
        }

        // The PIN's dots and the link's dot.
        let value_top = |row: usize| sheet::row_top(row) + sheet::VALUE_DOWN;
        let digits = show.pin.filter(|_| show.revealed);
        if digits.is_none() {
            for i in 0..4 {
                let centre = (
                    x + PIN_DOT + 5.0 + i as f32 * PIN_PITCH,
                    value_top(sheet::PIN) + PIN_MIDDLE,
                );
                self.batch.disc(centre, PIN_DOT, 0.0, tint(CREAM, 1.0));
            }
        }
        let server = ellipsize(show.server, SERVER_MAX_W, &|s| {
            fonts.width(Face::Sans, VALUE_SIZE, s)
        });
        self.server
            .set(renderer, fonts, VALUE_SIZE, &server, CREAM)?;
        let (word, dot) = match show.link {
            Link::Connected => ("Connected", NEON),
            Link::Connecting => ("Connecting", SAND),
            Link::Unreachable => ("Unreachable", DANGER),
        };
        self.link.set(renderer, fonts, NOTE_SIZE, word, SAND)?;
        let server_line = value_top(sheet::SERVER) + fonts.ascent(Face::Sans, VALUE_SIZE) as f32;
        let after = x + width(&self.server) + 34.0;
        self.batch
            .disc((after, server_line - 10.0), LINK_DOT, 0.0, tint(dot, 1.0));

        // The name, and while it is edited its underline and caret.
        let name = ellipsize(
            show.draft.unwrap_or(show.player),
            sheet::name_room(editing) as i32,
            &|s| fonts.width(Face::Sans, VALUE_SIZE, s),
        );
        self.name.set(renderer, fonts, VALUE_SIZE, &name, CREAM)?;
        if editing {
            let since = *self.edit_since.get_or_insert(now);
            let text = width(&self.name);
            let under = Rect {
                x,
                y: value_top(sheet::NAME) + CARET.1 + 6.0,
                w: text,
                h: UNDERLINE,
            };
            self.batch.rect(under, 0.0, tint(NEON, 1.0));
            if caret_on(now.saturating_duration_since(since).as_secs_f32() * 1000.0) {
                let caret = Rect {
                    x: x + text + 4.0,
                    y: value_top(sheet::NAME) + 3.0,
                    w: CARET.0,
                    h: CARET.1,
                };
                self.batch.rect(caret, 0.0, tint(CREAM, 1.0));
            }
        } else {
            self.edit_since = None;
        }
        renderer.batch(&self.batch);

        // The texts.
        let title = &mut self.title;
        title.set_face(
            renderer,
            fonts,
            Face::Display,
            TITLE_SIZE,
            "SETTINGS",
            CREAM,
        )?;
        on_baseline(renderer, fonts, title, Face::Display, (x, sheet::TITLE_Y));
        let beside = (x + width(&self.title) + AFTER_TITLE, sheet::TITLE_Y);
        let room = sheet::CONTENT_RIGHT - beside.0 + x - sheet::CONTENT_X;
        let sub = header(show.player, show.version, room as i32, &|s| {
            fonts.width(Face::Sans, NOTE_SIZE, s)
        });
        self.sub.set(renderer, fonts, NOTE_SIZE, &sub, SAND)?;
        on_baseline(renderer, fonts, &self.sub, Face::Sans, beside);
        let names = [
            "SETUP PIN",
            "SERVER",
            "PLAYER NAME",
            "TV AUDIO DELAY",
            "BEAT REACTION",
            "ABOUT",
        ];
        for (row, (label, text)) in self.labels.iter_mut().zip(names).enumerate() {
            label.set_tracked(
                renderer,
                fonts,
                Face::Sans,
                LABEL_SIZE,
                LABEL_TRACKING,
                text,
                SAND,
            )?;
            from_top(
                renderer,
                label,
                (x, sheet::row_top(row) + sheet::LABEL_DOWN),
            );
        }
        if let Some(digits) = digits {
            self.pin.set_tracked(
                renderer,
                fonts,
                Face::Display,
                PIN_SIZE,
                PIN_TRACKING,
                digits,
                CREAM,
            )?;
            let at = (x, value_top(sheet::PIN) + PIN_BASELINE);
            on_baseline(renderer, fonts, &self.pin, Face::Display, at);
        }
        from_top(renderer, &self.server, (x, value_top(sheet::SERVER)));
        on_baseline(
            renderer,
            fonts,
            &self.link,
            Face::Sans,
            (after + LINK_DOT + 12.0, server_line),
        );
        from_top(renderer, &self.name, (x, value_top(sheet::NAME)));
        let version = format!("Takt {}", show.version);
        self.about
            .set(renderer, fonts, VALUE_SIZE, &version, CREAM)?;
        from_top(renderer, &self.about, (x, value_top(sheet::ABOUT)));

        let delay = format!("{} ms", show.delay_ms);
        let reaction = ["Off", "Subtle", "Lively"][at];
        let focus = sheet::STEPPERS.map(|row| self.focus_of(row, now));
        for ((row, label, text), focus) in [
            (sheet::DELAY, &mut self.delay, delay.as_str()),
            (sheet::REACTION, &mut self.reaction, reaction),
        ]
        .into_iter()
        .zip(focus)
        {
            label.set(
                renderer,
                fonts,
                VALUE_SIZE,
                text,
                button::content(focus, CREAM),
            )?;
            let pill = shifted(sheet::value_pill(row));
            let shape = Shape::pill(pill).scaled(button_scale(focus, 0.0, button::GROW));
            on_button(renderer, label, shape, pill.h);
        }

        let reveal = if show.revealed { "Hide" } else { "Reveal" };
        let change = if editing { "Save" } else { "Change" };
        let texts = [reveal, change, "Open", "Done", "Cancel"];
        for ((label, text), entry) in self.words.iter_mut().zip(texts).zip(drawn) {
            if let Some((shape, height, focus)) = entry {
                let colour = button::content(focus, CREAM);
                label.set(renderer, fonts, BUTTON_SIZE, text, colour)?;
                on_button(renderer, label, shape, height);
            }
        }

        let note = help_for(show);
        let colour = if show.saved {
            CREAM
        } else {
            mix(INK, CREAM, HELP_MIX)
        };
        self.help.set(renderer, fonts, NOTE_SIZE, note, colour)?;
        on_baseline(renderer, fonts, &self.help, Face::Sans, (x, HELP_Y));

        self.legends.draw(
            renderer,
            fonts,
            &legend::SHEET,
            (x, false),
            mix(INK, CREAM, LEGEND_MIX),
            sheet::LEGEND_Y - legend::Y,
        )
    }

    /// How focused the control of a stepper row is.
    fn focus_of(&self, row: usize, now: Instant) -> f32 {
        let row = if row == sheet::DELAY {
            Row::Delay
        } else {
            Row::Reaction
        };
        self.feel[row as usize].focused(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_caret_cuts_on_and_off_each_half_second() {
        assert!(caret_on(0.0) && caret_on(499.0));
        assert!(!caret_on(500.0) && !caret_on(999.0));
        assert!(caret_on(1000.0));
    }

    #[test]
    fn the_header_names_the_player_only_when_there_is_one() {
        let ten = |s: &str| 10 * s.chars().count() as i32;
        assert_eq!(header("Den", "0.2.0", 690, &ten), "Den \u{b7} Takt 0.2.0");
        assert_eq!(header("", "0.2.0", 690, &ten), "Takt 0.2.0");
    }

    #[test]
    fn a_long_player_name_is_cut_and_the_version_stays() {
        let ten = |s: &str| 10 * s.chars().count() as i32;
        let line = header(&"W".repeat(40), "0.2.0", 300, &ten);
        assert!(line.ends_with("\u{2026} \u{b7} Takt 0.2.0"), "{line}");
        assert!(ten(&line) <= 300, "{line}");
    }

    #[test]
    fn the_help_line_follows_the_focus_the_edit_and_the_saved_note() {
        let mut show = Show {
            now: Instant::now(),
            amount: 1.0,
            focus: Row::Pin,
            pressed: None,
            pin: None,
            revealed: false,
            server: "192.0.2.10:8927",
            link: Link::Connected,
            player: "Living Room",
            draft: None,
            saved: false,
            delay_ms: 0,
            reaction: Intensity::Subtle,
            version: "0.0.0",
        };
        assert!(help_for(&show).starts_with("Needed to change"));
        show.focus = Row::Reaction;
        assert!(help_for(&show).contains("picture moves"));
        show.focus = Row::About;
        assert!(!help_for(&show).contains("story"), "the old story is gone");
        show.focus = Row::Done;
        assert_eq!(help_for(&show), "");
        show.saved = true;
        assert!(help_for(&show).starts_with("Saved"));
        show.draft = Some("x");
        assert!(help_for(&show).starts_with("Save sends"));
    }
}
