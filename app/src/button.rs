//! The focus and the press of a button: their times and the scale they give.

use std::time::Instant;

use crate::anim::{Curve, Tween};
use crate::batch::Batch;
use crate::colours::{CREAM, INK};
use crate::draw::Rect;
use crate::palette::mix;

type Rgb = [u8; 3];

/// The focus comes in over this long.
pub const FOCUS_MS: f32 = 160.0;
/// A press comes in over this long, and goes out over this.
const PRESS_IN_MS: f32 = 80.0;
const PRESS_OUT_MS: f32 = 180.0;

/// The focus's light on the dark surfaces (the controls, the settings sheet, the restart hint):
/// a focused button fills with it, and what stands on it turns ink. About's cream sheet inverts it.
pub const FOCUS: Rgb = CREAM;

/// The one focus look: a focused button grows by this share, and a ring this wide lies this far
/// outside it (its outer edge).
pub const GROW: f32 = 0.04;
pub const RING_GAP: f32 = 8.0;
pub const RING: f32 = 4.0;

/// A button's outline: a capsule from `a` to `b`, `radius` around that line; a disc when the two
/// are equal. Drawing and the pointer's hit test share it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub a: (f32, f32),
    pub b: (f32, f32),
    pub radius: f32,
}

impl Shape {
    pub fn disc(centre: (f32, f32), radius: f32) -> Self {
        Self {
            a: centre,
            b: centre,
            radius,
        }
    }

    /// The pill that fills `rect`, its ends round.
    pub fn pill(rect: Rect) -> Self {
        let r = rect.h / 2.0;
        let y = rect.y + r;
        Self {
            a: (rect.x + r, y),
            b: (rect.x + rect.w - r, y),
            radius: r,
        }
    }

    pub fn middle(self) -> (f32, f32) {
        ((self.a.0 + self.b.0) / 2.0, (self.a.1 + self.b.1) / 2.0)
    }

    /// Whether a point lies on it, its outline included.
    pub fn contains(self, x: f32, y: f32) -> bool {
        let (dx, dy) = (self.b.0 - self.a.0, self.b.1 - self.a.1);
        let length = dx * dx + dy * dy;
        let t = if length > 0.0 {
            (((x - self.a.0) * dx + (y - self.a.1) * dy) / length).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (px, py) = (self.a.0 + t * dx, self.a.1 + t * dy);
        (x - px).hypot(y - py) <= self.radius
    }

    /// Moved by `(dx, dy)`.
    pub fn offset(self, (dx, dy): (f32, f32)) -> Self {
        let at = |(x, y): (f32, f32)| (x + dx, y + dy);
        Self {
            a: at(self.a),
            b: at(self.b),
            ..self
        }
    }

    /// Grown or shrunk by `s` about its middle.
    pub fn scaled(self, s: f32) -> Self {
        let (mx, my) = self.middle();
        let at = |(x, y): (f32, f32)| (mx + (x - mx) * s, my + (y - my) * s);
        Self {
            a: at(self.a),
            b: at(self.b),
            radius: self.radius * s,
        }
    }
}

/// How a button looks without the focus: its fill, and an outline `width` wide inside its edge
/// (none at 0).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rest {
    pub fill: Rgb,
    pub outline: Rgb,
    pub width: f32,
}

/// Draws a button `focused` and `held` as much as they are (0 to 1): the fill and the outline go
/// from their rest colours to `light`, the button grows to 1.04 and a ring of `light` grows in
/// outside it. Every colour is opaque, nothing fades over the floor. Gives back the shape as
/// drawn, for its content.
pub fn draw(
    batch: &mut Batch,
    shape: Shape,
    rest: Rest,
    light: Rgb,
    (focused, held): (f32, f32),
) -> Shape {
    let shape = shape.scaled(button_scale(focused, held, GROW));
    let ink = |colour: Rgb| crate::draw::tint(colour, 1.0);
    if focused > 0.0 {
        let outer = shape.radius + RING_GAP;
        batch.ring(shape.a, shape.b, outer, RING * focused, ink(light));
    }
    let fill = mix(rest.fill, light, focused);
    batch.capsule(shape.a, shape.b, shape.radius, 0.0, ink(fill));
    if rest.width > 0.0 {
        let outline = mix(rest.outline, light, focused);
        batch.ring(shape.a, shape.b, shape.radius, rest.width, ink(outline));
    }
    shape
}

/// The colour of what stands on a button: `light` at rest, ink on the light fill.
pub fn content(focused: f32, light: Rgb) -> Rgb {
    mix(light, INK, focused)
}

