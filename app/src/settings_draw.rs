//! Draws the Settings panel from its model: scrim, panel, header, rows and the Done button.
//!
//! Positions follow the spec on the 1920x1080 canvas. Everything is tinted white shapes and text
//! textures, so only opacity, offsets and scale animate.

use std::time::Instant;

use crate::anim::{Curve, Tween};
use crate::dock_draw::button_scale;
use crate::draw::{Rect, Renderer, Texture, HEIGHT, WIDTH};
use crate::label::Label;
use crate::palette::Palette;
use crate::react::Intensity;
use crate::settings::{Row, LEVELS};
use crate::shapes;
use crate::text::{Face, Fonts};
use crate::wrap::ellipsize;

pub const PANEL: Rect = Rect {
    x: 360.0,
    y: 60.0,
    w: 1200.0,
    h: 960.0,
};
const CONTENT_X: f32 = PANEL.x + 72.0;
const CONTENT_W: f32 = PANEL.w - 144.0;
/// The panel and the text on it: one ink, one sand. Sand on ink is about 9:1.
pub const INK: [u8; 3] = [23, 22, 28];
const SAND: [u8; 3] = [184, 176, 160];
/// Six rows from one template, each [`ROW_H`] high: PIN, Server, Player name, TV audio delay, beat
/// reaction, About. The label sits 16 px below the top, the value 46 px, and every control is
/// centred 52 px down and ends at the content's right edge.
const ROW_TOPS: [f32; 6] = [224.0, 328.0, 432.0, 536.0, 640.0, 744.0];
const ROW_H: f32 = 104.0;
const CONTROL_MID: f32 = 52.0;
const BUTTON_H: f32 = 72.0;
const PIN_BUTTON_W: f32 = 220.0;
/// A stepper: a chevron, a centred value, a chevron. The chevrons are 14 x 26 px; the left one's
/// left edge is at x 1166 and the right one's right edge is the content's right edge. Their
/// pointer targets are 72 px wide around them.
const ARROW_W: f32 = 72.0;
const CHEVRON_W: f32 = 14.0;
const CHEVRON_H: f32 = 26.0;
const CHEVRON_LEFT_X: f32 = 1166.0;
/// The widest name, server address and "5000 ms" the rows show before an ellipsis.
const SERVER_MAX_W: i32 = 640;
const NAME_RIGHT_GAP: f32 = 24.0;
/// The name's caret is on for half of a one second cycle and fades over this long.
const CARET_FADE_MS: f32 = 120.0;
/// The one help line under the rows shows the focused row's note.
const HELP_Y: f32 = 860.0;
const HELP_FADE_MS: f32 = 200.0;
/// The Done button sits under the help line.
const DONE: Rect = Rect {
    x: CONTENT_X,
    y: 904.0,
    w: CONTENT_W,
    h: BUTTON_H,
};

/// How the link to the daemon reads on the Server row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    Connected,
    Connecting,
    Unreachable,
}

/// What the drawing needs from the app each frame.
pub struct Show<'a> {
    pub now: Instant,
    /// 0 closed, 1 open; the scrim, the rise and the fade follow it.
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
    /// The app's version, for the About row.
    pub version: &'a str,
    pub palette: &'a Palette,
}

/// A control's top edge in `row`: the controls are centred [`CONTROL_MID`] down.
fn control_y(row: usize, height: f32) -> f32 {
    ROW_TOPS[row] + CONTROL_MID - height / 2.0
}

fn pill(row: usize) -> Rect {
    Rect {
        x: CONTENT_X + CONTENT_W - PIN_BUTTON_W,
        y: control_y(row, BUTTON_H),
        w: PIN_BUTTON_W,
        h: BUTTON_H,
    }
}

fn pin_button() -> Rect {
    pill(0)
}

/// The name row's button: Change, or Save while editing.
fn name_button() -> Rect {
    pill(2)
}

/// Cancel sits left of Save while the name is edited.
fn cancel_button() -> Rect {
    Rect {
        x: name_button().x - 24.0 - PIN_BUTTON_W,
        ..name_button()
    }
}

/// The About row's Open button.
fn about_button() -> Rect {
    pill(5)
}

