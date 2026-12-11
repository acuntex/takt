//! Draws the dock from its model: the panel, the seek bar, three round buttons and the state.
//!
//! The shapes are built once per palette; the two time labels and the state line are rebuilt when
//! their text changes. Positions follow the mockup on the 1920x1080 canvas.

use std::time::Instant;

use crate::anim::{Curve, Tween};
use crate::dock::{Focus, Hit};
use crate::draw::{Rect, Renderer, Texture};
use crate::palette::mix;
use crate::palette::Palette;
use crate::pixels::Rgba;
use crate::shapes::{self, Icon};
use crate::text::{Face, Fonts};

/// How far the dock sits below its place while hidden.
const SLIDE: f32 = 230.0;

pub const PANEL: Rect = Rect {
    x: 96.0,
    y: 850.0,
    w: 1728.0,
    h: 176.0,
};
const BUTTON: f32 = 84.0;
const BIG: f32 = 102.0;
const GAP: f32 = 26.0;
/// The vertical middle of the button row and the state line.
const ROW_Y: f32 = PANEL.y + PANEL.h - 14.0 - 55.0;
/// The vertical middle of the seek row.
const SEEK_Y: f32 = PANEL.y + 20.0 + 20.0;
const TIME_W: f32 = 96.0;
/// The Settings pill: right edge on the dock's inner edge, centred on the second row.
const PILL: Rect = Rect {
    x: 1556.0,
    y: 923.0,
    w: 220.0,
    h: 68.0,
};
/// What an inert control keeps of its opacity.
const INERT: f32 = 0.3;

/// Where everything sits, in canvas pixels.
pub struct Layout {
    pub track: Rect,
    pub prev: Rect,
    pub play: Rect,
    pub next: Rect,
    pub settings: Rect,
}

pub fn layout() -> Layout {
    let track = Rect {
        x: PANEL.x + 48.0 + TIME_W + 24.0,
        y: SEEK_Y - 4.0,
        w: PANEL.w - 2.0 * (48.0 + TIME_W + 24.0),
        h: 8.0,
    };
    let total = BUTTON + GAP + BIG + GAP + BUTTON;
    let left = PANEL.x + PANEL.w / 2.0 - total / 2.0;
    let square = |x: f32, side: f32| Rect {
        x,
        y: ROW_Y - side / 2.0,
        w: side,
        h: side,
    };
    Layout {
        track,
        prev: square(left, BUTTON),
        play: square(left + BUTTON + GAP, BIG),
        next: square(left + BUTTON + GAP + BIG + GAP, BUTTON),
        settings: PILL,
    }
}

/// The control under a point, with how far along the seek bar it is. The bar's hit area is taller
/// than the bar itself, the buttons' are their circles' squares.
pub fn hit(x: f32, y: f32) -> Option<Hit> {
    let l = layout();
    let inside = |r: Rect| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h;
    for (rect, focus) in [
        (l.prev, Focus::Prev),
        (l.play, Focus::Play),
        (l.next, Focus::Next),
        (l.settings, Focus::Settings),
    ] {
        if inside(rect) {
            return Some(Hit { focus, ratio: 0.0 });
        }
    }
    let bar = Rect {
        y: SEEK_Y - 20.0,
        h: 40.0,
        ..l.track
    };
    if inside(bar) {
        let ratio = ((x - l.track.x) / l.track.w).clamp(0.0, 1.0);
        return Some(Hit {
            focus: Focus::Seek,
            ratio,
        });
    }
    None
}

/// What the drawing needs from the app each frame.
pub struct Show<'a> {
    /// 0 hidden, 1 fully shown; the slide and the fade follow it.
    pub amount: f32,
    /// The frame's time, the one clock every tween reads.
    pub now: Instant,
    /// A track is playing or paused: otherwise the bar and the transport are inert.
    pub active: bool,
    pub focus: Focus,
    /// The control the button is held down on.
    pub pressed: Option<Focus>,
    pub playing: bool,
    pub position_ms: Option<u64>,
    pub duration_ms: Option<u64>,
    /// A seek target to show instead of the position.
    pub seek_ms: Option<u64>,
    pub palette: &'a Palette,
}

