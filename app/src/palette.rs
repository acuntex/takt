//! The server's colours turned into colours the screen can use, as `pal()` in the mockup does.
//!
//! A missing colour falls back to another field and then to Takt's own; every colour is moved just
//! far enough that text and shapes stay readable on the dark background.

use crate::colours::{BRAND_BG, BRAND_PRI, CREAM, INK, NEON};
use crate::status::Colors;

type Rgb = [u8; 3];

const BLACK: Rgb = [0, 0, 0];
const WHITE: Rgb = [255, 255, 255];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// The dark ground: tint over the dock and the sleeve.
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
        let accent = c.accent.or(c.primary).unwrap_or(NEON);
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
            .unwrap_or(CREAM);
        let lt = until(
            c.background_light.unwrap_or(CREAM),
            WHITE,
            |x| luminance(x) >= 0.6,
            0.25,
        );
        let onlt = c
            .on_light
            .filter(|&x| contrast(x, lt) >= 7.0)
            .unwrap_or(INK);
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

/// Brightness on the encoded 8-bit values, 0..255: what the Plane screen's colour table counts in.
/// Not the linear [`luminance`].
pub fn luma(c: Rgb) -> f32 {
    0.2126 * f32::from(c[0]) + 0.7152 * f32::from(c[1]) + 0.0722 * f32::from(c[2])
}

/// Colourfulness: the largest channel minus the smallest.
pub fn spread(c: Rgb) -> f32 {
    f32::from(c.iter().max().unwrap_or(&0) - c.iter().min().unwrap_or(&0))
}

/// HLS hue in degrees; 0 for grey.
pub fn hue(c: Rgb) -> f32 {
    let [r, g, b] = c.map(f32::from);
    let max = r.max(g).max(b);
    let d = spread(c);
    if d == 0.0 {
        return 0.0;
    }
    let sixth = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    sixth * 60.0
}

/// The angle between two hues the short way round, 0..180.
pub fn hue_gap(a: Rgb, b: Rgb) -> f32 {
    let d = (hue(a) - hue(b)).abs();
    d.min(360.0 - d)
}

/// The same hue at brightness `y`. A channel that would pass 255 pulls all channels towards `y`, so
/// saturation drops only as far as needed.
pub fn set_luma(c: Rgb, y: f32) -> Rgb {
    let k = y / luma(c).max(1.0);
    let mut out = c.map(|v| f32::from(v) * k);
    let max = out[0].max(out[1]).max(out[2]);
    if max > 255.0 {
        let t = (max - 255.0) / (max - y);
        out = out.map(|v| v + (y - v) * t);
    }
    out.map(byte)
}

/// Hue and brightness kept, the spread brought into `lo * Y ..= hi * Y`. Grey stays grey.
pub fn clamp_spread(c: Rgb, lo: f32, hi: f32) -> Rgb {
    let (y, d) = (luma(c), spread(c));
    let wanted = d.clamp(lo * y, hi * y);
    if d == 0.0 || wanted == d {
        return c;
    }
    c.map(|v| byte(y + (f32::from(v) - y) * wanted / d))
}

/// Every channel times `k`.
pub fn scale(c: Rgb, k: f32) -> Rgb {
    c.map(|v| byte(f32::from(v) * k))
}