/// The left arrow of the stepper in `row`.
fn arrow_less(row: usize) -> Rect {
    Rect {
        x: CHEVRON_LEFT_X - (ARROW_W - CHEVRON_W) / 2.0,
        y: control_y(row, BUTTON_H),
        w: ARROW_W,
        h: BUTTON_H,
    }
}

fn arrow_more(row: usize) -> Rect {
    Rect {
        x: CONTENT_X + CONTENT_W - ARROW_W,
        ..arrow_less(row)
    }
}

/// The middle of the stepper's value, between the two chevrons.
fn value_mid() -> f32 {
    (CHEVRON_LEFT_X + CHEVRON_W + CONTENT_X + CONTENT_W - CHEVRON_W) / 2.0
}

/// The caret's opacity `ms` into an edit: on for 500 ms, off for 500, fading over 120 ms.
fn caret_alpha(ms: f32) -> f32 {
    let phase = ms.rem_euclid(1000.0);
    let edge = if phase < 500.0 { phase } else { phase - 500.0 };
    let fade = (edge / CARET_FADE_MS).clamp(0.0, 1.0);
    if phase < 500.0 {
        fade
    } else {
        1.0 - fade
    }
}

/// The ring around a stepper row when it has the focus: the whole row is the target.
fn row_focus_rect(row: usize) -> Rect {
    Rect {
        x: CONTENT_X - 16.0,
        y: ROW_TOPS[row] + 4.0,
        w: CONTENT_W + 32.0,
        h: ROW_H - 8.0,
    }
}

/// The control under a point: only the buttons and arrows take the pointer.
pub fn hit(x: f32, y: f32, editing: bool) -> Option<Row> {
    let inside = |r: Rect| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h;
    if editing {
        // While the name is edited only Save and Cancel take the pointer.
        return if inside(name_button()) {
            Some(Row::Name)
        } else if inside(cancel_button()) {
            Some(Row::Cancel)
        } else {
            None
        };
    }
    [
        (pin_button(), Row::Pin),
        (name_button(), Row::Name),
        (arrow_less(3), Row::Less),
        (arrow_more(3), Row::More),
        (arrow_less(4), Row::ReactLess),
        (arrow_more(4), Row::ReactMore),
        (about_button(), Row::About),
        (DONE, Row::Done),
    ]
    .into_iter()
    .find(|(r, _)| inside(*r))
    .map(|(_, row)| row)
}

/// How far a help line has faded in `ms` after it was set.
fn fade_in(ms: f32) -> f32 {
    (ms / HELP_FADE_MS).clamp(0.0, 1.0)
}

/// The note under the rows for the focused row; "Saved" takes the line for a while.
fn help_for(show: &Show) -> &'static str {
    if show.draft.is_some() {
        return "TV keyboard open \u{b7} takes effect after a restart";
    }
    if show.saved {
        return "Saved \u{b7} restart the player to apply";
    }
    match show.focus {
        Row::Pin => "Needed to change settings from your phone or laptop",
        Row::Name => "Takes effect after a restart",
        Row::Delay => "Left and right change it, 10 ms a step",
        Row::Reaction => "How strongly the picture moves with the music",
        Row::About => "Credits and the story behind the name",
        _ => "",
    }
}

pub struct SettingsArt {
    panel: Texture,
    outer: Texture,
    inner: Texture,
    done_outer: Texture,
    done_inner: Texture,
    ring_outer: Texture,
    ring_inner: Texture,
    dot: Texture,
    title: Label,
    sub: Label,
    labels: [Label; 6],
    value_about: Label,
    open: Label,
    open_ink: Label,
    value_reaction: Label,
    value_delay: Label,
    chevrons: [Texture; 2],
    value_pin: Label,
    value_server: Label,
    value_name: Label,
    link: Label,
    reveal: Label,
    reveal_ink: Label,
    done: Label,
    done_ink: Label,
    change: Label,
    change_ink: Label,
    cancel: Label,
    cancel_ink: Label,
    help: [Label; 2],
    help_text: String,
    help_since: Option<Instant>,
    /// How far the outgoing help line had faded in when it was replaced.
    help_from: f32,
    /// How focused each control is: PIN, Name, Cancel, Delay, Done, Reaction, About.
    focused: [Tween; 7],
    /// When the current name edit began, for the underline and the caret.
    edit_since: Option<Instant>,
    /// How held each control is: PIN, Name, Cancel, Less, More, Done, ReactLess, ReactMore, -, About.
    pressed: [Tween; 10],
}

