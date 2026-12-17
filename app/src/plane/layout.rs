//! The positions the elements of the stage share: the plane, the centre, and the drift that moves
//! the whole stage against burn-in. Every other size lives in the element's own file.

use std::f32::consts::TAU;

use super::figure::Field;
use crate::draw::HEIGHT;
use crate::sheet::SLIDE;

/// The plane's y at rest: sky above, floor below.
pub const PLANE: f32 = 600.0;
/// The figure's axis at rest.
pub const CENTRE: f32 = 960.0;
/// The figure's field: this many px for this many units.
const FIELD_PX: f32 = 560.0;
const FIELD_UNITS: f32 = 138.0;
/// How far the stage drifts, in x and in y, and how long one round in x takes; y goes 1.5 times as
/// fast.
pub const DRIFT: (f32, f32) = (32.0, 12.0);
pub const DRIFT_ROUND: f32 = 600.0;
const DRIFT_Y_SPEED: f32 = 1.5;

/// The drift `seconds` after the stage began, in px.
pub fn drift(seconds: f32) -> (f32, f32) {
    let turn = TAU * seconds / DRIFT_ROUND;
    (DRIFT.0 * turn.sin(), DRIFT.1 * (turn * DRIFT_Y_SPEED).sin())
}

/// How far down the texts under the plane have gone, `share` of the way to the sheet (0 to 1):
/// at 1 they are off the screen.
pub fn away(share: f32) -> f32 {
    share * (HEIGHT as f32 - PLANE)
}

/// Where the stage stands in one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    pub dx: f32,
    pub dy: f32,
}

impl Layout {
    /// The stage `seconds` after it began.
    pub fn at(seconds: f32) -> Self {
        let (dx, dy) = drift(seconds);
        Self { dx, dy }
    }

    /// Moved `share` of the way aside for the settings sheet (0 to 1).
    pub fn aside(self, share: f32) -> Self {
        Self {
            dx: self.dx - SLIDE * share,
            ..self
        }
    }

    /// The plane's y.
    pub fn plane(self) -> f32 {
        PLANE + self.dy
    }

    /// `x` of the stage at rest, as it stands now.
    pub fn x(self, x: f32) -> f32 {
        x + self.dx
    }

    /// The figure's field.
    pub fn figure(self) -> Field {
        Field {
            x: self.x(CENTRE),
            plane: self.plane(),
            unit: FIELD_PX / FIELD_UNITS,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drift_stays_within_its_reach_and_takes_ten_minutes() {
        let samples: Vec<(f32, f32)> = (0..6000).map(|i| drift(i as f32 / 10.0)).collect();
        let reach = |pick: fn(&(f32, f32)) -> f32| {
            samples
                .iter()
                .map(pick)
                .fold(0.0_f32, |m, v| m.max(v.abs()))
        };
        let (x, y) = (reach(|d| d.0), reach(|d| d.1));
        assert!(x <= DRIFT.0 && x >= DRIFT.0 * 0.99, "x reaches {x}");
        assert!(y <= DRIFT.1 && y >= DRIFT.1 * 0.99, "y reaches {y}");
        let (start, round) = (drift(0.0), drift(DRIFT_ROUND));
        assert!((start.0 - round.0).abs() < 1e-3 && (start.1 - round.1).abs() < 1e-3);
        assert_eq!(start, (0.0, 0.0));
    }

    #[test]
    fn the_figure_field_moves_with_the_stage() {
        let rest = Layout { dx: 0.0, dy: 0.0 }.figure();
        let moved = Layout { dx: 20.0, dy: -7.0 }.figure();
        assert_eq!(rest.x, CENTRE);
        assert_eq!(rest.plane, PLANE);
        assert_eq!(moved.x, CENTRE + 20.0);
        assert_eq!(moved.plane, PLANE - 7.0);
        assert_eq!(moved.unit, rest.unit);
        assert!((rest.unit * FIELD_UNITS - FIELD_PX).abs() < 1e-3);
    }

    #[test]
    fn the_stage_steps_aside_for_the_sheet() {
        use crate::plane::{cover, texts};
        let rest = Layout { dx: 7.0, dy: -3.0 };
        assert_eq!(rest.aside(0.0), rest);
        let gone = rest.aside(1.0);
        assert_eq!(gone.figure().x, rest.figure().x - SLIDE);
        assert_eq!(gone.x(cover::X), rest.x(cover::X) - SLIDE);
        assert_eq!(gone.plane(), rest.plane());
        assert_eq!(rest.aside(0.5).dx, rest.dx - SLIDE / 2.0);
        // The texts below the plane go out at the bottom.
        assert_eq!(away(0.0), 0.0);
        assert_eq!(away(1.0), 480.0);
        let album = texts::places(rest).album.1 - texts::ALBUM_SIZE as f32;
        assert!(album + away(1.0) > HEIGHT as f32);
    }
}
