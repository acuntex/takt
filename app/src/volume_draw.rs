//! Draws the TV volume chip: top right, a speaker, the level and a bar, or the mute icon and
//! "Muted". Light pill with dark text, read-only; it never takes input.

use crate::draw::{Rect, Renderer, Texture};
use crate::label::Label;
use crate::palette::Palette;
use crate::shapes::{self, Icon};
use crate::text::Fonts;

const RIGHT: f32 = 1824.0;
const TOP: f32 = 54.0;
const HEIGHT: f32 = 64.0;
const PAD: f32 = 26.0;
const GAP: f32 = 14.0;
const ICON: f32 = 34.0;
/// The level's slot is as wide as "100" so the chip does not jump between 9 and 10 and 100.
const DIGITS_W: f32 = 66.0;
const BAR_W: f32 = 150.0;
const BAR_H: f32 = 6.0;
/// "Muted" in the same size.
const MUTED_W: f32 = 104.0;

const LEVEL_W: f32 = PAD + ICON + GAP + DIGITS_W + GAP + BAR_W + PAD;
const MUTED_CHIP_W: f32 = PAD + ICON + GAP + MUTED_W + PAD;

/// The pill's rectangle: its right edge sits at 1824 in both forms.
pub fn chip(muted: bool) -> Rect {
    let w = if muted { MUTED_CHIP_W } else { LEVEL_W };
    Rect {
        x: RIGHT - w,
        y: TOP,
        w,
        h: HEIGHT,
    }
}

pub struct VolumeArt {
    level_pill: Texture,
    muted_pill: Texture,
    bar: Texture,
    speaker: Texture,
    speaker_muted: Texture,
    digits: Label,
    word: Label,
}

impl VolumeArt {
    pub fn build(renderer: &Renderer) -> Self {
        let up = |image| renderer.upload(&image);
        Self {
            level_pill: up(shapes::rounded(LEVEL_W as u32, HEIGHT as u32, HEIGHT / 2.0)),
            muted_pill: up(shapes::rounded(
                MUTED_CHIP_W as u32,
                HEIGHT as u32,
                HEIGHT / 2.0,
            )),
            bar: up(shapes::rounded(BAR_W as u32, BAR_H as u32, BAR_H / 2.0)),
            speaker: up(shapes::icon(Icon::Speaker, ICON as u32)),
            speaker_muted: up(shapes::icon(Icon::SpeakerMuted, ICON as u32)),
            digits: Label::new(),
            word: Label::new(),
        }
    }

    /// Draws the chip at `amount` (0 hidden, 1 shown): the level and mute state to show.
    pub fn draw(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        (level, muted): (u8, bool),
        amount: f32,
        palette: &Palette,
    ) -> Result<(), String> {
        if amount <= 0.0 {
            return Ok(());
        }
        let tint = |[r, g, b]: [u8; 3], a: f32| {
            [
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                a * amount,
            ]
        };
        let rect = chip(muted);
        renderer.draw(
            if muted {
                &self.muted_pill
            } else {
                &self.level_pill
            },
            rect,
            tint(palette.lt, 1.0),
        );
        let ink = palette.onlt;
        let icon_at = Rect {
            x: rect.x + PAD,
            y: rect.y + (HEIGHT - ICON) / 2.0,
            w: ICON,
            h: ICON,
        };
        renderer.draw(
            if muted {
                &self.speaker_muted
            } else {
                &self.speaker
            },
            icon_at,
            tint(ink, 1.0),
        );
        let text_x = rect.x + PAD + ICON + GAP;
        let (label, text) = if muted {
            (&mut self.word, "Muted".to_owned())
        } else {
            (&mut self.digits, level.to_string())
        };
        label.set(renderer, fonts, 30, &text, ink)?;
        if let Some(t) = &label.texture {
            let (w, h) = (t.width as f32, t.height as f32);
            // Digits are right-aligned in their slot so the units line up as the level changes.
            let x = if muted { text_x } else { text_x + DIGITS_W - w };
            renderer.draw(
                t,
                Rect {
                    x,
                    y: rect.y + (HEIGHT - h) / 2.0,
                    w,
                    h,
                },
                tint([255, 255, 255], 1.0),
            );
        }
        if !muted {
            let bar = Rect {
                x: text_x + DIGITS_W + GAP,
                y: rect.y + (HEIGHT - BAR_H) / 2.0,
                w: BAR_W,
                h: BAR_H,
            };
            renderer.draw(&self.bar, bar, tint([0, 0, 0], 0.18));
            let fill = Rect {
                w: BAR_W * f32::from(level.min(100)) / 100.0,
                ..bar
            };
            if fill.w >= BAR_H {
                renderer.draw(&self.bar, fill, tint(ink, 1.0));
            }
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
            let r = chip(muted);
            assert!((r.x + r.w - 1824.0).abs() < 0.01);
            assert_eq!((r.y, r.h), (54.0, 64.0));
        }
        assert!(chip(true).w < chip(false).w);
    }
}
