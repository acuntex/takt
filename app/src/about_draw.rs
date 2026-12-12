//! Draws the About card: the Taktfigur, the wordmark, the credits and the Close button.
//!
//! A light card over the Settings panel (spec section 5, About). Everything is a tinted shape or a
//! text texture, so only opacity, offset and scale animate.

use crate::draw::{Rect, Renderer, Texture};
use crate::label::Label;
use crate::palette::Palette;
use crate::settings::Row;
use crate::shapes;
use crate::text::{Face, Fonts};

pub const CARD: Rect = Rect {
    x: 340.0,
    y: 60.0,
    w: 1240.0,
    h: 960.0,
};
/// The drawn figure fills 85.6 % of its square, so this square gives a figure 125 px high.
const SYMBOL: f32 = 146.0;
const CLOSE_W: f32 = 260.0;
const CLOSE_H: f32 = 72.0;
/// Where each block starts, from the card's top (the spec's gaps, with the card's padding).
const SYMBOL_Y: f32 = 66.0;
const TITLE_Y: f32 = 214.0;
const TAGLINE_Y: f32 = 393.0;
const BUILT_Y: f32 = 447.0;
const SHIPS_Y: f32 = 491.0;
const RULE_Y: f32 = 545.0;
const SLOGAN_Y: f32 = 561.0;
const CREDITS_Y: f32 = 675.0;
const CREDIT_STEP: f32 = 34.0;
const CLOSE_Y: f32 = 827.0;

/// The Close button, the card's only control.
pub fn close_button() -> Rect {
    Rect {
        x: CARD.x + (CARD.w - CLOSE_W) / 2.0,
        y: CARD.y + CLOSE_Y,
        w: CLOSE_W,
        h: CLOSE_H,
    }
}

/// The control under a point: only Close takes the pointer.
pub fn hit(x: f32, y: f32) -> Option<Row> {
    let r = close_button();
    (x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h).then_some(Row::Close)
}

pub struct AboutArt {
    card: Texture,
    close: Texture,
    symbol: Texture,
    dot: Texture,
    title: Label,
    tagline: Label,
    built: Label,
    ships: Label,
    slogan: Label,
    credits: [Label; 3],
    close_ink: Label,
}

impl AboutArt {
    pub fn build(renderer: &Renderer) -> Self {
        let up = |image| renderer.upload(&image);
        Self {
            card: up(shapes::rounded(CARD.w as u32, CARD.h as u32, 44.0)),
            close: up(shapes::rounded(CLOSE_W as u32, CLOSE_H as u32, 36.0)),
            symbol: up(shapes::symbol(SYMBOL as u32)),
            dot: up(shapes::disc(19 * SYMBOL as u32 / 100)),
            title: Label::new(),
            tagline: Label::new(),
            built: Label::new(),
            ships: Label::new(),
            slogan: Label::new(),
            credits: [Label::new(), Label::new(), Label::new()],
            close_ink: Label::new(),
        }
    }