/// The scale of a control: focus grows it by `grow` (0.08 for the circles, 0.06 for the pill), a
/// held button shrinks it to 0.96 instead.
pub fn button_scale(focused: f32, pressed: f32, grow: f32) -> f32 {
    let at_focus = 1.0 + grow * focused;
    at_focus + (0.96 - at_focus) * pressed
}

/// How focused and how held one control is, each 0 to 1.
#[derive(Clone, Copy)]
pub struct Feel {
    focus: Tween,
    press: Tween,
}

impl Feel {
    /// Neither focused nor held.
    pub fn new(now: Instant) -> Self {
        let rest = Tween::new(0.0, 1.0, now);
        Self {
            focus: rest,
            press: rest,
        }
    }

    /// Aims both tweens; `focus_ms` is [`FOCUS_MS`] but for the dock.
    pub fn set(&mut self, now: Instant, focused: bool, held: bool, focus_ms: f32) {
        self.focus
            .set(now, f32::from(u8::from(focused)), focus_ms, Curve::Out);
        if held {
            self.press.set(now, 1.0, PRESS_IN_MS, Curve::Lin);
        } else {
            self.press.set(now, 0.0, PRESS_OUT_MS, Curve::Out);
        }
    }

    pub fn focused(&self, now: Instant) -> f32 {
        self.focus.value(now)
    }

