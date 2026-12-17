//! Draws the TV volume chip: top right, a speaker, the level and a bar, or the speaker crossed out
//! and "Muted". A cream pill with ink, read-only; it slides down from above the screen.

use crate::batch::Batch;
use crate::colours::{CREAM, INK};
use crate::draw::{tint, Rect, Renderer};
use crate::label::Label;
use crate::palette::mix;
use crate::text::Fonts;

const RIGHT: f32 = 1824.0;
const TOP: f32 = 54.0;
const HEIGHT: f32 = 64.0;
/// How far above its place the chip starts: off the screen.
const SLIDE: f32 = 130.0;
const PAD: f32 = 26.0;
const GAP: f32 = 14.0;
/// The speaker's room, and how much further "Muted" stands than a level.
const ICON: f32 = 34.0;
const MUTED_SHIFT: f32 = 8.0;
const BAR_W: f32 = 150.0;
/// The level's slot is as wide as "100" so the chip does not jump between 9 and 10 and 100.
const DIGITS_W: f32 = 66.0;
const BAR_H: f32 = 6.0;
/// The bar's track: cream this far to black.
const TRACK: f32 = 0.18;
const TEXT_SIZE: i32 = 30;
/// The cross's stroke, half its width.
const CROSS: f32 = 2.0;

/// The pill for "Muted" `word_w` wide, or for a level in its fixed slot: its right edge at 1824 in
/// both forms, `amount` (0 hidden, 1 shown) sliding it down from above the screen.
pub fn chip(muted: bool, word_w: f32, amount: f32) -> Rect {
    let middle = if muted {
        MUTED_SHIFT + word_w
    } else {
        DIGITS_W + GAP + BAR_W
    };
    let w = PAD + ICON + GAP + middle + PAD;
    Rect {
        x: RIGHT - w,
        y: TOP - SLIDE * (1.0 - amount.clamp(0.0, 1.0)),
        w,
        h: HEIGHT,
    }
}

pub struct VolumeArt {
    word: Label,
    batch: Batch,
}

impl VolumeArt {
    pub fn build() -> Self {
        Self {
            word: Label::new(),
            batch: Batch::default(),
        }
    }

    /// Draws the chip with the level and mute state to show, `amount` in.
    pub fn draw(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        (level, muted): (u8, bool),
        amount: f32,
    ) -> Result<(), String> {
        if amount <= 0.0 {
            return Ok(());
        }
        let text = if muted {
            "Muted".to_owned()
        } else {
            level.to_string()
        };
        self.word.set(renderer, fonts, TEXT_SIZE, &text, INK)?;
        let word_w = self.word.texture.as_ref().map_or(0.0, |t| t.width as f32);
        let rect = chip(muted, word_w, amount);
        let (cx, cy) = (rect.x + PAD, rect.y + HEIGHT / 2.0);
        let ink = tint(INK, 1.0);
        let b = &mut self.batch;
        b.clear();
        let r = HEIGHT / 2.0;
        b.capsule(
            (rect.x + r, cy),
            (rect.x + rect.w - r, cy),
            r,
            0.0,
            tint(CREAM, 1.0),
        );
        let at = |x0: f32, y0: f32, x1: f32, y1: f32| Rect {
            x: cx + x0,
            y: cy + y0,
            w: x1 - x0,
            h: y1 - y0,
        };
        b.rect(at(0.0, -7.0, 10.0, 7.0), 0.0, ink);
        let cone = [(8.0, -7.0), (22.0, -16.0), (22.0, 16.0), (8.0, 7.0)];
        b.polygon(&cone.map(|(x, y)| (cx + x, cy + y)), 0.0, ink);
        if muted {
            let cross = |a: (f32, f32), z: (f32, f32)| ((cx + a.0, cy + a.1), (cx + z.0, cy + z.1));
            for (a, z) in [
                cross((27.0, -9.0), (41.0, 9.0)),
                cross((41.0, -9.0), (27.0, 9.0)),
            ] {
                b.capsule(a, z, CROSS, 0.0, ink);
            }
        } else {
            b.rect(at(27.0, -5.0, 31.0, 5.0), 0.0, ink);
            let bar = Rect {
                x: cx + ICON + GAP + DIGITS_W + GAP,
                y: cy - BAR_H / 2.0,
                w: BAR_W,
                h: BAR_H,
            };
            b.rect(bar, 0.0, tint(mix(CREAM, [0, 0, 0], TRACK), 1.0));
            let fill = BAR_W * f32::from(level.min(100)) / 100.0;
            b.rect(Rect { w: fill, ..bar }, 0.0, ink);
        }
        renderer.batch(b);
        if let Some(t) = &self.word.texture {
            let (w, h) = (t.width as f32, t.height as f32);
            // "Muted" a little further from the speaker; a level at the right of its slot.
            let x = cx + ICON + GAP + if muted { MUTED_SHIFT } else { DIGITS_W - w };
            let place = Rect {
                x,
                y: (cy - h / 2.0).round(),
                w,
                h,
            };
            renderer.draw(t, place, tint(self.word.color(), 1.0));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_forms_end_at_the_same_right_edge_and_sit_at_the_top() {
        for muted in [false, true] {
            let r = chip(muted, 40.0, 1.0);
            assert!((r.x + r.w - RIGHT).abs() < 0.01);
            assert_eq!((r.y, r.h), (TOP, HEIGHT));
        }
        assert!(chip(true, 40.0, 1.0).w < chip(false, 40.0, 1.0).w);
        assert_eq!(chip(true, 60.0, 1.0).w - chip(true, 40.0, 1.0).w, 20.0);
    }

    #[test]
    fn muted_has_the_same_room_on_both_sides() {
        let (word_w, r) = (90.0, chip(true, 90.0, 1.0));
        let left = ICON + GAP + MUTED_SHIFT;
        let right = r.w - PAD - left - word_w;
        assert_eq!(
            right, PAD,
            "as far from the right edge as the speaker from the left"
        );
    }

    #[test]
    fn a_level_keeps_its_width_from_9_to_100() {
        let (nine, hundred) = (chip(false, 18.0, 1.0), chip(false, 60.0, 1.0));
        assert_eq!((nine.x, nine.w), (hundred.x, hundred.w));
    }

    #[test]
    fn the_chip_slides_from_above_the_screen() {
        let hidden = chip(false, 40.0, 0.0);
        assert_eq!(hidden.y, TOP - 130.0, "130 px higher");
        assert!(hidden.y + hidden.h <= 0.0, "above the screen");
        let half = chip(false, 40.0, 0.5);
        assert!(half.y > hidden.y && half.y < TOP);
    }
}
