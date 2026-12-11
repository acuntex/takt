//! The server's colours turned into colours the screen can use, as `pal()` in the mockup does.
//!
//! A missing colour falls back to another field and then to Takt's own; every colour is moved just
//! far enough that text and shapes stay readable on the dark background.

use crate::status::Colors;

type Rgb = [u8; 3];

const BRAND_BG: Rgb = [37, 16, 58];
const BRAND_ACC: Rgb = [184, 53, 192];
const BRAND_PRI: Rgb = [65, 95, 206];
const BRAND_TEXT: Rgb = [253, 240, 185];
const BRAND_LIGHT: Rgb = [253, 240, 185];
const BRAND_ON_LIGHT: Rgb = [23, 22, 28];
const BLACK: Rgb = [0, 0, 0];
const WHITE: Rgb = [255, 255, 255];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// The dark ground: tint over the room, dock, sleeve.
    pub bg: Rgb,
    /// What lives in the beat: progress, ring, state glyph.
    pub acc: Rgb,
    pub pri: Rgb,
    /// Title and artist.
    pub text: Rgb,
    /// Light surfaces.
    pub lt: Rgb,
    pub onlt: Rgb,
    /// The accent darkened enough for light surfaces.
    pub acc_light: Rgb,
}

impl Palette {
    pub fn resolve(colors: Option<&Colors>) -> Self {
        let c = colors.copied().unwrap_or_default();
        let bg = until(
            c.background_dark
                .or_else(|| c.primary.map(|p| mix(p, BLACK, 0.7)))
                .unwrap_or(BRAND_BG),
            BLACK,
            |x| luminance(x) <= 0.035,
            0.18,
        );
        let accent = c.accent.or(c.primary).unwrap_or(BRAND_ACC);
        let acc = until(accent, WHITE, |x| contrast(x, bg) >= 3.0, 0.2);
        let pri = until(
            c.primary.or(c.accent).unwrap_or(BRAND_PRI),
            WHITE,
            |x| contrast(x, bg) >= 2.0,
            0.2,
        );
        let text = c
            .on_dark
            .filter(|&x| contrast(x, bg) >= 7.0)
            .unwrap_or(BRAND_TEXT);
        let lt = until(
            c.background_light.unwrap_or(BRAND_LIGHT),
            WHITE,
            |x| luminance(x) >= 0.6,
            0.25,
        );
        let onlt = c
            .on_light
            .filter(|&x| contrast(x, lt) >= 7.0)
            .unwrap_or(BRAND_ON_LIGHT);
        let acc_light = until(accent, BLACK, |x| contrast(x, lt) >= 3.0, 0.15);
        Self {
            bg,
            acc,
            pri,
            text,
            lt,
            onlt,
            acc_light,
        }
    }
}

pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let channel =
        |i: usize| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round() as u8;
    [channel(0), channel(1), channel(2)]
}

/// Moves `color` toward `target` in steps until `ok`, at most 14 times.
fn until(mut color: Rgb, target: Rgb, ok: impl Fn(Rgb) -> bool, step: f32) -> Rgb {
    for _ in 0..14 {
        if ok(color) {
            break;
        }
        color = mix(color, target, step);
    }
    color
}

/// WCAG relative luminance.
pub fn luminance(c: Rgb) -> f32 {
    let linear = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(c[0]) + 0.7152 * linear(c[1]) + 0.0722 * linear(c[2])
}

pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colors(
        bd: Option<[u8; 3]>,
        p: Option<[u8; 3]>,
        a: Option<[u8; 3]>,
        od: Option<[u8; 3]>,
    ) -> Colors {
        Colors {
            background_dark: bd,
            primary: p,
            accent: a,
            on_dark: od,
            ..Colors::default()
        }
    }

    #[test]
    fn all_null_colours_give_the_brand_palette() {
        let brand = Palette::resolve(None);
        assert_eq!(brand, Palette::resolve(Some(&Colors::default())));
        assert_eq!(brand.bg, [37, 16, 58]);
        assert_eq!(brand.text, [253, 240, 185]);
        assert_eq!(brand.onlt, [23, 22, 28]);
    }

    #[test]
    fn bg_is_dark_and_acc_is_visible_on_it() {
        let palettes = [
            colors(
                Some([58, 16, 48]),
                Some([194, 54, 122]),
                Some([255, 122, 89]),
                None,
            ),
            colors(
                Some([200, 200, 200]),
                Some([240, 240, 100]),
                Some([20, 20, 20]),
                None,
            ),
            colors(None, Some([127, 183, 214]), None, None),
            colors(None, None, Some([255, 255, 255]), None),
        ];
        for c in palettes {
            let p = Palette::resolve(Some(&c));
            assert!(luminance(p.bg) <= 0.035 + 1e-3, "{c:?}");
            assert!(contrast(p.acc, p.bg) >= 3.0, "{c:?}");
            assert!(contrast(p.pri, p.bg) >= 2.0, "{c:?}");
            assert!(luminance(p.lt) >= 0.6, "{c:?}");
        }
    }

    #[test]
    fn a_missing_background_is_derived_from_primary() {
        let p = Palette::resolve(Some(&colors(None, Some([100, 100, 100]), None, None)));
        assert_eq!(p.bg, [30, 30, 30]);
    }

    #[test]
    fn on_dark_below_seven_to_one_is_replaced() {
        let dim = colors(Some([30, 10, 40]), None, None, Some([40, 40, 40]));
        assert_eq!(Palette::resolve(Some(&dim)).text, [253, 240, 185]);
        let bright = colors(Some([30, 10, 40]), None, None, Some([255, 255, 255]));
        assert_eq!(Palette::resolve(Some(&bright)).text, [255, 255, 255]);
    }
}