    pub fn held(&self, now: Instant) -> f32 {
        self.press.value(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch::tests::top;
    use crate::colours::CREAM;
    use std::time::Duration;

    const REST: Rest = Rest {
        fill: [9, 18, 22],
        outline: [130, 140, 120],
        width: 3.0,
    };

    fn opaque([r, g, b]: Rgb) -> Option<[u8; 4]> {
        Some([r, g, b, 255])
    }

    #[test]
    fn focus_fills_light_with_a_ring_eight_outside() {
        let mut batch = Batch::default();
        let disc = Shape::disc((500.0, 500.0), 40.0);
        let drawn = draw(&mut batch, disc, REST, CREAM, (1.0, 0.0));
        let r = 40.0 * (1.0 + GROW);
        assert!((drawn.radius - r).abs() < 1e-4, "grown to 1.04");
        let at = |d: f32| top(&batch, (500.0 + d, 500.0));
        assert_eq!(at(0.0), opaque(CREAM), "light fill");
        assert_eq!(at(r - 1.0), opaque(CREAM), "the outline is light too");
        assert_eq!(at(r + RING_GAP - RING / 2.0), opaque(CREAM), "the ring");
        assert_eq!(at(r + (RING_GAP - RING) / 2.0), None, "the floor between");
        assert_eq!(at(r + RING_GAP + 1.0), None, "nothing outside");
        assert_eq!(content(1.0, CREAM), INK);
    }

    #[test]
    fn a_ring_grows_in_with_the_focus() {
        let mut batch = Batch::default();
        let disc = Shape::disc((500.0, 500.0), 40.0);
        let drawn = draw(&mut batch, disc, REST, CREAM, (0.5, 0.0));
        let outer = drawn.radius + RING_GAP;
        let at = |d: f32| top(&batch, (500.0 + d, 500.0));
        assert_eq!(at(outer - RING / 4.0), opaque(CREAM), "half the ring");
        assert_eq!(at(outer - RING * 3.0 / 4.0), None, "the other half not yet");
    }

    #[test]
    fn a_shape_moves_and_scales_with_both_ends() {
        let slant = Shape {
            a: (0.0, 0.0),
            b: (10.0, 20.0),
            radius: 4.0,
        };
        let moved = slant.offset((3.0, -2.0));
        assert_eq!(
            (moved.a, moved.b, moved.radius),
            ((3.0, -2.0), (13.0, 18.0), 4.0)
        );
        let grown = slant.scaled(2.0);
        assert_eq!(
            (grown.a, grown.b, grown.radius),
            ((-5.0, -10.0), (15.0, 30.0), 8.0)
        );
    }

    #[test]
    fn at_rest_only_fill_and_outline() {
        let mut batch = Batch::default();
        let pill = Shape::pill(Rect {
            x: 100.0,
            y: 100.0,
            w: 220.0,
            h: 72.0,
        });
        let drawn = draw(&mut batch, pill, REST, CREAM, (0.0, 0.0));
        assert_eq!(drawn, pill);
        assert_eq!(top(&batch, (210.0, 136.0)), opaque(REST.fill));
        assert_eq!(top(&batch, (210.0, 101.5)), opaque(REST.outline));
        assert_eq!(top(&batch, (210.0, 96.0)), None, "no ring");
        assert_eq!(content(0.0, CREAM), CREAM);
    }

    #[test]
    fn a_shape_contains_its_ends_and_not_its_corners() {
        let pill = Shape::pill(Rect {
            x: 0.0,
            y: 0.0,
            w: 200.0,
            h: 60.0,
        });
        assert!(pill.contains(100.0, 30.0));
        assert!(pill.contains(1.0, 30.0) && pill.contains(199.0, 30.0));
        assert!(!pill.contains(2.0, 2.0), "a rounded corner");
        assert!(!pill.contains(100.0, 61.0));
        let disc = Shape::disc((50.0, 50.0), 10.0);
        assert!(disc.contains(57.0, 57.0) && !disc.contains(58.0, 58.0));
        assert_eq!(disc.offset((1.0, -2.0)).a, (51.0, 48.0));
        let half = disc.scaled(0.5);
        assert_eq!((half.a, half.radius), ((50.0, 50.0), 5.0));
        assert_eq!(pill.scaled(0.5).a, (65.0, 30.0));
        // Slanted, the same: about its line and round its ends.
        let slant = Shape {
            a: (10.0, 20.0),
            b: (110.0, 120.0),
            radius: 10.0,
        };
        assert!(slant.contains(60.0, 70.0) && slant.contains(66.0, 64.0));
        assert!(!slant.contains(68.0, 62.0), "beside the line");
        assert!(slant.contains(115.0, 125.0) && !slant.contains(118.0, 128.0));
        assert!(slant.contains(5.0, 15.0) && !slant.contains(2.0, 12.0));
    }

    fn ms(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn a_new_feel_rests() {
        let t0 = Instant::now();
        let mut feel = Feel::new(t0);
        assert_eq!((feel.focused(t0), feel.held(t0)), (0.0, 0.0));
        // Told the same every frame, a control that was never focused stays where it was.
        feel.set(ms(t0, 16), false, false, FOCUS_MS);
        assert_eq!(
            (feel.focused(ms(t0, 32)), feel.held(ms(t0, 32))),
            (0.0, 0.0)
        );
    }

    #[test]
    fn focus_takes_its_time() {
        let t0 = Instant::now();
        let mut feel = Feel::new(t0);
        feel.set(t0, true, false, FOCUS_MS);
        assert_eq!(feel.focused(ms(t0, 80)), Curve::Out.at(0.5));
        assert!(feel.focused(ms(t0, 80)) > 0.5 && feel.focused(ms(t0, 80)) < 1.0);
        assert!(feel.focused(ms(t0, 159)) < 1.0);
        assert_eq!(feel.focused(ms(t0, 160)), 1.0);
        assert_eq!(feel.held(ms(t0, 80)), 0.0, "focus is not a press");
        // And leaves in the same time.
        feel.set(ms(t0, 200), false, false, FOCUS_MS);
        assert!(feel.focused(ms(t0, 359)) > 0.0);
        assert_eq!(feel.focused(ms(t0, 360)), 0.0);
        // A slower control is told so.
        let mut slow = Feel::new(t0);
        slow.set(t0, true, false, 180.0);
        assert!(slow.focused(ms(t0, 160)) < 1.0);
        assert_eq!(slow.focused(ms(t0, 180)), 1.0);
    }

    #[test]
    fn a_press_goes_in_fast_and_out_slowly() {
        let t0 = Instant::now();
        let mut feel = Feel::new(t0);
        feel.set(t0, false, true, FOCUS_MS);
        assert_eq!(feel.held(ms(t0, 40)), 0.5, "linear");
        assert!(feel.held(ms(t0, 79)) < 1.0);
        assert_eq!(feel.held(ms(t0, 80)), 1.0);
        assert_eq!(feel.focused(ms(t0, 80)), 0.0, "a press is not the focus");
        feel.set(ms(t0, 100), false, false, FOCUS_MS);
        assert_eq!(feel.held(ms(t0, 190)), 1.0 - Curve::Out.at(0.5));
        assert!(feel.held(ms(t0, 279)) > 0.0);
        assert_eq!(feel.held(ms(t0, 280)), 0.0);
    }

    #[test]
    fn setting_the_same_again_changes_nothing() {
        let t0 = Instant::now();
        let mut feel = Feel::new(t0);
        feel.set(t0, true, true, FOCUS_MS);
        feel.set(ms(t0, 40), true, true, FOCUS_MS);
        assert_eq!(feel.focused(ms(t0, 80)), Curve::Out.at(0.5));
        assert_eq!(feel.focused(ms(t0, 160)), 1.0);
        assert_eq!(feel.held(ms(t0, 80)), 1.0);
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
