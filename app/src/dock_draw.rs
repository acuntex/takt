//! Draws the controls (S 10): three discs under the stem, the Settings pill at the right and the
//! legends beside them, sliding up from below the screen; and the disc on the cover after a
//! command. Where everything stands is `plane::controls`; the focus look is `button`'s.

use std::time::Instant;

use crate::batch::Batch;
use crate::button::{self, Feel, Rest, Shape, FOCUS, FOCUS_MS};
use crate::colours::{CREAM, INK};
use crate::control::Transport;
use crate::dock::Focus;
use crate::draw::{tint, Rect, Renderer};
use crate::label::Label;
use crate::palette::{mix, scale};
use crate::plane::controls::{self, Glyph};
use crate::plane::layout::Layout;
use crate::plane::legend::{self, Item};
use crate::plane::legend_draw::Legends;
use crate::text::Fonts;

/// The word on the Settings pill.
const SETTINGS: &str = "Settings";
const SETTINGS_SIZE: i32 = 32;

type Rgb = [u8; 3];

/// What the drawing needs from the app each frame.
pub struct Show {
    /// 0 hidden, 1 fully shown: the row slides with it.
    pub amount: f32,
    /// The frame's time, the one clock every tween reads.
    pub now: Instant,
    /// A track is playing or paused: otherwise the transport is inert.
    pub active: bool,
    /// The track has a length: the seek can be reached.
    pub seekable: bool,
    pub focus: Focus,
    /// The control the button is held down on.
    pub pressed: Option<Focus>,
    pub playing: bool,
    /// The last command sent and when: the disc on the cover.
    pub sent: Option<(Transport, Instant)>,
    /// The floor the row stands on.
    pub floor: Rgb,
    pub layout: Layout,
}

pub struct DockArt {
    /// The focus and the press of each control, at `focus as usize`.
    feel: [Feel; 5],
    /// The legends at the left and at the right.
    legends: [Legends; 2],
    word: Label,
    batch: Batch,
}

