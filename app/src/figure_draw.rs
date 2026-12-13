//! Draws the Taktfigur: the logo's stroke with the neon dot at a phase of its path (motion guide
//! 8.1). The stroke and the dot are masks tinted per draw; the dot is built at its largest pop and
//! shown by scaling down from there, so its mask never gets blurry when it pops.

use crate::draw::{Rect, Renderer, Texture};
use crate::figure::Path;
use crate::pixels::Rgba;
use crate::shapes;

/// The dot's diameter in the logo's units.
const DOT_UNITS: f32 = 19.0;
/// The largest pop the dot is ever drawn at (a lively beat one); the mask is built for it, so a
/// caller keeps `pop <= MAX_POP` for a sharp dot.
pub const MAX_POP: f32 = 1.45;
/// The ghost dots of the trail: how many ms earlier each shows, and its alpha.
pub const TRAIL: [(f32, f32); 5] = [
    (16.0, 0.35),
    (32.0, 0.25),
    (48.0, 0.17),
    (64.0, 0.11),
    (80.0, 0.07),
];
/// A ghost dot is a little smaller than the dot.
const TRAIL_SCALE: f32 = 0.85;

/// Where the dot's disc is on screen: centred on the path point at `unit` (logo units, 100 x 100)
/// of a figure drawn in `area`, `pop` times its resting diameter, `scale` for a ghost.
pub fn dot_rect(area: Rect, unit: (f32, f32), pop: f32, scale: f32) -> Rect {
    let side = area.w * DOT_UNITS / 100.0 * pop * scale;
    Rect {
        x: area.x + area.w * unit.0 / 100.0 - side / 2.0,
        y: area.y + area.h * unit.1 / 100.0 - side / 2.0,
        w: side,
        h: side,
    }
}

pub struct FigureArt {
    stroke: Texture,
    dot: Texture,
    path: Path,
}

impl FigureArt {
    /// For a figure drawn at `side` pixels (the stroke is rasterised once at that size).
    pub fn build(renderer: &Renderer, side: u32) -> Self {
        Self::from_rasters(renderer, &Self::rasterise(side))
    }

    /// The stroke's and the dot's pixels for a figure of `side` px; no GL, so any thread may.
    pub fn rasterise(side: u32) -> (Rgba, Rgba) {
        let dot_side = (DOT_UNITS / 100.0 * side as f32 * MAX_POP).ceil() as u32;
        (shapes::symbol(side), shapes::disc(dot_side.max(2)))
    }

    pub fn from_rasters(renderer: &Renderer, (stroke, dot): &(Rgba, Rgba)) -> Self {
        Self {
            stroke: renderer.upload(stroke),
            dot: renderer.upload(dot),
            path: Path::new(),
        }
    }

    /// The figure in `area` with the dot at `phi`, `pop` times its resting size. `trail` lists the
    /// phases of the ghost dots, newest first, one per entry of [`TRAIL`] (shorter lists draw
    /// fewer).
    pub fn draw(
        &self,
        renderer: &Renderer,
        area: Rect,
        phi: f32,
        pop: f32,
        colors: ([f32; 4], [f32; 4]),
        trail: &[f32],
    ) {
        let (stroke, dot) = colors;
        renderer.draw(&self.stroke, area, stroke);
        for (&ghost, &(_, alpha)) in trail.iter().zip(TRAIL.iter()) {
            let rect = dot_rect(area, self.path.at(ghost), 1.0, TRAIL_SCALE);
            renderer.draw(&self.dot, rect, [dot[0], dot[1], dot[2], dot[3] * alpha]);
        }
        renderer.draw(&self.dot, dot_rect(area, self.path.at(phi), pop, 1.0), dot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dot_is_centred_on_its_path_point_and_scales_about_it() {
        let area = Rect {
            x: 810.0,
            y: 360.0,
            w: 300.0,
            h: 300.0,
        };
        let at_rest = dot_rect(area, (50.0, 82.0), 1.0, 1.0);
        assert!(
            (at_rest.w - 57.0).abs() < 0.01,
            "19 % of the box: {}",
            at_rest.w
        );
        assert!((at_rest.x + at_rest.w / 2.0 - 960.0).abs() < 0.01);
        assert!((at_rest.y + at_rest.h / 2.0 - (360.0 + 0.82 * 300.0)).abs() < 0.01);
        let popped = dot_rect(area, (50.0, 82.0), 1.3, 1.0);
        assert!((popped.w - 57.0 * 1.3).abs() < 0.01);
        assert!(
            (popped.x + popped.w / 2.0 - 960.0).abs() < 0.01,
            "same centre"
        );
        let ghost = dot_rect(area, (50.0, 82.0), 1.0, 0.85);
        assert!((ghost.w - 57.0 * 0.85).abs() < 0.01);
    }

    #[test]
    fn the_trail_fades_with_its_age() {
        let alphas: Vec<f32> = TRAIL.iter().map(|t| t.1).collect();
        assert!(alphas.windows(2).all(|w| w[0] > w[1]));
        let ages: Vec<f32> = TRAIL.iter().map(|t| t.0).collect();
        assert_eq!(ages, [16.0, 32.0, 48.0, 64.0, 80.0]);
    }
}
