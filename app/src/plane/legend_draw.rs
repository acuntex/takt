//! Draws a row of key hints: an outlined cap with its key, and the word beside it. Used under the
//! empty screens, on the playing screen and beside the open controls.

use super::controls;
use super::legend::{self, Cap, Item};
use crate::batch::Batch;
use crate::draw::{tint, Rect, Renderer};
use crate::label::Label;
use crate::text::{Face, Fonts};

/// The pictures of the words, kept from frame to frame.
pub struct Legends {
    keys: Vec<(Label, Label)>,
    batch: Batch,
}

impl Legends {
    pub fn new() -> Self {
        Self {
            keys: Vec::new(),
            batch: Batch::default(),
        }
    }

    /// `items` in `colour`, starting at `edge` (ending there when `right`), `dy` below the row.
    pub fn draw(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        items: &[Item],
        (edge, right): (f32, bool),
        colour: [u8; 3],
        dy: f32,
    ) -> Result<(), String> {
        self.keys
            .resize_with(items.len(), || (Label::new(), Label::new()));
        let width = |label: &Label| label.texture.as_ref().map_or(0.0, |t| t.width as f32);
        let mut widths = Vec::with_capacity(items.len());
        for (item, (cap, word)) in items.iter().zip(&mut self.keys) {
            let set = |label: &mut Label, size, text| {
                label.set_tracked(
                    renderer,
                    fonts,
                    Face::Sans,
                    size,
                    legend::TRACK,
                    text,
                    colour,
                )
            };
            if let Some(text) = item.cap.word() {
                set(cap, legend::CAP_SIZE, text)?;
            }
            set(word, legend::WORD_SIZE, item.word)?;
            let cap_word = item.cap.word().map_or(0.0, |_| width(cap));
            widths.push((item.cap.width(cap_word), width(word)));
        }
        let y = legend::Y + dy;
        self.batch.clear();
        let places = legend::place(&widths, edge, right);
        for (item, (&(cap_w, _), &(cap_x, _))) in items.iter().zip(widths.iter().zip(&places)) {
            key(&mut self.batch, item.cap, (cap_x, cap_w, y), colour);
        }
        renderer.batch(&self.batch);
        for ((item, (cap, word)), (&(cap_w, _), &(cap_x, word_x))) in
            items.iter().zip(&self.keys).zip(widths.iter().zip(&places))
        {
            if item.cap.word().is_some() {
                centred(renderer, cap, (cap_x + (cap_w - width(cap)) / 2.0, y));
            }
            centred(renderer, word, (word_x, y));
        }
        Ok(())
    }
}

/// A label on the line `y`, from `x`.
fn centred(renderer: &Renderer, label: &Label, (x, y): (f32, f32)) {
    if let Some(t) = &label.texture {
        let (w, h) = (t.width as f32, t.height as f32);
        let y = (y - h / 2.0).round();
        renderer.draw(t, Rect { x, y, w, h }, tint(label.color(), 1.0));
    }
}

/// A key cap: its outline, and its arrows.
fn key(batch: &mut Batch, cap: Cap, (x, w, y): (f32, f32, f32), colour: [u8; 3]) {
    let r = legend::HEIGHT / 2.0;
    let ink = tint(colour, 1.0);
    batch.ring((x + r, y), (x + w - r, y), r, legend::OUTLINE, ink);
    for (i, &arrow) in cap.arrows().iter().enumerate() {
        let centre = (x + legend::ARROW_X + i as f32 * legend::ARROW_PITCH, y);
        for part in controls::glyph(arrow, centre, legend::ARROW) {
            batch.polygon(&part, 0.0, ink);
        }
    }
}