impl SettingsArt {
    pub fn build(renderer: &Renderer, now: Instant) -> Self {
        let up = |image| renderer.upload(&image);
        let (w, h) = (PIN_BUTTON_W as u32, BUTTON_H as u32);
        let ring = row_focus_rect(3);
        Self {
            panel: up(shapes::rounded(PANEL.w as u32, PANEL.h as u32, 44.0)),
            outer: up(shapes::rounded(w, h, 36.0)),
            inner: up(shapes::rounded(w - 4, h - 4, 34.0)),
            done_outer: up(shapes::rounded(DONE.w as u32, h, 36.0)),
            done_inner: up(shapes::rounded(DONE.w as u32 - 4, h - 4, 34.0)),
            ring_outer: up(shapes::rounded(ring.w as u32, ring.h as u32, 22.0)),
            ring_inner: up(shapes::rounded(ring.w as u32 - 6, ring.h as u32 - 6, 19.0)),
            dot: up(shapes::disc(16)),
            title: Label::new(),
            sub: Label::new(),
            labels: std::array::from_fn(|_| Label::new()),
            value_about: Label::new(),
            open: Label::new(),
            open_ink: Label::new(),
            value_reaction: Label::new(),
            value_delay: Label::new(),
            chevrons: [
                up(shapes::chevron(
                    CHEVRON_W as u32,
                    CHEVRON_H as u32,
                    3.0,
                    true,
                )),
                up(shapes::chevron(
                    CHEVRON_W as u32,
                    CHEVRON_H as u32,
                    3.0,
                    false,
                )),
            ],
            value_pin: Label::new(),
            value_server: Label::new(),
            value_name: Label::new(),
            link: Label::new(),
            reveal: Label::new(),
            reveal_ink: Label::new(),
            done: Label::new(),
            done_ink: Label::new(),
            change: Label::new(),
            change_ink: Label::new(),
            cancel: Label::new(),
            cancel_ink: Label::new(),
            help: [Label::new(), Label::new()],
            help_text: String::new(),
            help_since: None,
            help_from: 1.0,
            focused: [Tween::new(0.0, 1.0, now); 7],
            edit_since: None,
            pressed: [Tween::new(0.0, 1.0, now); 10],
        }
    }