fn byte(v: f32) -> u8 {
    v.clamp(0.0, 255.0).round() as u8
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

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.001
    }

    #[test]
    fn luminance_follows_the_wcag_formula() {
        assert!(near(luminance(WHITE), 1.0));
        assert!(near(luminance(BLACK), 0.0));
        assert!(near(luminance([255, 0, 0]), 0.2126));
        assert!(near(luminance([0, 255, 0]), 0.7152));
        assert!(near(luminance([0, 0, 255]), 0.0722));
        assert!(near(luminance([128, 128, 128]), 0.2159));
        // Below the knee of the transfer curve the value is linear: 5 / 255 / 12.92.
        assert!(near(luminance([5, 5, 5]), 0.00152));
    }

    #[test]
    fn contrast_is_the_wcag_ratio_in_either_order() {
        assert!((contrast(WHITE, BLACK) - 21.0).abs() < 0.01);
        assert!((contrast(BLACK, WHITE) - 21.0).abs() < 0.01);
        assert!((contrast([128, 128, 128], WHITE) - 3.95).abs() < 0.01);
        assert!((contrast(WHITE, WHITE) - 1.0).abs() < 0.001);
    }

    #[test]
    fn colours_that_already_read_well_are_left_alone_and_dim_ones_are_moved() {
        let bg = [20, 10, 30];
        // Bright accent and primary: no step needed.
        let bright = Palette::resolve(Some(&Colors {
            background_dark: Some(bg),
            accent: Some([255, 200, 0]),
            primary: Some([200, 220, 255]),
            ..Colors::default()
        }));
        assert_eq!(bright.acc, [255, 200, 0]);
        assert_eq!(bright.pri, [200, 220, 255]);
        // Dim ones: moved toward white until they read.
        let dim = Palette::resolve(Some(&Colors {
            background_dark: Some(bg),
            accent: Some([60, 40, 80]),
            primary: Some([50, 40, 70]),
            ..Colors::default()
        }));
        assert_ne!(dim.acc, [60, 40, 80]);
        assert_ne!(dim.pri, [50, 40, 70]);
        assert!(contrast(dim.acc, dim.bg) >= 3.0 && contrast(dim.pri, dim.bg) >= 2.0);
    }

    #[test]
    fn the_light_surface_and_its_ink_follow_the_same_rules() {
        let light = |background_light, on_light| {
            Palette::resolve(Some(&Colors {
                background_light,
                on_light,
                ..Colors::default()
            }))
        };
        // A light surface that is light enough stays; a dark one is lifted.
        assert_eq!(light(Some([250, 250, 250]), None).lt, [250, 250, 250]);
        let lifted = light(Some([100, 100, 100]), None);
        assert_ne!(lifted.lt, [100, 100, 100]);
        assert!(luminance(lifted.lt) >= 0.6);
        // The accent for light surfaces: left alone when it already has 3:1 against the surface,
        // darkened when it has not.
        let accent = |accent| {
            Palette::resolve(Some(&Colors {
                accent,
                background_light: Some([250, 250, 250]),
                ..Colors::default()
            }))
            .acc_light
        };
        assert_eq!(accent(Some([20, 20, 120])), [20, 20, 120]);
        let moved = accent(Some([200, 200, 120]));
        assert_ne!(moved, [200, 200, 120]);
        assert!(contrast(moved, [250, 250, 250]) >= 3.0);
        // Ink with 7:1 against the surface is kept, weaker ink falls back to the brand's.
        assert_eq!(
            light(Some([250, 250, 250]), Some([10, 10, 10])).onlt,
            [10, 10, 10]
        );
        assert_eq!(
            light(Some([250, 250, 250]), Some([200, 200, 200])).onlt,
            [23, 22, 28]
        );
    }

    #[test]
    fn set_luma_keeps_the_hue() {
        for c in [[0, 0, 255], [255, 0, 0], [58, 22, 30], [236, 112, 84]] {
            for y in [30.0, 212.0] {
                let out = set_luma(c, y);
                assert!((luma(out) - y).abs() <= 1.0, "{c:?} {y} {out:?}");
                // Few levels are left near black, so the hue of a dark result is coarse.
                assert!(y < 100.0 || hue_gap(c, out) <= 2.0, "{c:?} {y} {out:?}");
            }
        }
        assert_eq!(set_luma([0, 0, 0], 40.0), [0, 0, 0]);
        assert_eq!(set_luma([255, 255, 255], 255.0), [255, 255, 255]);
    }

    #[test]
    fn hue_gap_is_the_short_way_round() {
        assert_eq!(hue([255, 0, 0]), 0.0);
        assert_eq!(hue([0, 255, 0]), 120.0);
        assert_eq!(hue([0, 0, 255]), 240.0);
        assert_eq!(hue([255, 0, 255]), 300.0);
        assert_eq!(hue([255, 255, 0]), 60.0);
        assert_eq!(hue([90, 90, 90]), 0.0);
        assert_eq!(hue_gap([255, 0, 0], [0, 0, 255]), 120.0);
        assert_eq!(hue_gap([0, 0, 255], [255, 0, 0]), 120.0);
        assert_eq!(hue_gap([255, 0, 0], [0, 255, 255]), 180.0);
    }

    #[test]
    fn clamp_spread_raises_and_caps_but_leaves_grey() {
        let dull = [110, 100, 100];
        let raised = clamp_spread(dull, 0.2, 0.4);
        assert!((spread(raised) - 0.2 * luma(dull)).abs() <= 1.0);
        assert!((luma(raised) - luma(dull)).abs() <= 1.0);
        let strong = [240, 40, 40];
        let capped = clamp_spread(strong, 0.2, 0.4);
        assert!((spread(capped) - 0.4 * luma(strong)).abs() <= 1.0);
        assert!((luma(capped) - luma(strong)).abs() <= 1.0);
        let fine = [130, 100, 100];
        assert_eq!(clamp_spread(fine, 0.2, 0.4), fine);
        assert_eq!(clamp_spread([80, 80, 80], 0.2, 0.4), [80, 80, 80]);
    }

    #[test]
    fn scale_dims_every_channel() {
        assert_eq!(scale([200, 100, 51], 0.5), [100, 50, 26]);
        assert_eq!(scale([200, 100, 50], 2.0), [255, 200, 100]);
    }
}
