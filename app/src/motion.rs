//! Easing curves. Pure functions.

/// A CSS `cubic-bezier(x1, y1, x2, y2)` timing function.
#[derive(Clone, Copy)]
pub struct Bezier(f32, f32, f32, f32);

impl Bezier {
    pub const fn new(x1: f32, y1: f32, x2: f32, y2: f32) -> Self {
        Self(x1, y1, x2, y2)
    }

    /// The eased value for progress `x` in 0 to 1.
    pub fn at(self, x: f32) -> f32 {
        if x <= 0.0 {
            return 0.0;
        }
        if x >= 1.0 {
            return 1.0;
        }
        let axis = |a: f32, b: f32, t: f32| {
            let u = 1.0 - t;
            3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
        };
        // Solve axis_x(t) = x by bisection; 24 halvings are far below a pixel.
        let (mut low, mut high) = (0.0_f32, 1.0_f32);
        for _ in 0..24 {
            let mid = (low + high) / 2.0;
            if axis(self.0, self.2, mid) < x {
                low = mid;
            } else {
                high = mid;
            }
        }
        axis(self.1, self.3, (low + high) / 2.0).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn a_bezier_runs_from_zero_to_one_and_stays_inside() {
        for curve in [
            Bezier::new(0.4, 0.0, 1.0, 1.0),
            Bezier::new(0.16, 1.0, 0.3, 1.0),
            Bezier::new(0.42, 0.0, 0.58, 1.0),
        ] {
            assert!(close(curve.at(0.0), 0.0) && close(curve.at(1.0), 1.0));
            let mut last = 0.0;
            for i in 0..=100 {
                let y = curve.at(i as f32 / 100.0);
                assert!((0.0..=1.0001).contains(&y) && y >= last - 1e-4, "{i}: {y}");
                last = y;
            }
        }
    }

    #[test]
    fn css_ease_in_out_is_half_at_the_middle() {
        let ease = Bezier::new(0.42, 0.0, 0.58, 1.0);
        assert!(close(ease.at(0.5), 0.5));
        assert!(ease.at(0.25) < 0.25 && ease.at(0.75) > 0.75);
    }
}