    pub fn draw(&mut self, renderer: &Renderer, fonts: &Fonts, show: &Show) -> Result<(), String> {
        if show.amount <= 0.0 {
            return Ok(());
        }
        let p = show.palette;
        let now = show.now;
        for (tween, row) in self.focused.iter_mut().zip([
            Row::Pin,
            Row::Name,
            Row::Cancel,
            Row::Delay,
            Row::Done,
            Row::Reaction,
            Row::About,
        ]) {
            tween.set(
                now,
                f32::from(u8::from(show.focus == row)),
                160.0,
                Curve::Out,
            );
        }
        for (tween, row) in self.pressed.iter_mut().zip([
            Row::Pin,
            Row::Name,
            Row::Cancel,
            Row::Less,
            Row::More,
            Row::Done,
            Row::ReactLess,
            Row::ReactMore,
            Row::Delay,
            Row::About,
        ]) {
            if show.pressed == Some(row) {
                tween.set(now, 1.0, 80.0, Curve::Lin);
            } else {
                tween.set(now, 0.0, 180.0, Curve::Out);
            }
        }
        // The scrim comes first and a little faster; the panel rises from below at 0.94 about its
        // bottom centre and fades in slightly ahead of its motion.
        let scrim = (show.amount * 1.25).min(1.0);
        let alpha = (show.amount * 1.4).min(1.0);
        renderer.fill(
            Rect {
                x: 0.0,
                y: 0.0,
                w: WIDTH as f32,
                h: HEIGHT as f32,
            },
            [0.0, 0.0, 0.0, 0.5 * scrim],
        );
        let scale = 0.94 + 0.06 * show.amount;
        let rise = 60.0 * (1.0 - show.amount);
        let (ox, oy) = (PANEL.x + PANEL.w / 2.0, PANEL.y + PANEL.h);
        let place = |r: Rect| Rect {
            x: ox + (r.x - ox) * scale,
            y: oy + (r.y - oy) * scale + rise,
            w: r.w * scale,
            h: r.h * scale,
        };
        let tint = |[r, g, b]: [u8; 3], a: f32| {
            [
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                a * alpha,
            ]
        };
        let light = p.lt;
        let sand = SAND;
        renderer.draw(&self.panel, place(PANEL), tint(INK, 0.95));

        // The steppers' whole rows take the focus: a faint fill and a ring, under the text.
        let focus_delay = self.focused[3].value(now);
        let focus_reaction = self.focused[5].value(now);
        for (row, focus) in [(3, focus_delay), (4, focus_reaction)] {
            if focus > 0.0 {
                let r = place(row_focus_rect(row));
                renderer.draw(&self.ring_outer, r, tint(light, focus));
                let inset = Rect {
                    x: r.x + 3.0 * scale,
                    y: r.y + 3.0 * scale,
                    w: r.w - 6.0 * scale,
                    h: r.h - 6.0 * scale,
                };
                renderer.draw(&self.ring_inner, inset, tint(INK, focus));
                renderer.draw(&self.ring_inner, inset, tint(light, 0.08 * focus));
            }
        }

        // The text sits at its own place and scales with the panel.
        let put = |renderer: &Renderer, label: &Label, x: f32, y: f32, color: [f32; 4]| {
            if let Some(texture) = &label.texture {
                let r = place(Rect {
                    x,
                    y,
                    w: texture.width as f32,
                    h: texture.height as f32,
                });
                renderer.draw(texture, r, color);
            }
        };
        let height_of = |label: &Label| label.texture.as_ref().map_or(0.0, |t| t.height as f32);
        let width_of = |label: &Label| label.texture.as_ref().map_or(0.0, |t| t.width as f32);
        // A smaller text on the baseline of a 44 px value starting at `value_y`.
        let on_baseline = |value_y: f32, value: &Label, text: &Label, size: f32| {
            value_y + height_of(value) - 0.24 * 44.0 - (height_of(text) - 0.24 * size)
        };

        self.title
            .set_face(renderer, fonts, Face::Display, 64, "SETTINGS", light)?;
        put(
            renderer,
            &self.title,
            CONTENT_X,
            PANEL.y + 24.0,
            tint(light, 1.0),
        );
        let sub = format!("{} \u{b7} Takt {}", show.player, show.version);
        self.sub.set(renderer, fonts, 28, &sub, sand)?;
        put(
            renderer,
            &self.sub,
            CONTENT_X,
            PANEL.y + 24.0 + 80.0 + 4.0,
            tint(sand, 1.0),
        );

        // The rows share one template: a hairline on top, the label, the value, the controls.
        for top in ROW_TOPS {
            renderer.fill(
                place(Rect {
                    x: CONTENT_X,
                    y: top,
                    w: CONTENT_W,
                    h: 1.0,
                }),
                tint(light, 0.1),
            );
        }
        for (label, text) in self.labels.iter_mut().zip([
            "SETUP PIN",
            "SERVER",
            "PLAYER NAME",
            "TV AUDIO DELAY",
            "BEAT REACTION",
            "ABOUT",
        ]) {
            label.set_tracked(renderer, fonts, Face::Sans, 24, 3, text, sand)?;
        }
        for (i, top) in ROW_TOPS.iter().enumerate() {
            // A row with no value on the left centres its label.
            let down = if matches!(i, 3 | 4) { 40.0 } else { 16.0 };
            put(
                renderer,
                &self.labels[i],
                CONTENT_X,
                top + down,
                tint(sand, 1.0),
            );
        }
        let value_y = |row: usize| ROW_TOPS[row] + 46.0;

        // Row 1: the PIN, Anton digits with 0.18 em tracking when revealed.
        let digits = show.pin.filter(|_| show.revealed);
        match digits {
            Some(digits) => {
                self.value_pin
                    .set_tracked(renderer, fonts, Face::Display, 44, 8, digits, light)?;
            }
            None => self.value_pin.set(
                renderer,
                fonts,
                44,
                "\u{2022} \u{2022} \u{2022} \u{2022}",
                light,
            )?,
        }
        put(
            renderer,
            &self.value_pin,
            CONTENT_X,
            value_y(0) + if digits.is_some() { -6.0 } else { 0.0 },
            tint(light, 1.0),
        );

        // Row 2: the server, with the link on the value's baseline.
        let server = ellipsize(show.server, SERVER_MAX_W, &|s| {
            fonts.width(Face::Sans, 44, s)
        });
        self.value_server.set(renderer, fonts, 44, &server, light)?;
        put(
            renderer,
            &self.value_server,
            CONTENT_X,
            value_y(1),
            tint(light, 1.0),
        );
        let (word, dot) = match show.link {
            Link::Connected => ("Connected", [184, 53, 192]),
            Link::Connecting => ("Connecting", sand),
            Link::Unreachable => ("Unreachable", [232, 84, 75]),
        };
        self.link.set(renderer, fonts, 28, word, sand)?;
        let after = CONTENT_X + width_of(&self.value_server) + 24.0;
        let word_y = on_baseline(value_y(1), &self.value_server, &self.link, 28.0);
        renderer.draw(
            &self.dot,
            place(Rect {
                x: after,
                y: word_y + height_of(&self.link) / 2.0 - 8.0,
                w: 16.0,
                h: 16.0,
            }),
            tint(dot, 1.0),
        );
        put(
            renderer,
            &self.link,
            after + 16.0 + 12.0,
            word_y,
            tint(sand, 1.0),
        );

        // Row 3: the player name; while it is edited an underline and a caret.
        let shown = show.draft.unwrap_or(show.player);
        // Left of its button, or of Cancel while editing, with the caret's room.
        let room = if show.draft.is_some() {
            cancel_button().x - NAME_RIGHT_GAP - CONTENT_X - 15.0
        } else {
            name_button().x - NAME_RIGHT_GAP - CONTENT_X
        };
        let shown = ellipsize(shown, room as i32, &|s| fonts.width(Face::Sans, 44, s));
        self.value_name.set(renderer, fonts, 44, &shown, light)?;
        let name_y = value_y(2);
        put(
            renderer,
            &self.value_name,
            CONTENT_X,
            name_y,
            tint(light, 1.0),
        );
        if show.draft.is_some() {
            let since = *self.edit_since.get_or_insert(now);
            // A 3 px underline grows in from the left to the text and its caret, never past x 1000,
            // and a 3 x 42 caret blinks on a 1 s cycle.
            let grow = ((now.saturating_duration_since(since).as_secs_f32() * 1000.0) / 250.0)
                .clamp(0.0, 1.0);
            let text_w = width_of(&self.value_name);
            let end = (CONTENT_X + text_w + 4.0 + 3.0 + 8.0).min(1000.0);
            let under = Rect {
                x: CONTENT_X,
                y: name_y + height_of(&self.value_name) - 2.0,
                w: ((end - CONTENT_X) * grow).max(0.0),
                h: 3.0,
            };
            renderer.fill(place(under), tint(light, 0.9));
            let caret_a = caret_alpha(now.saturating_duration_since(since).as_secs_f32() * 1000.0);
            if caret_a > 0.0 {
                let caret = Rect {
                    x: (CONTENT_X + text_w + 4.0).min(end - 11.0),
                    y: name_y + (height_of(&self.value_name) - 42.0) / 2.0,
                    w: 3.0,
                    h: 42.0,
                };
                renderer.fill(place(caret), tint(light, caret_a));
            }
        } else {
            self.edit_since = None;
        }

        // Rows 4 and 5: the steppers; their rings were drawn under the text.
        let at = LEVELS.iter().position(|l| *l == show.reaction).unwrap_or(1);
        self.value_delay
            .set(renderer, fonts, 44, &format!("{} ms", show.delay_ms), light)?;
        self.value_reaction
            .set(renderer, fonts, 44, ["Off", "Subtle", "Lively"][at], light)?;
        // (row, focus, value, pressed index of each arrow, whether each arrow can still move)
        let steppers = [
            (3, focus_delay, &self.value_delay, [3, 4], [true, true]),
            (
                4,
                focus_reaction,
                &self.value_reaction,
                [6, 7],
                [at > 0, at + 1 < LEVELS.len()],
            ),
        ];
        for (row, focus, value, held, live) in steppers {
            let mid = ROW_TOPS[row] + CONTROL_MID;
            put(
                renderer,
                value,
                value_mid() - width_of(value) / 2.0,
                mid - height_of(value) / 2.0,
                tint(light, 1.0),
            );
            for side in 0..2 {
                let s = button_scale(0.0, self.pressed[held[side]].value(now), 0.0);
                let ease = if live[side] { 1.0 } else { 0.4 };
                // The chevron hugs the outer edge of its pointer target on the right and starts
                // at x 1166 on the left.
                let x = if side == 0 {
                    CHEVRON_LEFT_X
                } else {
                    CONTENT_X + CONTENT_W - CHEVRON_W
                };
                let (w, h) = (CHEVRON_W * s, CHEVRON_H * s);
                let r = place(Rect {
                    x: x + (CHEVRON_W - w) / 2.0,
                    y: mid - h / 2.0,
                    w,
                    h,
                });
                for (color, a) in [(sand, 0.35 * (1.0 - focus)), (light, focus)] {
                    renderer.draw(&self.chevrons[side], r, tint(color, a * ease));
                }
            }
        }

        // Row 6: About, the version as its value.
        self.value_about.set(
            renderer,
            fonts,
            44,
            &format!("Takt {}", show.version),
            light,
        )?;
        put(
            renderer,
            &self.value_about,
            CONTENT_X,
            value_y(5),
            tint(light, 1.0),
        );

        // The one help line: the focused row's note, crossfaded when it changes.
        let note = help_for(show);
        let fade_at = |since: Option<Instant>| {
            since.map_or(1.0, |s| {
                fade_in(now.saturating_duration_since(s).as_secs_f32() * 1000.0)
            })
        };
        if note != self.help_text {
            // A change in mid-fade lets the old line leave from where it had got to.
            self.help_from = fade_at(self.help_since);
            self.help.swap(0, 1);
            self.help_text = note.to_owned();
            self.help_since = Some(now);
        }
        self.help[0].set(renderer, fonts, 24, note, sand)?;
        let fade = fade_at(self.help_since);
        put(
            renderer,
            &self.help[0],
            CONTENT_X,
            HELP_Y,
            tint(sand, 0.75 * fade),
        );
        put(
            renderer,
            &self.help[1],
            CONTENT_X,
            HELP_Y,
            tint(sand, 0.75 * self.help_from * (1.0 - fade)),
        );

        // The pill buttons.
        self.open.set(renderer, fonts, 30, "Open", light)?;
        self.open_ink.set(renderer, fonts, 30, "Open", p.onlt)?;
        let reveal = if show.revealed { "Hide" } else { "Reveal" };
        self.reveal.set(renderer, fonts, 30, reveal, light)?;
        self.reveal_ink.set(renderer, fonts, 30, reveal, p.onlt)?;
        self.done.set(renderer, fonts, 32, "Done", light)?;
        self.done_ink.set(renderer, fonts, 32, "Done", p.onlt)?;
        let word = if show.draft.is_some() {
            "Save"
        } else {
            "Change"
        };
        self.change.set(renderer, fonts, 30, word, light)?;
        self.change_ink.set(renderer, fonts, 30, word, p.onlt)?;
        self.cancel.set(renderer, fonts, 30, "Cancel", light)?;
        self.cancel_ink.set(renderer, fonts, 30, "Cancel", p.onlt)?;
        // Rect, shapes, labels, and which focus tween and which press tween each button uses.
        let mut buttons = vec![
            (
                pin_button(),
                &self.outer,
                &self.inner,
                &self.reveal,
                &self.reveal_ink,
                (0, 0),
            ),
            (
                name_button(),
                &self.outer,
                &self.inner,
                &self.change,
                &self.change_ink,
                (1, 1),
            ),
            (
                about_button(),
                &self.outer,
                &self.inner,
                &self.open,
                &self.open_ink,
                (6, 9),
            ),
            (
                DONE,
                &self.done_outer,
                &self.done_inner,
                &self.done,
                &self.done_ink,
                (4, 5),
            ),
        ];
        if show.draft.is_some() {
            buttons.push((
                cancel_button(),
                &self.outer,
                &self.inner,
                &self.cancel,
                &self.cancel_ink,
                (2, 2),
            ));
        }
        for (rect, outer, inner, label, ink, (f, h)) in buttons {
            let focused = self.focused[f].value(now);
            let held = self.pressed[h].value(now);
            let art = ButtonArt {
                outer,
                inner,
                label,
                ink,
            };
            draw_button(
                renderer,
                &art,
                place(rect),
                scale,
                light,
                (focused, held),
                alpha,
            );
        }
        Ok(())
    }
}

