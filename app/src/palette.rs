//! Colour maths: brightness, hue and spread on the encoded values, and mixing.

type Rgb = [u8; 3];

/// Brightness on the encoded 8-bit values, 0..255: what the Plane screen's colour table counts in.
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

#[cfg(test)]
mod tests {
    use super::*;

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
