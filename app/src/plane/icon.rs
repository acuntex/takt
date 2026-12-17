//! The app icon: the logo without its hand on the icon field, placed so that the tilted T fills
//! [`SHARE`] of the side. Drawn as a still (`TAKT_SHOT_ICON`) at [`SUPERSAMPLE`] times its side.

use super::figure::{logo_box, Field, PLANE};
use super::hand::AXIS;

/// The share of the side the tilted T fills, and how much larger the still is drawn than the icon.
pub const SHARE: f32 = 0.7;
pub const SUPERSAMPLE: u32 = 4;
/// The icon's background, the launcher's `iconColor`.
pub const ICON_FIELD: [u8; 3] = [0x17, 0x16, 0x1c];

/// The logo's field in a square of `side` px from the top left: the T fills [`SHARE`] of it,
/// centred.
pub fn place(side: f32) -> Field {
    let (left, top, right, bottom) = logo_box();
    let unit = SHARE * side / (right - left).max(bottom - top);
    Field {
        x: side / 2.0 - ((left + right) / 2.0 - AXIS) * unit,
        plane: side / 2.0 - ((top + bottom) / 2.0 - PLANE) * unit,
        unit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::batch::tests::top;
    use crate::batch::Batch;
    use crate::plane::colours::without_track;
    use crate::plane::figure::Figure;

    #[test]
    fn the_package_paints_the_os_splash_and_the_icon_in_the_app_s_colours() {
        // The launcher shows these before the app draws: a different colour flashes at the switch.
        let info: serde_json::Value =
            serde_json::from_str(include_str!("../../../packaging/appinfo.json")).unwrap();
        let hex = |[r, g, b]: [u8; 3]| format!("#{r:02x}{g:02x}{b:02x}");
        assert_eq!(info["bgColor"], hex(crate::colours::SPLASH).as_str());
        assert_eq!(info["iconColor"], hex(ICON_FIELD).as_str());
    }

    /// The box the logo covers when placed for `side`: left, top, right, bottom in px.
    fn covered(side: f32) -> (f32, f32, f32, f32) {
        let mut batch = Batch::default();
        Figure::logo().draw(&mut batch, place(side), &without_track());
        let step = 0.25;
        let n = (side / step) as i32;
        let mut seen = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for i in 0..=n {
            for j in 0..=n {
                let at = (i as f32 * step, j as f32 * step);
                if top(&batch, at).is_some() {
                    seen = (
                        seen.0.min(at.0),
                        seen.1.min(at.1),
                        seen.2.max(at.0),
                        seen.3.max(at.1),
                    );
                }
            }
        }
        seen
    }

    #[test]
    fn the_tilted_t_fills_seventy_per_cent() {
        for (side, wide) in [(80.0, 56.0), (130.0, 91.0)] {
            let (left, top, right, bottom) = covered(side);
            let (w, h) = (right - left, bottom - top);
            assert!((w.max(h) - wide).abs() <= 1.0, "{side}: {w} x {h}");
            assert!(
                ((left + right) / 2.0 - side / 2.0).abs() <= 1.0,
                "{side}: {left} {right}"
            );
            assert!(
                ((top + bottom) / 2.0 - side / 2.0).abs() <= 1.0,
                "{side}: {top} {bottom}"
            );
        }
    }

    /// The stem's least width in px at the smallest icon.
    const STEM_LEAST: f32 = 9.0;

    #[test]
    fn the_stem_stays_readable_at_eighty() {
        let field = place(80.0);
        let mut batch = Batch::default();
        Figure::logo().draw(&mut batch, field, &without_track());
        // Across the stem halfway down it.
        let y = field.plane + 30.0 * field.unit;
        let step = 0.25;
        let wide = (0..320)
            .filter(|i| top(&batch, (*i as f32 * step, y)).is_some())
            .count() as f32
            * step;
        assert!(wide >= STEM_LEAST, "{wide}");
    }

    #[test]
    fn the_logo_sits_in_the_middle_at_seventy_per_cent() {
        let side = 80.0;
        let field = place(side);
        let (left, top, right, bottom) = logo_box();
        let x = |v: f32| field.x + (v - AXIS) * field.unit;
        let y = |v: f32| field.plane + (v - PLANE) * field.unit;
        assert!(((x(left) + x(right)) / 2.0 - side / 2.0).abs() < 1e-3);
        assert!(((y(top) + y(bottom)) / 2.0 - side / 2.0).abs() < 1e-3);
        let widest = (x(right) - x(left)).max(y(bottom) - y(top));
        assert!((widest - SHARE * side).abs() < 1e-3, "{widest}");
    }
}
