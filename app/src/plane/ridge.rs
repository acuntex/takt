//! The ridge: the floor's own skyline, rising from the plane behind cover, title and figure. The
//! spectrum's sixteen bands, mirrored about the figure's axis: the bass in the middle, the treble
//! at the edges. Plateaus joined by slanted flanks, one closed outline, so it stays a landscape and
//! never becomes an equaliser of columns. Pure: points and a colour.

use super::colours::Scene;
use super::layout::{Layout, CENTRE};
use crate::palette::{luma, set_luma};
use crate::react::BANDS;

type Rgb = [u8; 3];

/// A band's height in px: at silence, and at its loudest.
pub const MIN: f32 = 8.0;
pub const MAX: f32 = 120.0;
/// A level is lifted by this before its curve, and the curve's power.
const LIFT: f32 = 1.15;
const CURVE: f32 = 0.8;
/// Each band's width, and how much of it either flank takes from its plateau.
pub(super) const BAND: f32 = 60.0;
pub(super) const FLANK: f32 = 11.0;
/// The outermost plateau reaches this much further, so the screen's edge stays covered while the
/// stage drifts.
const EDGE: f32 = 80.0;
/// The outline's base lies this far below the plane, under the floor's top edge.
const BASE: f32 = 2.0;
/// Brightness a full kick adds to the ridge.
pub const RIDGE_GAIN: f32 = 30.0;

/// Each band's height for `levels`, of which `share` (beat reaction and loudness gate) counts.
pub fn heights(levels: &[f32; BANDS], share: f32) -> [f32; BANDS] {
    levels.map(|level| {
        let level = level * share;
        let level = if level.is_nan() { 0.0 } else { level };
        let up = (LIFT * level).clamp(0.0, 1.0).powf(CURVE);
        MIN + (MAX - MIN) * up
    })
}

/// The ridge's outline on the plane of `layout`: from the base left of the screen over every
/// band's plateau to the base on the right.
pub fn outline(layout: Layout, heights: &[f32; BANDS]) -> Vec<(f32, f32)> {
    let (centre, plane) = (layout.x(CENTRE), layout.plane());
    let mut half = Vec::with_capacity(2 * BANDS);
    for (i, &h) in heights.iter().enumerate() {
        let from = i as f32 * BAND + if i == 0 { 0.0 } else { FLANK };
        let to = (i + 1) as f32 * BAND - FLANK + if i == BANDS - 1 { EDGE } else { 0.0 };
        half.push((from, h));
        half.push((to, h));
    }
    let end = half.last().map_or(0.0, |&(x, _)| x);
    let mut points = Vec::with_capacity(2 * half.len() + 2);
    points.push((centre - end, plane + BASE));
    points.extend(half.iter().rev().map(|&(x, h)| (centre - x, plane - h)));
    points.extend(half.iter().map(|&(x, h)| (centre + x, plane - h)));
    points.push((centre + end, plane + BASE));
    points
}

/// The ridge's colour with `kick` (0 to 1) on it.
pub fn colour(scene: &Scene, kick: f32) -> Rgb {
    if kick <= 0.0 {
        return scene.ridge;
    }
    set_luma(scene.ridge, luma(scene.ridge) + RIDGE_GAIN * kick.min(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::WIDTH;
    use crate::plane::layout::DRIFT;

    fn scene() -> Scene {
        let colours = crate::status::Colors {
            primary: Some([194, 54, 122]),
            background_dark: Some([58, 16, 48]),
            ..Default::default()
        };
        crate::plane::colours::derive(Some(&colours))
    }

    #[test]
    fn heights_grow_with_the_level_and_stay_in_their_range() {
        for level in [0.0, 0.3, 0.6, 1.0, 2.0, -1.0, f32::NAN, f32::INFINITY] {
            for h in heights(&[level; BANDS], 1.0) {
                assert!((MIN..=MAX).contains(&h), "{level}: {h}");
            }
        }
        assert_eq!(heights(&[0.0; BANDS], 1.0), [MIN; BANDS]);
        assert_eq!(heights(&[1.0 / LIFT; BANDS], 1.0), [MAX; BANDS]);
        assert_eq!(heights(&[1.0; BANDS], 1.0), [MAX; BANDS]);
        let mut last = MIN;
        for i in 1..=20 {
            let h = heights(&[i as f32 / 20.0 / LIFT; BANDS], 1.0)[0];
            assert!(h > last, "{i}");
            last = h;
        }
    }

    #[test]
    fn off_or_quiet_is_flat() {
        assert_eq!(heights(&[0.7; BANDS], 0.0), [MIN; BANDS]);
        let (half, full) = (heights(&[0.7; BANDS], 0.5), heights(&[0.7; BANDS], 1.0));
        assert!(half[3] > MIN && half[3] < full[3]);
    }

    #[test]
    fn the_ridge_is_one_closed_skyline_at_every_drift() {
        let levels: [f32; BANDS] = std::array::from_fn(|i| ((i * 7) % 11) as f32 / 10.0);
        let hs = heights(&levels, 1.0);
        for (dx, dy) in [
            (-DRIFT.0, -DRIFT.1),
            (DRIFT.0, DRIFT.1),
            (DRIFT.0, -DRIFT.1),
        ] {
            let layout = Layout { dx, dy };
            let (centre, plane) = (layout.x(CENTRE), layout.plane());
            let points = outline(layout, &hs);
            let (first, last) = (points[0], points[points.len() - 1]);
            assert!(first.0 < 0.0 && last.0 > WIDTH as f32, "{first:?} {last:?}");
            assert!(first.1 > plane && last.1 > plane);
            let top = &points[1..points.len() - 1];
            assert_eq!(top.len(), 4 * BANDS);
            for pair in points.windows(2) {
                assert!(pair[1].0 >= pair[0].0, "{pair:?}");
                assert!(pair[1].0 - pair[0].0 <= BAND + EDGE, "a gap: {pair:?}");
            }
            // Right half: band i's plateau at its height, mirrored on the left.
            let right = &top[2 * BANDS..];
            for (i, &h) in hs.iter().enumerate() {
                for &(x, y) in &right[2 * i..2 * i + 2] {
                    assert!((plane - y - h).abs() < 1e-3);
                    assert!(
                        top.iter()
                            .any(|&(mx, my)| (mx - (2.0 * centre - x)).abs() < 1e-3 && my == y),
                        "band {i} mirrored"
                    );
                }
            }
            assert_eq!(right[0].0, centre, "the bass touches the axis");
            assert_eq!((first.1, last.1), (plane + BASE, plane + BASE));
            for (i, pair) in right.chunks(2).enumerate() {
                let from = i as f32 * BAND + if i == 0 { 0.0 } else { FLANK };
                let to = (i + 1) as f32 * BAND - FLANK + if i == BANDS - 1 { EDGE } else { 0.0 };
                let off = (pair[0].0 - centre, pair[1].0 - centre);
                assert!(
                    (off.0 - from).abs() < 1e-3 && (off.1 - to).abs() < 1e-3,
                    "band {i}: {off:?}"
                );
            }
        }
    }

    #[test]
    fn a_kick_lifts_the_ridge_s_brightness() {
        let scene = scene();
        assert_eq!(colour(&scene, 0.0), scene.ridge);
        let lift = luma(colour(&scene, 1.0)) - luma(scene.ridge);
        assert!((lift - RIDGE_GAIN).abs() < 1.5, "{lift}");
        let half = luma(colour(&scene, 0.5)) - luma(scene.ridge);
        assert!((half - RIDGE_GAIN / 2.0).abs() < 1.0, "{half}");
    }
}
