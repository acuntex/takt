//! Draws the Settings panel from its model: scrim, panel, header, rows and the Done button.
//!
//! Positions follow the spec on the 1920x1080 canvas. Everything is tinted white shapes and text
//! textures, so only opacity, offsets and scale animate.

use std::time::Instant;

use crate::anim::{Curve, Tween};
use crate::dock_draw::button_scale;
use crate::draw::{Rect, Renderer, Texture, HEIGHT, WIDTH};
use crate::label::Label;
use crate::palette::{mix, Palette};
use crate::settings::Row;
use crate::shapes;
use crate::text::{Face, Fonts};

pub const PANEL: Rect = Rect {
    x: 360.0,
    y: 60.0,
    w: 1200.0,
    h: 960.0,
};
const CONTENT_X: f32 = PANEL.x + 72.0;
const CONTENT_W: f32 = PANEL.w - 144.0;
/// The top of each row: PIN, Server, Player name, TV audio delay; rows with a note are taller than the minimum 100.
const ROW_TOPS: [f32; 4] = [246.0, 386.0, 526.0, 646.0];
const PIN_ROW_H: f32 = 140.0;
const BUTTON_H: f32 = 72.0;
const PIN_BUTTON_W: f32 = 220.0;
/// The delay stepper: a round minus button, the value, a round plus button.
const STEP_BUTTON: f32 = BUTTON_H;
const STEP_VALUE_W: f32 = 190.0;
/// The Done button sits above the status line at the panel's foot.
const DONE: Rect = Rect {
    x: CONTENT_X,
    y: PANEL.y + PANEL.h - 40.0 - 30.0 - BUTTON_H,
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
    pub delay_ms: u16,
    pub palette: &'a Palette,
}

fn pin_button() -> Rect {
    Rect {
        x: CONTENT_X + CONTENT_W - PIN_BUTTON_W,
        y: ROW_TOPS[0] + (PIN_ROW_H - BUTTON_H) / 2.0,
        w: PIN_BUTTON_W,
        h: BUTTON_H,
    }
}

fn less_button() -> Rect {
    Rect {
        x: CONTENT_X + CONTENT_W - STEP_BUTTON * 2.0 - STEP_VALUE_W,
        y: ROW_TOPS[3] + 14.0,
        w: STEP_BUTTON,
        h: STEP_BUTTON,
    }
}

fn more_button() -> Rect {
    Rect {
        x: CONTENT_X + CONTENT_W - STEP_BUTTON,
        ..less_button()
    }
}

/// The control under a point: only the buttons take the pointer.
pub fn hit(x: f32, y: f32) -> Option<Row> {
    let inside = |r: Rect| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h;
    if inside(pin_button()) {
        Some(Row::Pin)
    } else if inside(less_button()) {
        Some(Row::Less)
    } else if inside(more_button()) {
        Some(Row::More)
    } else if inside(DONE) {
        Some(Row::Done)
    } else {
        None
    }
}

pub struct SettingsArt {
    panel: Texture,
    outer: Texture,
    inner: Texture,
    done_outer: Texture,
    done_inner: Texture,
    step_outer: Texture,
    step_inner: Texture,
    dot: Texture,
    title: Label,
    sub: Label,
    labels: [Label; 4],
    value_delay: Label,
    note_delay: Label,
    minus: Label,
    minus_ink: Label,
    plus: Label,
    plus_ink: Label,
    value_pin: Label,
    value_server: Label,
    value_name: Label,
    note_pin: Label,
    note_server: Label,
    link: Label,
    reveal: Label,
    reveal_ink: Label,
    done: Label,
    done_ink: Label,
    /// How focused each control is: the PIN button, the delay stepper, Done.
    focused: [Tween; 3],
    /// How held each button is: the PIN button, minus, plus, Done.
    pressed: [Tween; 4],
}

impl SettingsArt {
    pub fn build(renderer: &Renderer, now: Instant) -> Self {
        let up = |image| renderer.upload(&image);
        let (w, h) = (PIN_BUTTON_W as u32, BUTTON_H as u32);
        Self {
            panel: up(shapes::rounded(PANEL.w as u32, PANEL.h as u32, 44.0)),
            outer: up(shapes::rounded(w, h, 36.0)),
            inner: up(shapes::rounded(w - 4, h - 4, 34.0)),
            done_outer: up(shapes::rounded(DONE.w as u32, h, 36.0)),
            done_inner: up(shapes::rounded(DONE.w as u32 - 4, h - 4, 34.0)),
            step_outer: up(shapes::rounded(h, h, 36.0)),
            step_inner: up(shapes::rounded(h - 4, h - 4, 34.0)),
            dot: up(shapes::disc(16)),
            title: Label::new(),
            sub: Label::new(),
            labels: [Label::new(), Label::new(), Label::new(), Label::new()],
            value_delay: Label::new(),
            note_delay: Label::new(),
            minus: Label::new(),
            minus_ink: Label::new(),
            plus: Label::new(),
            plus_ink: Label::new(),
            value_pin: Label::new(),
            value_server: Label::new(),
            value_name: Label::new(),
            note_pin: Label::new(),
            note_server: Label::new(),
            link: Label::new(),
            reveal: Label::new(),
            reveal_ink: Label::new(),
            done: Label::new(),
            done_ink: Label::new(),
            focused: [Tween::new(0.0, 1.0, now); 3],
            pressed: [Tween::new(0.0, 1.0, now); 4],
        }
    }