    /// Draws the card at `amount` (0 gone, 1 there): it rises 50 px from scale 0.95 and fades in
    /// over the first 70 % of the way.
    pub fn draw(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        amount: f32,
        palette: &Palette,
        version: &str,
        pressed: bool,
    ) -> Result<(), String> {
        if amount <= 0.0 {
            return Ok(());
        }
        let alpha = (amount / 0.7).min(1.0);
        let scale = 0.95 + 0.05 * amount;
        let rise = 50.0 * (1.0 - amount);
        let (ox, oy) = (CARD.x + CARD.w / 2.0, CARD.y + CARD.h / 2.0);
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
        let (lt, ink, acc) = (palette.lt, palette.onlt, palette.acc_light);
        renderer.draw(&self.card, place(CARD), tint(lt, 1.0));

        let (cx, top) = (CARD.x + CARD.w / 2.0, CARD.y);
        let symbol = Rect {
            x: cx - SYMBOL / 2.0,
            y: top + SYMBOL_Y,
            w: SYMBOL,
            h: SYMBOL,
        };
        renderer.draw(&self.symbol, place(symbol), tint(ink, 1.0));
        renderer.draw(
            &self.dot,
            place(Rect {
                x: symbol.x + symbol.w * 0.405,
                y: symbol.y + symbol.h * 0.725,
                w: symbol.w * 0.19,
                h: symbol.h * 0.19,
            }),
            tint(acc, 1.0),
        );

        self.title
            .set_face(renderer, fonts, Face::Display, 120, "TAKT", ink)?;
        self.tagline.set(
            renderer,
            fonts,
            34,
            "A Music Assistant client for LG webOS",
            ink,
        )?;
        self.built
            .set(renderer, fonts, 30, "Built 1\u{2013}18 November 2026", ink)?;
        self.ships
            .set(renderer, fonts, 30, "GTA VI ships 19 November 2026", ink)?;
        self.slogan.set_face(
            renderer,
            fonts,
            Face::Display,
            78,
            "WE GOT TAKT BEFORE GTA 6",
            ink,
        )?;
        let credits = [
            "Protocol: syncspin (MIT OR Apache-2.0)".to_owned(),
            "Music and artwork: Music Assistant".to_owned(),
            format!("No game assets, fonts or screenshots were used. \u{b7} Takt {version}"),
        ];
        for (label, text) in self.credits.iter_mut().zip(&credits) {
            label.set(renderer, fonts, 24, text, ink)?;
        }
        self.close_ink.set(renderer, fonts, 30, "Close", lt)?;

        let centred = |renderer: &Renderer, label: &Label, y: f32, a: f32| {
            if let Some(t) = &label.texture {
                let r = place(Rect {
                    x: cx - t.width as f32 / 2.0,
                    y: top + y,
                    w: t.width as f32,
                    h: t.height as f32,
                });
                renderer.draw(t, r, tint(ink, a));
            }
        };
        centred(renderer, &self.title, TITLE_Y, 1.0);
        centred(renderer, &self.tagline, TAGLINE_Y, 1.0);
        centred(renderer, &self.built, BUILT_Y, 0.85);
        centred(renderer, &self.ships, SHIPS_Y, 0.85);
        renderer.fill(
            place(Rect {
                x: cx - 70.0,
                y: top + RULE_Y,
                w: 140.0,
                h: 6.0,
            }),
            tint(acc, 1.0),
        );
        centred(renderer, &self.slogan, SLOGAN_Y, 1.0);
        for (i, label) in self.credits.iter().enumerate() {
            centred(renderer, label, CREDITS_Y + CREDIT_STEP * i as f32, 0.72);
        }

        // Close is always focused: filled in the ink colour, a little larger, a press shrinks it.
        let button = close_button();
        let grow = if pressed { 1.0 } else { 1.05 };
        let r = place(button);
        let grown = Rect {
            x: r.x - r.w * (grow - 1.0) / 2.0,
            y: r.y - r.h * (grow - 1.0) / 2.0,
            w: r.w * grow,
            h: r.h * grow,
        };
        renderer.draw(&self.close, grown, tint(ink, 1.0));
        if let Some(t) = &self.close_ink.texture {
            let (w, h) = (
                t.width as f32 * scale * grow,
                t.height as f32 * scale * grow,
            );
            renderer.draw(
                t,
                Rect {
                    x: grown.x + (grown.w - w) / 2.0,
                    y: grown.y + (grown.h - h) / 2.0,
                    w,
                    h,
                },
                tint([255, 255, 255], 1.0),
            );
        }
        Ok(())
    }
}

const _: () = assert!(CREDITS_Y + CREDIT_STEP * 2.0 + 30.0 < CLOSE_Y);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_close_button_takes_the_pointer_and_it_sits_inside_the_card() {
        let r = close_button();
        assert!(r.x >= CARD.x && r.x + r.w <= CARD.x + CARD.w);
        assert!(r.y + r.h <= CARD.y + CARD.h, "inside the card");
        assert_eq!(hit(r.x + r.w / 2.0, r.y + r.h / 2.0), Some(Row::Close));
        assert_eq!(hit(r.x - 1.0, r.y + 5.0), None);
        assert_eq!(hit(r.x + 5.0, r.y + r.h), None);
        assert_eq!(hit(5.0, 5.0), None);
    }

    #[test]
    fn the_blocks_run_top_to_bottom_without_touching() {
        let ys = [
            SYMBOL_Y, TITLE_Y, TAGLINE_Y, BUILT_Y, SHIPS_Y, RULE_Y, SLOGAN_Y, CREDITS_Y, CLOSE_Y,
        ];
        assert!(ys.windows(2).all(|w| w[0] <= w[1]), "{ys:?}");
    }
}
