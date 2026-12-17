//! Draws the restart hint's two buttons and the failure note on the stage (`plane` draws the title,
//! the body and the key hints). Fixed brand colours: there is no track.

use std::time::Instant;

use crate::batch::Batch;
use crate::button::{button_scale, Feel, FOCUS_MS};
use crate::colours::{BRAND_DUSK, CREAM, INK, SAND};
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
/// The focused button grows by this share, and its ring lies this far outside, this wide.
const FOCUS_GROW: f32 = 0.04;
const RING_GAP: f32 = 8.0;
const RING: f32 = 4.0;
/// The other button's outline: its width, and its way from the floor to cream.
const OUTLINE: f32 = 2.0;
const OUTLINE_MIX: f32 = 0.4;

/// The button under a point, if any, with the stage where `layout` has it.
pub fn hit(x: f32, y: f32, layout: Layout) -> Option<Button> {
    [Button::Reboot, Button::NotNow]
        .into_iter()
        .zip(empty::buttons(layout))
        .find_map(|(button, rect)| rect.contains(x, y).then_some(button))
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

    /// The buttons (and the note after a failed call) at `alpha`.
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
            let scale = button_scale(focused, self.feel[i].held(now), FOCUS_GROW);
            let rect = rect.scaled(scale);
            self.batch.clear();
            pill(&mut self.batch, rect, focused, alpha, dim);
            renderer.batch(&self.batch);
            let label = &mut self.words[i];
            label.set(renderer, fonts, TEXT_SIZE, word, mix(CREAM, INK, focused))?;
            if let Some(t) = &label.texture {
                let (w, h) = (t.width as f32, t.height as f32);
                let at = Rect {
                    x: (rect.x + (rect.w - w) / 2.0).round(),
                    y: (rect.y + (rect.h - h) / 2.0).round(),
                    w,
                    h,
                };
                renderer.draw(t, at, tint(label.color(), alpha * dim));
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

/// A button's pill: filled and ringed by as much as it has the focus, else outlined. `dim` takes
/// its colours towards the floor: its capsules lie on each other, so their alphas would add up.
fn pill(batch: &mut Batch, rect: Rect, focused: f32, alpha: f32, dim: f32) {
    let r = rect.h / 2.0;
    let y = rect.y + r;
    let ends = ((rect.x + r, y), (rect.x + rect.w - r, y));
    let mut capsule = |radius: f32, colour: [u8; 3]| {
        let colour = mix(BRAND_DUSK, colour, dim);
        batch.capsule(ends.0, ends.1, radius, 0.0, tint(colour, alpha));
    };
    let fill = mix(BRAND_DUSK, CREAM, focused);
    if focused > 0.0 {
        capsule(r + RING_GAP, mix(BRAND_DUSK, CREAM, focused));
        capsule(r + RING_GAP - RING, BRAND_DUSK);
    }
    capsule(r, mix(mix(BRAND_DUSK, CREAM, OUTLINE_MIX), fill, focused));
    capsule(r - OUTLINE, fill);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dimmed_pill_is_at_half_on_the_floor_and_still_opaque() {
        use crate::batch::tests::top;
        let rect = empty::buttons(Layout { dx: 0.0, dy: 0.0 })[0];
        let mut batch = Batch::default();
        pill(&mut batch, rect, 1.0, 1.0, 0.5);
        let at = |x: f32, y: f32| top(&batch, (x, y)).unwrap();
        let opaque = |[r, g, b]: [u8; 3]| [r, g, b, 255];
        let half = opaque(mix(BRAND_DUSK, CREAM, 0.5));
        assert_eq!(at(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0), half);
        // The gap between fill and ring stays the floor, the ring is dimmed with the fill.
        assert_eq!(at(rect.x + rect.w / 2.0, rect.y - 2.0), opaque(BRAND_DUSK));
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