    pub fn draw(&mut self, renderer: &Renderer, fonts: &Fonts, show: &Show) -> Result<(), String> {
        if show.amount <= 0.0 {
            return Ok(());
        }
        let p = show.palette;
        let now = show.now;
        for (tween, row) in self
            .focused
            .iter_mut()
            .zip([Row::Pin, Row::Delay, Row::Done])
        {
            tween.set(
                now,
                f32::from(u8::from(show.focus == row)),
                160.0,
                Curve::Out,
            );
        }
        for (tween, row) in self
            .pressed
            .iter_mut()
            .zip([Row::Pin, Row::Less, Row::More, Row::Done])
        {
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
        let sand = mix(p.text, p.bg, 0.35);
        renderer.draw(&self.panel, place(PANEL), tint(p.bg, 0.95));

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

        self.title
            .set_face(renderer, fonts, Face::Display, 64, "SETTINGS", light)?;
        put(
            renderer,
            &self.title,
            CONTENT_X,
            PANEL.y + 40.0,
            tint(light, 1.0),
        );
        let sub = format!("{} \u{b7} Takt", show.player);
        self.sub.set(renderer, fonts, 28, &sub, sand)?;
        put(
            renderer,
            &self.sub,
            CONTENT_X,
            PANEL.y + 40.0 + 80.0 + 8.0,
            tint(sand, 1.0),
        );

        // Row 1: the PIN.
        let top = |i: f32| ROW_TOPS[i as usize];
        for i in 0..4 {
            renderer.fill(
                place(Rect {
                    x: CONTENT_X,
                    y: top(i as f32),
                    w: CONTENT_W,
                    h: 1.0,
                }),
                tint(light, 0.1),
            );
        }
        for (label, text) in
            self.labels
                .iter_mut()
                .zip(["SETUP PIN", "SERVER", "PLAYER NAME", "TV AUDIO DELAY"])
        {
            label.set(renderer, fonts, 24, text, sand)?;
        }
        let line = |i: f32| top(i) + 10.0;
        put(
            renderer,
            &self.labels[0],
            CONTENT_X,
            line(0.0),
            tint(sand, 1.0),
        );
        match show.pin.filter(|_| show.revealed) {
            Some(digits) => {
                let spaced: Vec<String> = digits.chars().map(String::from).collect();
                self.value_pin.set_face(
                    renderer,
                    fonts,
                    Face::Display,
                    44,
                    &spaced.join(" "),
                    light,
                )?;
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
            line(0.0) + 28.0,
            tint(light, 1.0),
        );
        self.note_pin.set(
            renderer,
            fonts,
            24,
            "Needed to change settings from your phone or laptop",
            mix(sand, p.bg, 0.25),
        )?;
        put(
            renderer,
            &self.note_pin,
            CONTENT_X,
            line(0.0) + 28.0 + 54.0,
            tint(sand, 0.75),
        );

        // Row 2: the server and how the link reads.
        put(
            renderer,
            &self.labels[1],
            CONTENT_X,
            line(1.0),
            tint(sand, 1.0),
        );
        self.value_server
            .set(renderer, fonts, 44, show.server, light)?;
        put(
            renderer,
            &self.value_server,
            CONTENT_X,
            line(1.0) + 28.0,
            tint(light, 1.0),
        );
        let (word, dot) = match show.link {
            Link::Connected => ("Connected", [184, 53, 192]),
            Link::Connecting => ("Connecting", sand),
            Link::Unreachable => ("Unreachable", [232, 84, 75]),
        };
        self.link.set(renderer, fonts, 28, word, sand)?;
        let after = CONTENT_X + width_of(&self.value_server) + 28.0;
        let dot_rect = place(Rect {
            x: after,
            y: line(1.0) + 28.0 + 38.0,
            w: 16.0,
            h: 16.0,
        });
        renderer.draw(&self.dot, dot_rect, tint(dot, 1.0));
        put(
            renderer,
            &self.link,
            after + 16.0 + 12.0,
            line(1.0) + 28.0 + 30.0,
            tint(sand, 1.0),
        );
        self.note_server
            .set(renderer, fonts, 24, "Set at install", mix(sand, p.bg, 0.25))?;
        put(
            renderer,
            &self.note_server,
            CONTENT_X,
            line(1.0) + 28.0 + 54.0,
            tint(sand, 0.75),
        );

        // Row 3: the player name, and row 4 the delay (shown; they become editable in later pieces).
        put(
            renderer,
            &self.labels[2],
            CONTENT_X,
            line(2.0),
            tint(sand, 1.0),
        );
        self.value_name
            .set(renderer, fonts, 44, show.player, light)?;
        put(
            renderer,
            &self.value_name,
            CONTENT_X,
            line(2.0) + 28.0,
            tint(light, 1.0),
        );

        // Row 4: the TV audio delay. The value sits between the minus and plus buttons.
        put(
            renderer,
            &self.labels[3],
            CONTENT_X,
            line(3.0),
            tint(sand, 1.0),
        );
        self.note_delay.set(
            renderer,
            fonts,
            24,
            "Left and right change it, 10 ms a step",
            mix(sand, p.bg, 0.25),
        )?;
        put(
            renderer,
            &self.note_delay,
            CONTENT_X,
            line(3.0) + 28.0 + 24.0,
            tint(sand, 0.75),
        );
        self.value_delay
            .set(renderer, fonts, 44, &format!("{} ms", show.delay_ms), light)?;
        let value_x =
            less_button().x + STEP_BUTTON + (STEP_VALUE_W - width_of(&self.value_delay)) / 2.0;
        put(
            renderer,
            &self.value_delay,
            value_x,
            less_button().y + (STEP_BUTTON - height_of(&self.value_delay)) / 2.0,
            tint(light, 1.0),
        );
        self.minus.set(renderer, fonts, 40, "\u{2212}", light)?;
        self.minus_ink
            .set(renderer, fonts, 40, "\u{2212}", p.onlt)?;
        self.plus.set(renderer, fonts, 40, "+", light)?;
        self.plus_ink.set(renderer, fonts, 40, "+", p.onlt)?;

        // The buttons.
        self.reveal.set(
            renderer,
            fonts,
            30,
            if show.revealed { "Hide" } else { "Reveal" },
            light,
        )?;
        self.reveal_ink.set(
            renderer,
            fonts,
            30,
            if show.revealed { "Hide" } else { "Reveal" },
            p.onlt,
        )?;
        self.done.set(renderer, fonts, 32, "Done", light)?;
        self.done_ink.set(renderer, fonts, 32, "Done", p.onlt)?;
        // Rect, shapes, labels, and which focus tween and which press tween each button uses.
        let buttons = [
            (
                pin_button(),
                &self.outer,
                &self.inner,
                &self.reveal,
                &self.reveal_ink,
                (0, 0),
            ),
            (
                less_button(),
                &self.step_outer,
                &self.step_inner,
                &self.minus,
                &self.minus_ink,
                (1, 1),
            ),
            (
                more_button(),
                &self.step_outer,
                &self.step_inner,
                &self.plus,
                &self.plus_ink,
                (1, 2),
            ),
            (
                DONE,
                &self.done_outer,
                &self.done_inner,
                &self.done,
                &self.done_ink,
                (2, 3),
            ),
        ];
        for (rect, outer, inner, label, ink, (f, h)) in buttons {
            let focused = self.focused[f].value(now);
            let held = self.pressed[h].value(now);
            let s = button_scale(focused, held, 0.05);
            let r = place(rect);
            let grown = Rect {
                x: r.x - r.w * (s - 1.0) / 2.0,
                y: r.y - r.h * (s - 1.0) / 2.0,
                w: r.w * s,
                h: r.h * s,
            };
            renderer.draw(outer, grown, tint(light, 0.35 + 0.65 * focused));
            if focused < 1.0 {
                let inset = Rect {
                    x: grown.x + 2.0 * scale * s,
                    y: grown.y + 2.0 * scale * s,
                    w: grown.w - 4.0 * scale * s,
                    h: grown.h - 4.0 * scale * s,
                };
                renderer.draw(inner, inset, tint(p.bg, 0.95 * (1.0 - focused)));
            }
            for (text, a) in [(label, 1.0 - focused), (ink, focused)] {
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
        Ok(())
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
            hit(x, y)
        };
        assert_eq!(at(pin_button()), Some(Row::Pin));
        assert_eq!(at(less_button()), Some(Row::Less));
        assert_eq!(at(more_button()), Some(Row::More));
        assert_eq!(at(DONE), Some(Row::Done));
        let between = less_button().x + STEP_BUTTON + STEP_VALUE_W / 2.0;
        assert_eq!(hit(between, centre(less_button()).1), None);
        assert_eq!(hit(PANEL.x + 5.0, PANEL.y + 5.0), None);
        assert_eq!(hit(5.0, 5.0), None);
    }

    #[test]
    fn the_stepper_sits_inside_the_panel_above_done() {
        for r in [less_button(), more_button()] {
            assert!(r.x >= CONTENT_X && r.x + r.w <= CONTENT_X + CONTENT_W);
            assert!(r.y + r.h < DONE.y, "clear of the Done button");
        }
        assert!(less_button().x + STEP_BUTTON < more_button().x);
    }
}