/// `m:ss`, or `h:mm:ss` from an hour on.
pub fn clock(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// The glyph of a command, for the disc on the cover.
fn glyph_of(transport: Transport) -> Glyph {
    match transport {
        Transport::Play => Glyph::Play,
        Transport::Pause => Glyph::Pause,
        Transport::Next => Glyph::Next,
        Transport::Prev => Glyph::Prev,
    }
}

/// The legends beside the controls: at the left, and at the right.
fn legends(show: &Show) -> (&'static [Item], &'static [Item]) {
    if !show.active {
        (&legend::INERT, &[])
    } else if show.focus == Focus::Seek {
        (&legend::SEEK, &legend::CLOSE)
    } else if show.seekable {
        (&legend::ROW, &legend::CLOSE)
    } else {
        (&legend::ROW_NO_SEEK, &legend::CLOSE)
    }
}

impl DockArt {
    pub fn build(now: Instant) -> Self {
        Self {
            feel: [Feel::new(now); 5],
            legends: [Legends::new(), Legends::new()],
            word: Label::new(),
            batch: Batch::default(),
        }
    }

    pub fn draw(&mut self, renderer: &Renderer, fonts: &Fonts, show: &Show) -> Result<(), String> {
        let now = show.now;
        let order = [
            Focus::Seek,
            Focus::Prev,
            Focus::Play,
            Focus::Next,
            Focus::Settings,
        ];
        for (feel, focus) in self.feel.iter_mut().zip(order) {
            let held = show.pressed == Some(focus);
            feel.set(now, show.focus == focus, held, FOCUS_MS);
        }
        if show.amount > 0.0 {
            self.row(renderer, fonts, show)?;
        }
        self.disc(renderer, show);
        Ok(())
    }

    fn row(&mut self, renderer: &Renderer, fonts: &Fonts, show: &Show) -> Result<(), String> {
        let (now, floor) = (show.now, show.floor);
        let dy = controls::slide(show.amount);
        let rest = Rest {
            fill: scale(floor, controls::REST_FILL),
            outline: mix(floor, CREAM, controls::REST_OUTLINE),
            width: controls::REST_WIDTH,
        };
        self.batch.clear();
        let discs = [
            (Focus::Prev, Glyph::Prev),
            (
                Focus::Play,
                if show.playing {
                    Glyph::Pause
                } else {
                    Glyph::Play
                },
            ),
            (Focus::Next, Glyph::Next),
        ];
        for (focus, glyph) in discs {
            let Some(shape) = controls::shape(focus).map(|s| s.offset((0.0, dy))) else {
                continue;
            };
            let (drawn, colour) = if show.active {
                let feel = &self.feel[focus as usize];
                let (f, held) = (feel.focused(now), feel.held(now));
                let drawn = button::draw(&mut self.batch, shape, rest, FOCUS, (f, held));
                (drawn, button::content(f, CREAM))
            } else {
                let inert = Rest { width: 0.0, ..rest };
                let drawn = button::draw(&mut self.batch, shape, inert, FOCUS, (0.0, 0.0));
                (drawn, mix(floor, CREAM, controls::INERT_GLYPH))
            };
            let size = drawn.radius * controls::GLYPH;
            for part in controls::glyph(glyph, drawn.middle(), size) {
                self.batch.polygon(&part, 0.0, tint(colour, 1.0));
            }
        }
        let feel = &self.feel[Focus::Settings as usize];
        let (f, held) = (feel.focused(now), feel.held(now));
        let pill = controls::shape(Focus::Settings).map(|s| s.offset((0.0, dy)));
        let drawn = pill.map(|pill| button::draw(&mut self.batch, pill, rest, FOCUS, (f, held)));
        renderer.batch(&self.batch);
        if let Some(drawn) = drawn {
            word(
                renderer,
                fonts,
                &mut self.word,
                drawn,
                button::content(f, CREAM),
            )?;
        }
        let (left, right) = legends(show);
        let colour = mix(floor, CREAM, controls::LEGEND);
        let [at_left, at_right] = &mut self.legends;
        at_left.draw(renderer, fonts, left, (legend::LEFT, false), colour, dy)?;
        at_right.draw(renderer, fonts, right, (legend::CLOSE_X, false), colour, dy)
    }

    /// The disc on the cover, scaling in and out over its time.
    fn disc(&mut self, renderer: &Renderer, show: &Show) {
        let Some((transport, since)) = show.sent.filter(|_| show.active) else {
            return;
        };
        let age = show.now.saturating_duration_since(since).as_secs_f32() * 1000.0;
        let k = controls::shown(age, controls::DISC_MS);
        if k <= 0.0 {
            return;
        }
        let centre = controls::disc_centre(show.layout);
        self.batch.clear();
        self.batch
            .disc(centre, controls::DISC_R * k, 0.0, tint(CREAM, 1.0));
        for part in controls::glyph(glyph_of(transport), centre, controls::DISC_GLYPH * k) {
            self.batch.polygon(&part, 0.0, tint(INK, 1.0));
        }
        renderer.batch(&self.batch);
    }
}

/// The word on the Settings pill, centred on it and scaled with it.
fn word(
    renderer: &Renderer,
    fonts: &Fonts,
    label: &mut Label,
    drawn: Shape,
    colour: Rgb,
) -> Result<(), String> {
    label.set(renderer, fonts, SETTINGS_SIZE, SETTINGS, CREAM)?;
    if let Some(t) = &label.texture {
        let k = drawn.radius / (controls::PILL.2 / 2.0);
        let (w, h) = (t.width as f32 * k, t.height as f32 * k);
        let (x, y) = drawn.middle();
        let at = Rect {
            x: (x - w / 2.0).round(),
            y: (y - h / 2.0).round(),
            w,
            h,
        };
        renderer.draw(t, at, tint(colour, 1.0));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_reads_minutes_and_seconds_and_hours_when_needed() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(61_999), "1:01");
        assert_eq!(clock(3_599_000), "59:59");
        assert_eq!(clock(3_725_000), "1:02:05");
    }
}
