//! Draws the restart hint's two buttons and the failure note over the brand screen (`scene` draws
//! the symbol, the title and the body). Fixed brand colours, not the cover's palette.

use std::time::Instant;

use crate::anim::{Curve, Tween};
use crate::draw::{Rect, Renderer, Texture};
use crate::empty::{BUTTONS, NOTE_Y};
use crate::label::Label;
use crate::restart::{Button, View};
use crate::scene::{LIGHT, SAND};
use crate::settings_draw::{draw_button, ButtonArt, INK};
use crate::shapes;
use crate::text::Fonts;

const WIDTH: f32 = 1920.0;
/// The focus comes in over this long, and a press over this.
const FOCUS_MS: f32 = 160.0;
const PRESS_IN_MS: f32 = 80.0;
const PRESS_OUT_MS: f32 = 180.0;

/// The button under a point, if any.
pub fn hit(x: f32, y: f32) -> Option<Button> {
    let over = |r: &Rect| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h;
    [Button::Reboot, Button::NotNow]
        .into_iter()
        .zip(&BUTTONS)
        .find_map(|(button, rect)| over(rect).then_some(button))
}

pub struct HintArt {
    outer: Texture,
    inner: Texture,
    reboot: Label,
    reboot_ink: Label,
    not_now: Label,
    not_now_ink: Label,
    note: Label,
    focused: [Tween; 2],
    pressed: [Tween; 2],
}

impl HintArt {
    pub fn build(renderer: &Renderer) -> Self {
        let up = |image| renderer.upload(&image);
        let (w, h) = (BUTTONS[0].w as u32, BUTTONS[0].h as u32);
        let now = Instant::now();
        let tween = || Tween::new(0.0, 1.0, now);
        Self {
            outer: up(shapes::rounded(w, h, 36.0)),
            inner: up(shapes::rounded(w - 4, h - 4, 34.0)),
            reboot: Label::new(),
            reboot_ink: Label::new(),
            not_now: Label::new(),
            not_now_ink: Label::new(),
            note: Label::new(),
            focused: [tween(), tween()],
            pressed: [tween(), tween()],
        }
    }

    /// The buttons (and the note after a failed call) at `alpha`.
    pub fn draw(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        view: View,
        alpha: f32,
        now: Instant,
    ) -> Result<(), String> {
        if alpha <= 0.0 {
            return Ok(());
        }
        let word = if view.pending {
            "Rebooting\u{2026}"
        } else {
            "Reboot now"
        };
        self.reboot.set(renderer, fonts, 32, word, LIGHT)?;
        self.reboot_ink.set(renderer, fonts, 32, word, INK)?;
        self.not_now.set(renderer, fonts, 32, "Not now", LIGHT)?;
        self.not_now_ink.set(renderer, fonts, 32, "Not now", INK)?;
        for (i, button) in [Button::Reboot, Button::NotNow].into_iter().enumerate() {
            let on = |yes: bool| if yes { 1.0 } else { 0.0 };
            self.focused[i].set(now, on(view.focus == button), FOCUS_MS, Curve::Out);
            if view.held == Some(button) {
                self.pressed[i].set(now, 1.0, PRESS_IN_MS, Curve::Lin);
            } else {
                self.pressed[i].set(now, 0.0, PRESS_OUT_MS, Curve::Out);
            }
        }
        // While the reboot call is out, both buttons are dimmed.
        let buttons = if view.pending { 0.5 * alpha } else { alpha };
        let pairs = [
            (&self.reboot, &self.reboot_ink),
            (&self.not_now, &self.not_now_ink),
        ];
        for (i, (label, ink)) in pairs.into_iter().enumerate() {
            let art = ButtonArt {
                outer: &self.outer,
                inner: &self.inner,
                label,
                ink,
            };
            draw_button(
                renderer,
                &art,
                BUTTONS[i],
                1.0,
                LIGHT,
                (self.focused[i].value(now), self.pressed[i].value(now)),
                buttons,
            );
        }
        if view.failed {
            self.note.set(
                renderer,
                fonts,
                30,
                "Could not reboot. Unplug the TV for a moment, then switch it on again.",
                SAND,
            )?;
            if let Some(t) = &self.note.texture {
                let (w, h) = (t.width as f32, t.height as f32);
                renderer.draw(
                    t,
                    Rect {
                        x: (WIDTH - w) / 2.0,
                        y: NOTE_Y,
                        w,
                        h,
                    },
                    [1.0, 1.0, 1.0, alpha],
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_on_a_button_hits_it_and_one_between_does_not() {
        assert_eq!(hit(700.0, 830.0), Some(Button::Reboot));
        assert_eq!(hit(1100.0, 830.0), Some(Button::NotNow));
        assert_eq!(hit(960.0, 830.0), None, "the gap between the buttons");
        assert_eq!(hit(700.0, 790.0), None, "above");
        assert_eq!(hit(644.0, 803.0), Some(Button::Reboot), "the corner is in");
        assert_eq!(hit(944.0, 803.0), None, "the right edge is out");
    }
}