/// The pictures of one pill button: its ring, its fill, and its label in the two colours it takes
/// (the label colour at rest, the ink on the focused, filled button).
pub struct ButtonArt<'a> {
    pub outer: &'a Texture,
    pub inner: &'a Texture,
    pub label: &'a Label,
    pub ink: &'a Label,
}

/// One pill button at `at`: the ring in `light`, the dark fill fading out as the focus comes in, the
/// label turning to ink. `(focused, held)` are the tweens' values; `alpha` fades the whole button.
pub fn draw_button(
    renderer: &Renderer,
    art: &ButtonArt,
    at: Rect,
    scale: f32,
    light: [u8; 3],
    (focused, held): (f32, f32),
    alpha: f32,
) {
    let tint = |[r, g, b]: [u8; 3], a: f32| {
        [
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
            a * alpha,
        ]
    };
    let s = button_scale(focused, held, 0.05);
    let grown = Rect {
        x: at.x - at.w * (s - 1.0) / 2.0,
        y: at.y - at.h * (s - 1.0) / 2.0,
        w: at.w * s,
        h: at.h * s,
    };
    renderer.draw(art.outer, grown, tint(light, 0.35 + 0.65 * focused));
    if focused < 1.0 {
        let inset = Rect {
            x: grown.x + 2.0 * scale * s,
            y: grown.y + 2.0 * scale * s,
            w: grown.w - 4.0 * scale * s,
            h: grown.h - 4.0 * scale * s,
        };
        renderer.draw(art.inner, inset, tint(INK, 0.95 * (1.0 - focused)));
    }
    for (text, a) in [(art.label, 1.0 - focused), (art.ink, focused)] {
        if let Some(t) = &text.texture {
            let (w, h) = (t.width as f32 * scale * s, t.height as f32 * scale * s);
            renderer.draw(
                t,
                Rect {
                    x: grown.x + (grown.w - w) / 2.0,
                    y: grown.y + (grown.h - h) / 2.0,
                    w,
                    h,
                },
                tint([255, 255, 255], a),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn centre(r: Rect) -> (f32, f32) {
        (r.x + r.w / 2.0, r.y + r.h / 2.0)
    }

    #[test]
    fn the_pointer_finds_the_buttons_and_nothing_else() {
        let at = |r: Rect| {
            let (x, y) = centre(r);
            hit(x, y, false)
        };
        assert_eq!(at(pin_button()), Some(Row::Pin));
        assert_eq!(at(arrow_less(3)), Some(Row::Less));
        assert_eq!(at(arrow_more(3)), Some(Row::More));
        assert_eq!(at(arrow_less(4)), Some(Row::ReactLess));
        assert_eq!(at(arrow_more(4)), Some(Row::ReactMore));
        assert_eq!(at(about_button()), Some(Row::About));
        assert_eq!(at(DONE), Some(Row::Done));
        assert_eq!(at(name_button()), Some(Row::Name));
        assert_eq!(hit(value_mid(), centre(arrow_less(3)).1, false), None);
        assert_eq!(hit(PANEL.x + 5.0, PANEL.y + 5.0, false), None);
        assert_eq!(hit(5.0, 5.0, false), None);
    }

    #[test]
    fn while_editing_only_save_and_cancel_take_the_pointer() {
        let (sx, sy) = centre(name_button());
        let (cx, cy) = centre(cancel_button());
        assert_eq!(hit(sx, sy, true), Some(Row::Name));
        assert_eq!(hit(cx, cy, true), Some(Row::Cancel));
        let (px, py) = centre(pin_button());
        assert_eq!(hit(px, py, true), None);
        assert_eq!(hit(cx, cy, false), None, "no Cancel button outside an edit");
        let (done_x, done_y) = centre(DONE);
        assert_eq!(hit(done_x, done_y, true), None);
        let (ax, ay) = centre(arrow_less(4));
        assert_eq!(hit(ax, ay, true), None);
    }

    #[test]
    fn every_control_is_centred_in_its_row_and_ends_at_the_right_edge() {
        let right = CONTENT_X + CONTENT_W;
        for (row, r) in [
            (0, pin_button()),
            (2, name_button()),
            (3, arrow_less(3)),
            (3, arrow_more(3)),
            (4, arrow_less(4)),
            (4, arrow_more(4)),
            (5, about_button()),
        ] {
            assert_eq!(r.y + r.h / 2.0, ROW_TOPS[row] + CONTROL_MID);
            assert!(r.x + r.w <= right);
        }
        for row in [0, 2, 5] {
            assert_eq!(pill(row).x + PIN_BUTTON_W, right);
        }
        for row in [3, 4] {
            assert_eq!(arrow_more(row).x + ARROW_W, right);
            assert_eq!(
                arrow_less(row).x + (ARROW_W - CHEVRON_W) / 2.0,
                CHEVRON_LEFT_X
            );
            assert!(value_mid() > CHEVRON_LEFT_X + CHEVRON_W && value_mid() < right - CHEVRON_W);
        }
    }

    #[test]
    fn the_rows_are_one_template_and_everything_fits_above_the_foot() {
        for (i, top) in ROW_TOPS.iter().enumerate() {
            assert_eq!(*top, 224.0 + ROW_H * i as f32, "row {i}");
        }
        let rows_end = ROW_TOPS[5] + ROW_H;
        assert!(rows_end <= HELP_Y, "the help line is under the rows");
        const { assert!(HELP_Y + 32.0 <= DONE.y) }; // and above Done
        const { assert!(DONE.y + DONE.h < PANEL.y + PANEL.h) }; // Done is inside the panel
        let ring = row_focus_rect(4);
        assert!(ring.x >= PANEL.x && ring.x + ring.w <= PANEL.x + PANEL.w);
    }

    #[test]
    fn the_caret_blinks_with_a_short_fade() {
        assert_eq!(caret_alpha(0.0), 0.0);
        assert_eq!(caret_alpha(60.0), 0.5);
        assert_eq!(caret_alpha(300.0), 1.0);
        assert_eq!(caret_alpha(560.0), 0.5);
        assert_eq!(caret_alpha(800.0), 0.0);
        assert_eq!(caret_alpha(1300.0), 1.0, "and again the next second");
    }

    #[test]
    fn long_names_and_servers_are_cut_with_an_ellipsis_inside_their_room() {
        let wide = |s: &str| s.chars().count() as i32 * 24;
        let name = "N".repeat(40);
        let room = (name_button().x - NAME_RIGHT_GAP - CONTENT_X) as i32;
        let cut = ellipsize(&name, room, &wide);
        assert!(cut.ends_with('\u{2026}') && wide(&cut) <= room);
        let editing = (cancel_button().x - NAME_RIGHT_GAP - CONTENT_X - 15.0) as i32;
        assert!(
            CONTENT_X + editing as f32 + 15.0 <= 1000.0,
            "never past x 1000"
        );
        let server = ellipsize(&"s".repeat(60), SERVER_MAX_W, &wide);
        assert!(wide(&server) <= SERVER_MAX_W);
        assert_eq!(ellipsize("Living Room", room, &wide), "Living Room");
    }

    #[test]
    fn a_help_line_fades_in_over_200_ms() {
        assert_eq!(fade_in(0.0), 0.0);
        assert_eq!(fade_in(100.0), 0.5);
        assert_eq!(fade_in(400.0), 1.0);
    }

    #[test]
    fn save_and_cancel_fit_in_the_name_row() {
        assert!(
            cancel_button().x >= CONTENT_X + 400.0,
            "room left of Cancel for the draft"
        );
        assert!(cancel_button().x + PIN_BUTTON_W < name_button().x);
        assert!(name_button().y + BUTTON_H < ROW_TOPS[3]);
    }

    #[test]
    fn the_help_line_follows_the_focus_the_edit_and_the_saved_note() {
        let palette = Palette::resolve(None);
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
            palette: &palette,
        };
        assert!(help_for(&show).starts_with("Needed to change"));
        show.focus = Row::Reaction;
        assert!(help_for(&show).contains("picture moves"));
        show.focus = Row::Done;
        assert_eq!(help_for(&show), "");
        show.saved = true;
        assert!(help_for(&show).starts_with("Saved"));
        show.draft = Some("x");
        assert!(help_for(&show).starts_with("TV keyboard open"));
    }
}