struct Label {
    text: String,
    color: [u8; 3],
    has_texture: bool,
    texture: Option<Texture>,
}

impl Label {
    fn new() -> Self {
        Self {
            text: String::new(),
            color: [0; 3],
            has_texture: false,
            texture: None,
        }
    }

    /// Whether the picture has to be made again: other text, another colour, or none yet.
    fn stale(&self, text: &str, color: [u8; 3]) -> bool {
        !self.has_texture || self.text != text || self.color != color
    }

    fn set(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        size: i32,
        text: &str,
        color: [u8; 3],
    ) -> Result<(), String> {
        if !self.stale(text, color) {
            return Ok(());
        }
        let image: Option<Rgba> =
            fonts.line(Face::Sans, size, text, [color[0], color[1], color[2], 255])?;
        self.texture = image.map(|image| renderer.upload(&image));
        self.text = text.to_owned();
        self.color = color;
        self.has_texture = true;
        Ok(())
    }
}

pub struct DockArt {
    panel: Texture,
    small: Texture,
    big: Texture,
    small_ring: Texture,
    big_ring: Texture,
    knob: Texture,
    prev: Texture,
    next: Texture,
    play: Texture,
    pause: Texture,
    elapsed: Label,
    remaining: Label,
    state: Label,
    pill: Texture,
    pill_sand: Label,
    pill_ink: Label,
    /// How focused each control is, 0 to 1: the seek bar, Previous, Play/Pause, Next, Settings.
    focused: [Tween; 5],
    /// How far each button is pressed in, 0 to 1: Previous, Play/Pause, Next, Settings.
    pressed: [Tween; 4],
}

