//! Draws the restart hint's two buttons and the failure note on the stage (`plane` draws the title,
//! the body and the key hints). Fixed brand colours: there is no track.

use std::time::Instant;

use crate::batch::Batch;
use crate::button::{self, Feel, Rest, Shape, FOCUS, FOCUS_MS};
use crate::colours::{BRAND_DUSK, CREAM, SAND};
use crate::draw::{tint, Rect, Renderer};
use crate::label::Label;
use crate::palette::mix;
use crate::plane::empty;
use crate::plane::layout::Layout;
use crate::plane::title;
use crate::restart::{Button, View};
use crate::text::{Face, Fonts};
use crate::wrap;

const NOTE: &str = "Could not reboot. Unplug the TV for a moment, then switch it on again.";
const TEXT_SIZE: i32 = 30;
/// The other button's outline: its width, and its way from the floor to cream.
const OUTLINE: f32 = 2.0;
const OUTLINE_MIX: f32 = 0.4;

/// The button under a point, if any, with the stage where `layout` has it.
pub fn hit(x: f32, y: f32, layout: Layout) -> Option<Button> {
    [Button::Reboot, Button::NotNow]
        .into_iter()
        .zip(empty::buttons(layout))
        .find_map(|(button, rect)| Shape::pill(rect).contains(x, y).then_some(button))
}

pub struct HintArt {
    words: [Label; 2],
    note: Vec<Label>,
    feel: [Feel; 2],
    batch: Batch,
}

impl HintArt {
    pub fn build() -> Self {
        Self {
            words: [Label::new(), Label::new()],
            note: Vec::new(),
            feel: [Feel::new(Instant::now()); 2],
            batch: Batch::default(),
        }
    }

    /// The buttons, grown in by `alpha` from their middles, and the note after a failed call.
    pub fn draw(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        (view, layout): (View, Layout),
        alpha: f32,
        now: Instant,
    ) -> Result<(), String> {
        if alpha <= 0.0 {
            return Ok(());
        }
        for (i, button) in [Button::Reboot, Button::NotNow].into_iter().enumerate() {
            let held = view.held == Some(button);
            self.feel[i].set(now, view.focus == button, held, FOCUS_MS);
        }
        let reboot = if view.pending {
            "Rebooting\u{2026}"
        } else {
            "Reboot now"
        };
        // While the reboot call is out, both buttons are dimmed.
        let dim = if view.pending { 0.5 } else { 1.0 };
        for (i, (rect, word)) in empty::buttons(layout)
            .into_iter()
            .zip([reboot, "Not now"])
            .enumerate()
        {
            let focused = self.feel[i].focused(now);
            let held = self.feel[i].held(now);
            self.batch.clear();
            let shape = Shape::pill(rect).scaled(alpha);
            let light = mix(BRAND_DUSK, FOCUS, dim);
            let drawn = button::draw(&mut self.batch, shape, rest(dim), light, (focused, held));
            renderer.batch(&self.batch);
            let label = &mut self.words[i];
            label.set(
                renderer,
                fonts,
                TEXT_SIZE,
                word,
                button::content(focused, CREAM),
            )?;
            if let Some(t) = &label.texture {
                let scale = drawn.radius / (rect.h / 2.0);
                let (w, h) = (t.width as f32 * scale, t.height as f32 * scale);
                let (mx, my) = drawn.middle();
                let at = Rect {
                    x: (mx - w / 2.0).round(),
                    y: (my - h / 2.0).round(),
                    w,
                    h,
                };
                let ink = mix(BRAND_DUSK, button::content(focused, CREAM), dim);
                renderer.draw(t, at, tint(ink, 1.0));
            }
        }
        if view.failed {
            self.note(renderer, fonts, layout, alpha)?;
        }
        Ok(())
    }

    fn note(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        layout: Layout,
        alpha: f32,
    ) -> Result<(), String> {
        let width = |s: &str| fonts.width(Face::Sans, empty::NOTE_SIZE, s);
        let lines = wrap::wrap_lines(NOTE, title::COLUMN, &width);
        self.note.resize_with(lines.len(), Label::new);
        let ascent = fonts.ascent(Face::Sans, empty::NOTE_SIZE) as f32;
        for (i, (label, line)) in self.note.iter_mut().zip(&lines).enumerate() {
            label.set(renderer, fonts, empty::NOTE_SIZE, line, SAND)?;
            if let Some(t) = &label.texture {
                let baseline = layout.plane() + empty::NOTE_BELOW + i as f32 * empty::NOTE_PITCH;
                let at = Rect {
                    x: layout.x(title::X),
                    y: baseline - ascent,
                    w: t.width as f32,
                    h: t.height as f32,
                };
                renderer.draw(t, at, tint(label.color(), alpha));
            }
        }
        Ok(())
    }
}

/// A button at rest; `dim` takes its colours towards the floor while the reboot call is out.
fn rest(dim: f32) -> Rest {
    Rest {
        fill: BRAND_DUSK,
        outline: mix(BRAND_DUSK, mix(BRAND_DUSK, CREAM, OUTLINE_MIX), dim),
        width: OUTLINE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dimmed_pill_is_at_half_on_the_floor_and_still_opaque() {
        use crate::batch::tests::top;
        let rect = empty::buttons(Layout { dx: 0.0, dy: 0.0 })[0];
        let mut batch = Batch::default();
        let light = mix(BRAND_DUSK, FOCUS, 0.5);
        let shape = button::draw(&mut batch, Shape::pill(rect), rest(0.5), light, (1.0, 0.0));
        let rect = Rect {
            x: shape.a.0 - shape.radius,
            y: shape.a.1 - shape.radius,
            w: shape.b.0 - shape.a.0 + 2.0 * shape.radius,
            h: 2.0 * shape.radius,
        };
        let at = |x: f32, y: f32| top(&batch, (x, y)).unwrap();
        let opaque = |[r, g, b]: [u8; 3]| [r, g, b, 255];
        let half = opaque(mix(BRAND_DUSK, CREAM, 0.5));
        assert_eq!(at(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0), half);
        // The gap between fill and ring is the floor itself, the ring is dimmed with the fill.
        assert_eq!(top(&batch, (rect.x + rect.w / 2.0, rect.y - 2.0)), None);
        assert_eq!(at(rect.x + rect.w / 2.0, rect.y - 6.0), half);
    }

    #[test]
    fn a_button_is_hit_where_it_stands_at_any_drift_and_the_gap_is_not() {
        for (dx, dy) in [(0.0, 0.0), (32.0, 12.0), (-32.0, -12.0)] {
            let layout = Layout { dx, dy };
            let [a, b] = empty::buttons(layout);
            let middle = |r: Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
            let (ax, ay) = middle(a);
            let (bx, by) = middle(b);
            assert_eq!(hit(ax, ay, layout), Some(Button::Reboot));
            assert_eq!(hit(bx, by, layout), Some(Button::NotNow));
            assert_eq!(hit((a.x + a.w + b.x) / 2.0, ay, layout), None, "the gap");
            assert_eq!(hit(ax, a.y - 1.0, layout), None, "above");
        }
    }
}