/// The scale of a control: focus grows it by `grow` (0.08 for the circles, 0.06 for the pill), a
/// held button shrinks it to 0.96 instead.
pub fn button_scale(focused: f32, pressed: f32, grow: f32) -> f32 {
    let at_focus = 1.0 + grow * focused;
    at_focus + (0.96 - at_focus) * pressed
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

impl DockArt {
    /// The shapes are white and tinted when drawn, so one set serves every palette.
    pub fn build(renderer: &Renderer, now: Instant) -> Self {
        let up = |image: Rgba| renderer.upload(&image);
        Self {
            panel: up(shapes::rounded(PANEL.w as u32, PANEL.h as u32, 40.0)),
            small: up(shapes::disc(BUTTON as u32)),
            big: up(shapes::disc(BIG as u32)),
            small_ring: up(shapes::ring(BUTTON as u32, 3.0)),
            big_ring: up(shapes::ring(BIG as u32, 3.0)),
            knob: up(shapes::disc(28)),
            prev: up(shapes::icon(Icon::Prev, 38)),
            next: up(shapes::icon(Icon::Next, 38)),
            play: up(shapes::icon(Icon::Play, 46)),
            pause: up(shapes::icon(Icon::Pause, 46)),
            elapsed: Label::new(),
            remaining: Label::new(),
            state: Label::new(),
            pill: up(shapes::rounded(PILL.w as u32, PILL.h as u32, 34.0)),
            pill_sand: Label::new(),
            pill_ink: Label::new(),
            focused: [Tween::new(0.0, 1.0, now); 5],
            pressed: [Tween::new(0.0, 1.0, now); 4],
        }
    }

    pub fn draw(&mut self, renderer: &Renderer, fonts: &Fonts, show: &Show) -> Result<(), String> {
        if show.amount <= 0.0 {
            return Ok(());
        }
        let p = show.palette;
        let now = show.now;
        // Focus and the press look glide: each control has its own tween, so a fast run of keys
        // leaves two or three fading at once.
        let order = [
            Focus::Seek,
            Focus::Prev,
            Focus::Play,
            Focus::Next,
            Focus::Settings,
        ];
        for (tween, focus) in self.focused.iter_mut().zip(order) {
            tween.set(
                now,
                f32::from(u8::from(show.focus == focus)),
                180.0,
                Curve::Out,
            );
        }
        for (tween, focus) in self.pressed.iter_mut().zip(&order[1..]) {
            if show.pressed == Some(*focus) {
                tween.set(now, 1.0, 80.0, Curve::Lin);
            } else {
                tween.set(now, 0.0, 180.0, Curve::Out);
            }
        }
        // The slide and the fade follow the dock's own tween, which is already eased.
        let alpha = (show.amount * 1.3).min(1.0);
        let dy = SLIDE * (1.0 - show.amount);
        let tint = |[r, g, b]: [u8; 3], a: f32| {
            [
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                a * alpha,
            ]
        };
        let at = |r: Rect| Rect { y: r.y + dy, ..r };

        renderer.draw(&self.panel, at(PANEL), tint(p.bg, 0.78));

        // The seek row.
        let l = layout();
        let seekable = show.active && show.position_ms.is_some() && show.duration_ms.is_some();
        if let (Some(position), Some(duration)) = (
            show.position_ms.filter(|_| show.active),
            show.duration_ms.filter(|_| show.active),
        ) {
            let shown = show.seek_ms.unwrap_or(position).min(duration);
            let ratio = (shown as f64 / duration as f64).clamp(0.0, 1.0) as f32;
            let seek_focus = self.focused[0].value(now);
            let grow = 3.0 * seek_focus;
            let track = Rect {
                y: l.track.y - grow + dy,
                h: l.track.h + 2.0 * grow,
                ..l.track
            };
            renderer.fill(track, tint(p.text, 0.18));
            renderer.fill(
                Rect {
                    w: track.w * ratio,
                    ..track
                },
                tint(p.acc, 1.0),
            );
            let knob_alpha = if show.seek_ms.is_some() {
                1.0
            } else {
                seek_focus
            };
            if knob_alpha > 0.0 {
                let knob = Rect {
                    x: track.x + track.w * ratio - 14.0,
                    y: track.y + track.h / 2.0 - 14.0,
                    w: 28.0,
                    h: 28.0,
                };
                let color = if show.seek_ms.is_some() { p.acc } else { p.lt };
                renderer.draw(&self.knob, knob, tint(color, knob_alpha));
            }
            self.elapsed
                .set(renderer, fonts, 26, &clock(shown), p.text)?;
            self.remaining.set(
                renderer,
                fonts,
                26,
                &format!("\u{2212}{}", clock(duration - shown)),
                p.text,
            )?;
            if let Some(texture) = &self.elapsed.texture {
                let rect = Rect {
                    x: PANEL.x + 48.0,
                    y: SEEK_Y - texture.height as f32 / 2.0 + dy,
                    w: texture.width as f32,
                    h: texture.height as f32,
                };
                renderer.draw(texture, rect, tint(p.text, 0.85));
            }
            if let Some(texture) = &self.remaining.texture {
                let rect = Rect {
                    x: PANEL.x + PANEL.w - 48.0 - texture.width as f32,
                    y: SEEK_Y - texture.height as f32 / 2.0 + dy,
                    w: texture.width as f32,
                    h: texture.height as f32,
                };
                renderer.draw(texture, rect, tint(p.text, 0.85));
            }
        }

        if !show.active {
            // Nothing to seek: the bar rests empty and dim, like the inert buttons.
            renderer.fill(
                Rect {
                    y: l.track.y + dy,
                    ..l.track
                },
                tint(p.text, 0.18 * INERT),
            );
        }

        // The buttons: a ring, filled light when focused, with the icon inside.
        let buttons = [
            (Focus::Prev, l.prev, &self.prev, false),
            (
                Focus::Play,
                l.play,
                if show.playing {
                    &self.pause
                } else {
                    &self.play
                },
                true,
            ),
            (Focus::Next, l.next, &self.next, false),
        ];
        for (i, (_, rect, icon, big)) in buttons.into_iter().enumerate() {
            let focused = self.focused[i + 1].value(now);
            let held = self.pressed[i].value(now);
            let rect = at(rect);
            let live = if show.active { 1.0 } else { INERT };
            let (disc, ring) = if big {
                (&self.big, &self.big_ring)
            } else {
                (&self.small, &self.small_ring)
            };
            // Unfocused: a ring, and for Play a faint fill. Focused: the light disc. They cross-fade.
            if focused < 1.0 {
                let rest = 1.0 - focused;
                if big {
                    renderer.draw(disc, rect, tint(p.text, 0.1 * rest * live));
                }
                renderer.draw(ring, rect, tint(p.text, 0.4 * rest * live));
            }
            if focused > 0.0 {
                let scale = button_scale(focused, held, 0.08);
                let grown = Rect {
                    x: rect.x - rect.w * (scale - 1.0) / 2.0,
                    y: rect.y - rect.h * (scale - 1.0) / 2.0,
                    w: rect.w * scale,
                    h: rect.h * scale,
                };
                renderer.draw(disc, grown, tint(p.lt, focused * live));
            }
            let side = icon.width as f32;
            let at_icon = Rect {
                x: rect.x + (rect.w - side) / 2.0,
                y: rect.y + (rect.h - side) / 2.0,
                w: side,
                h: side,
            };
            renderer.draw(icon, at_icon, tint(mix(p.lt, p.onlt, focused), 1.0 * live));
        }

        // The Settings pill: a sliders icon and the word, light when focused.
        {
            let focused = self.focused[4].value(now);
            let held = self.pressed[3].value(now);
            let scale = button_scale(focused, held, 0.06);
            let rect = at(PILL);
            let grown = Rect {
                x: rect.x - rect.w * (scale - 1.0) / 2.0,
                y: rect.y - rect.h * (scale - 1.0) / 2.0,
                w: rect.w * scale,
                h: rect.h * scale,
            };
            renderer.draw(&self.pill, grown, tint(p.text, 0.08 * (1.0 - focused)));
            renderer.draw(&self.pill, grown, tint(p.lt, focused));
            let sand = mix(p.text, p.bg, 0.35);
            self.pill_sand.set(renderer, fonts, 30, "Settings", sand)?;
            self.pill_ink.set(renderer, fonts, 30, "Settings", p.onlt)?;
            let centre = grown.y + grown.h / 2.0;
            // Three 3 px strokes with a 10 px knob each, drawn as quads inside a 34 px box.
            let (ix, iy) = (grown.x + 26.0 * scale, centre - 17.0 * scale);
            let (icon_sand, icon_ink) = (tint(sand, 1.0 - focused), tint(p.onlt, focused));
            for (row, knob) in [(0.0_f32, 0.3_f32), (1.0, 0.7), (2.0, 0.45)] {
                let y = iy + (4.0 + row * 13.0) * scale;
                for color in [icon_sand, icon_ink] {
                    renderer.fill(
                        Rect {
                            x: ix,
                            y,
                            w: 34.0 * scale,
                            h: 3.0 * scale,
                        },
                        color,
                    );
                    renderer.fill(
                        Rect {
                            x: ix + (34.0 - 10.0) * knob * scale,
                            y: y - 3.5 * scale,
                            w: 10.0 * scale,
                            h: 10.0 * scale,
                        },
                        color,
                    );
                }
            }
            for (label, color_alpha) in
                [(&self.pill_sand, 1.0 - focused), (&self.pill_ink, focused)]
            {
                if let Some(texture) = &label.texture {
                    let w = texture.width as f32 * scale;
                    let h = texture.height as f32 * scale;
                    let x = grown.x + (26.0 + 34.0 + 14.0) * scale;
                    renderer.draw(
                        texture,
                        Rect {
                            x,
                            y: centre - h / 2.0,
                            w,
                            h,
                        },
                        tint([255, 255, 255], color_alpha),
                    );
                }
            }
        }

        // The state line.
        let line = if show.seek_ms.is_some() && seekable {
            "Seeking"
        } else if show.playing {
            "Playing"
        } else {
            "Paused"
        };
        self.state.set(renderer, fonts, 30, line, p.text)?;
        if let Some(texture) = self.state.texture.as_ref().filter(|_| show.active) {
            let rect = Rect {
                x: PANEL.x + 48.0,
                y: ROW_Y - texture.height as f32 / 2.0 + dy,
                w: texture.width as f32,
                h: texture.height as f32,
            };
            renderer.draw(texture, rect, tint(p.text, 0.85));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inside(outer: Rect, inner: Rect) -> bool {
        inner.x >= outer.x
            && inner.y >= outer.y
            && inner.x + inner.w <= outer.x + outer.w
            && inner.y + inner.h <= outer.y + outer.h
    }

    #[test]
    fn everything_sits_inside_the_panel_and_the_buttons_do_not_touch() {
        let l = layout();
        for part in [l.track, l.prev, l.play, l.next] {
            assert!(inside(PANEL, part));
        }
        assert!(l.prev.x + l.prev.w < l.play.x);
        assert!(l.play.x + l.play.w < l.next.x);
        assert!(
            l.track.y + l.track.h < l.prev.y,
            "seek row above the buttons"
        );
    }

    fn centre(r: Rect) -> (f32, f32) {
        (r.x + r.w / 2.0, r.y + r.h / 2.0)
    }

    #[test]
    fn a_point_maps_to_the_control_under_it() {
        let l = layout();
        for (rect, focus) in [
            (l.prev, Focus::Prev),
            (l.play, Focus::Play),
            (l.next, Focus::Next),
        ] {
            let (x, y) = centre(rect);
            assert_eq!(hit(x, y).map(|h| h.focus), Some(focus));
        }
        let (_, y) = centre(l.track);
        let mid = hit(l.track.x + l.track.w / 2.0, y).expect("the bar");
        assert_eq!(mid.focus, Focus::Seek);
        assert!((mid.ratio - 0.5).abs() < 0.001);
        assert_eq!(
            hit(l.track.x - 1.0, y).map(|h| h.focus),
            None,
            "outside the bar"
        );
        assert_eq!(
            hit(l.track.x + l.track.w - 0.1, y + 15.0).map(|h| h.ratio.round()),
            Some(1.0)
        );
    }

    #[test]
    fn the_gaps_the_panel_and_what_is_above_it_hit_nothing() {
        let l = layout();
        assert!(hit(l.prev.x + l.prev.w + 3.0, centre(l.prev).1).is_none());
        assert!(hit(PANEL.x + 5.0, PANEL.y + PANEL.h - 5.0).is_none());
        assert!(hit(900.0, PANEL.y - 30.0).is_none());
        assert!(hit(-5.0, -5.0).is_none());
    }

    #[test]
    fn the_buttons_are_centred_in_the_panel() {
        let l = layout();
        let middle = (l.prev.x + l.next.x + l.next.w) / 2.0;
        assert!((middle - (PANEL.x + PANEL.w / 2.0)).abs() < 0.01);
    }

    #[test]
    fn a_label_is_rebuilt_when_its_colour_changes_not_only_its_text() {
        let mut label = Label::new();
        assert!(label.stale("Playing", [255, 255, 255]));
        label.text = "Playing".to_owned();
        label.color = [255, 255, 255];
        label.has_texture = true;
        assert!(!label.stale("Playing", [255, 255, 255]));
        assert!(label.stale("Paused", [255, 255, 255]));
        assert!(label.stale("Playing", [10, 10, 10]));
    }

    #[test]
    fn the_clock_reads_minutes_and_seconds_and_hours_when_needed() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(61_999), "1:01");
        assert_eq!(clock(3_599_000), "59:59");
        assert_eq!(clock(3_725_000), "1:02:05");
    }

    #[test]
    fn a_button_grows_with_focus_and_shrinks_while_held() {
        assert_eq!(button_scale(0.0, 0.0, 0.08), 1.0);
        assert!((button_scale(1.0, 0.0, 0.08) - 1.08).abs() < 1e-6);
        assert!((button_scale(1.0, 1.0, 0.08) - 0.96).abs() < 1e-6);
        assert!(
            (button_scale(1.0, 0.0, 0.06) - 1.06).abs() < 1e-6,
            "the pill grows less"
        );
        let half = button_scale(0.5, 0.0, 0.08);
        assert!(
            half > 1.0 && half < 1.08,
            "in between while the focus fades"
        );
    }
}
