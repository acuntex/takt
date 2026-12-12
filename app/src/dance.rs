//! The dancing idle's path (spec 4.6): one continuous Lissajous over the title-safe area that the
//! idle group (cover, its light and the figure) drifts along, its speed carried by the music's
//! energy. Pure numbers and the followers; `idle` draws the drift and its enter and exit.

// The figure, the lean and the caption come with later pieces.
#![allow(dead_code)]

use std::f32::consts::PI;

/// The group's size (cover 480 + 48 gap + figure 160) and the title-safe margins.
pub const GROUP: (f32, f32) = (688.0, 480.0);
const MARGIN: (f32, f32) = (96.0, 54.0);
/// The path's periods in path seconds.
const PERIOD: (f32, f32) = (47.0, 29.0);
/// The path's centre and half-ranges (px): the group centre stays inside the safe area.
const CENTRE: (f32, f32) = (960.0, 540.0);
const RANGE: (f32, f32) = (520.0, 246.0);
/// The calm and the lively speed (px/s) and how far the path speed may bend to reach them.
const CALM: f32 = 14.0;
const LIVELY: f32 = 48.0;
// The spec's cap is 4; a point where the path almost stands still (|P'| about 1 px per path
// second) needs a bigger one to keep the 14 px/s burn-in floor.
const RATE: (f32, f32) = (0.1, 64.0);
/// The pitch lifts the path by at most this many px.
const LIFT_PX: f32 = 60.0;
/// The lean at full lateral speed, in degrees.
const LEAN_DEG: f32 = 1.0;
/// Follower time constants in seconds: the energy up and down, the pitch lift, the lean.
const ENERGY_UP_S: f32 = 3.0;
const ENERGY_DOWN_S: f32 = 5.0;
const LIFT_S: f32 = 3.0;
const LEAN_S: f32 = 0.8;

/// The range the group's centre may take: the safe area less half the group.
pub fn centre_bounds() -> ((f32, f32), (f32, f32)) {
    (
        (
            MARGIN.0 + GROUP.0 / 2.0,
            super::draw::WIDTH as f32 - MARGIN.0 - GROUP.0 / 2.0,
        ),
        (
            MARGIN.1 + GROUP.1 / 2.0,
            super::draw::HEIGHT as f32 - MARGIN.1 - GROUP.1 / 2.0,
        ),
    )
}

/// The group's centre at path second `s`, lifted by `lift` px (negative is up). The lift makes
/// room by shrinking the vertical swing instead of clipping it, so the group never sits on an
/// edge and the path stays smooth and inside the safe area.
pub fn centre(s: f32, lift: f32) -> (f32, f32) {
    let lift = lift.clamp(-LIFT_PX, LIFT_PX);
    (
        CENTRE.0 + RANGE.0 * (2.0 * PI * s / PERIOD.0).sin(),
        CENTRE.1 + (RANGE.1 - lift.abs()) * (2.0 * PI * s / PERIOD.1 + PI / 3.0).sin() + lift,
    )
}

/// The path's speed in px per path second at `s` with `lift`: |P'(s)|.
pub fn path_speed(s: f32, lift: f32) -> f32 {
    let lift = lift.clamp(-LIFT_PX, LIFT_PX);
    let dx = RANGE.0 * 2.0 * PI / PERIOD.0 * (2.0 * PI * s / PERIOD.0).cos();
    let dy =
        (RANGE.1 - lift.abs()) * 2.0 * PI / PERIOD.1 * (2.0 * PI * s / PERIOD.1 + PI / 3.0).cos();
    dx.hypot(dy)
}

/// The target speed in px/s for the smoothed energy `e` (0 to 1).
pub fn target_speed(e: f32) -> f32 {
    CALM + (LIVELY - CALM) * e.clamp(0.0, 1.0)
}

/// How many path seconds pass per second to move at `speed` px/s at `s`.
pub fn rate(speed: f32, s: f32, lift: f32) -> f32 {
    (speed / path_speed(s, lift).max(1e-3)).clamp(RATE.0, RATE.1)
}

/// The path second whose point is nearest `at`, searched over one full cycle of both periods.
pub fn nearest_start(at: (f32, f32)) -> f32 {
    // A quarter of a path second apart, over one full cycle of both periods.
    let steps = (PERIOD.0 * PERIOD.1 / 0.25) as usize;
    (0..steps)
        .map(|i| i as f32 * 0.25)
        .map(|s| {
            let (x, y) = centre(s, 0.0);
            ((x - at.0).hypot(y - at.1), s)
        })
        .fold(
            (f32::MAX, 0.0),
            |best, now| if now.0 < best.0 { now } else { best },
        )
        .1
}

/// A follower: moves its value toward a target with a time constant of `up` or `down` seconds.
fn follow(value: f32, target: f32, dt: f32, up: f32, down: f32) -> f32 {
    let tau = if target > value { up } else { down };
    value + (target - value) * (1.0 - (-dt / tau).exp())
}

/// The dancer's state: where it is on the path and the followers that shape its drift.
#[derive(Debug, Clone, Copy)]
pub struct Dancer {
    s: f32,
    energy: f32,
    lift: f32,
    lean: f32,
    at: (f32, f32),
    vx: f32,
}

impl Dancer {
    pub fn new(s: f32) -> Self {
        Self {
            s,
            energy: 0.0,
            lift: 0.0,
            lean: 0.0,
            at: centre(s, 0.0),
            vx: 0.0,
        }
    }

    /// Moves by `dt` seconds: `energy` is the loudness (0 without it), `pitch` the dominant
    /// frequency's place (0 low, 1 high; 0.5 without it).
    pub fn step(&mut self, dt: f32, energy: f32, pitch: f32) {
        self.energy = follow(self.energy, energy, dt, ENERGY_UP_S, ENERGY_DOWN_S);
        let lift = (0.5 - pitch.clamp(0.0, 1.0)) * 2.0 * LIFT_PX;
        self.lift = follow(self.lift, lift, dt, LIFT_S, LIFT_S);
        // Where the path almost stands still the rate changes fast: step in eighths.
        for _ in 0..8 {
            self.s += rate(target_speed(self.energy), self.s, self.lift) * dt / 8.0;
        }
        let was = self.at;
        self.at = centre(self.s, self.lift);
        self.vx = if dt > 0.0 {
            (self.at.0 - was.0) / dt
        } else {
            0.0
        };
        let lean = LEAN_DEG * (self.vx / LIVELY).clamp(-1.0, 1.0);
        self.lean = follow(self.lean, lean, dt, LEAN_S, LEAN_S);
    }

    pub fn centre(&self) -> (f32, f32) {
        self.at
    }

    /// The group's lean in degrees, positive clockwise: into its direction of travel.
    pub fn lean(&self) -> f32 {
        self.lean
    }

    pub fn energy(&self) -> f32 {
        self.energy
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    fn run(seconds: f32, energy: f32, pitch: f32) -> Vec<Dancer> {
        let mut dancer = Dancer::new(0.0);
        let mut out = Vec::new();
        for _ in 0..(seconds / DT) as usize {
            dancer.step(DT, energy, pitch);
            out.push(dancer);
        }
        out
    }

    #[test]
    fn the_group_stays_inside_the_safe_area_whatever_the_pitch() {
        let ((x0, x1), (y0, y1)) = centre_bounds();
        for pitch in [0.0, 0.5, 1.0] {
            for d in run(300.0, 1.0, pitch) {
                let (x, y) = d.centre();
                assert!((x0..=x1).contains(&x) && (y0..=y1).contains(&y), "{x},{y}");
            }
        }
    }

    fn speeds(ds: &[Dancer]) -> Vec<f32> {
        ds.windows(2)
            .map(|w| {
                (w[1].centre().0 - w[0].centre().0).hypot(w[1].centre().1 - w[0].centre().1) / DT
            })
            .collect()
    }

    #[test]
    fn the_speed_is_14_px_per_second_when_calm_and_up_to_48_when_lively() {
        let calm = speeds(&run(120.0, 0.0, 0.5));
        let lively = speeds(&run(120.0, 1.0, 0.5));
        let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
        assert!(
            (mean(&calm) - 14.0).abs() < 1.5,
            "calm drift: {}",
            mean(&calm)
        );
        // The energy follower needs a while to arrive: judge the last minute.
        assert!(
            mean(&lively[3_600..]) > 40.0,
            "lively: {}",
            mean(&lively[3_600..])
        );
    }

    #[test]
    fn the_group_keeps_moving_at_about_14_px_per_second_at_least_over_a_whole_cycle_at_any_pitch() {
        // Burn-in protection: one full cycle of both periods (1363 s), a low, a middle and a high
        // pitch held the whole time, calm and lively (the lift would clip a plain path at the
        // safe edge and stop it there).
        for pitch in [0.0, 0.5, 1.0] {
            for energy in [0.0, 1.0] {
                let all = speeds(&run(1_363.0, energy, pitch));
                // The first seconds are the energy follower arriving. The speed is along the
                // path; in the tightest turn of a lifted path (a near cusp) the chord between two
                // frames is a little shorter than the arc: 12 px/s at the very least.
                let slowest = all[600..].iter().copied().fold(f32::MAX, f32::min);
                let fastest = all[600..].iter().copied().fold(0.0, f32::max);
                assert!(
                    slowest >= 12.0,
                    "pitch {pitch} energy {energy}: slowest {slowest}"
                );
                assert!(
                    fastest <= 52.0,
                    "pitch {pitch} energy {energy}: fastest {fastest}"
                );
            }
        }
    }

    #[test]
    fn the_motion_is_continuous_nothing_steps() {
        let ds = run(120.0, 1.0, 1.0);
        for w in ds.windows(2) {
            let step = (w[1].centre().0 - w[0].centre().0).hypot(w[1].centre().1 - w[0].centre().1);
            assert!(step < 1.2, "a frame moved {step} px");
        }
    }

    #[test]
    fn the_calm_drift_alone_covers_most_of_the_safe_area_within_3_minutes() {
        // The burn-in protection: the footprint of the group (688 x 480) over 3 minutes covers
        // 85 to 99 % of the title-safe area (1728 x 972), on a 24 px grid.
        let cell = 24.0;
        let (w, h) = (1728.0, 972.0);
        let (cols, rows) = ((w / cell) as usize, (h / cell) as usize);
        let mut hit = vec![false; cols * rows];
        for d in run(180.0, 0.0, 0.5) {
            let (cx, cy) = d.centre();
            let (x0, y0) = (cx - GROUP.0 / 2.0 - MARGIN.0, cy - GROUP.1 / 2.0 - MARGIN.1);
            let (c0, c1) = (
                (x0 / cell).floor().max(0.0) as usize,
                ((x0 + GROUP.0) / cell).ceil() as usize,
            );
            let (r0, r1) = (
                (y0 / cell).floor().max(0.0) as usize,
                ((y0 + GROUP.1) / cell).ceil() as usize,
            );
            for r in r0..r1.min(rows) {
                for c in c0..c1.min(cols) {
                    hit[r * cols + c] = true;
                }
            }
        }
        let covered = hit.iter().filter(|&&h| h).count() as f32 / hit.len() as f32;
        assert!((0.85..=0.99).contains(&covered), "coverage {covered}");
    }

    #[test]
    fn the_energy_follows_loudness_up_in_3_s_and_down_in_5_s() {
        let mut d = Dancer::new(0.0);
        for _ in 0..(3.0 / DT) as usize {
            d.step(DT, 1.0, 0.5);
        }
        assert!(
            (d.energy() - (1.0 - (-1.0f32).exp())).abs() < 0.02,
            "{}",
            d.energy()
        );
        let peak = d.energy();
        for _ in 0..(5.0 / DT) as usize {
            d.step(DT, 0.0, 0.5);
        }
        assert!(
            (d.energy() - peak * (-1.0f32).exp()).abs() < 0.02,
            "{}",
            d.energy()
        );
    }

    #[test]
    fn a_high_pitch_lifts_the_path_and_a_low_one_lowers_it_by_up_to_60_px() {
        let high = run(60.0, 0.0, 1.0);
        let low = run(60.0, 0.0, 0.0);
        let apart: Vec<f32> = high
            .iter()
            .zip(&low)
            .map(|(h, l)| l.centre().1 - h.centre().1)
            .collect();
        assert!(apart.iter().all(|&a| a >= -1e-3), "high is never below low");
        let widest = apart.iter().copied().fold(0.0, f32::max);
        assert!((widest - 120.0).abs() < 3.0, "+-60 px apart: {widest}");
    }

    #[test]
    fn the_group_covers_at_least_100_px_in_any_10_seconds_at_any_pitch() {
        for pitch in [0.0, 0.5, 1.0] {
            let ds = run(1_363.0, 0.0, pitch);
            let n = (10.0 / DT) as usize;
            // The distance travelled along the path (the tight turns curl back, so the chord
            // between the ends can be short while the group keeps moving).
            let sp = speeds(&ds);
            let least = sp[600..]
                .windows(n)
                .step_by(30)
                .map(|w| w.iter().sum::<f32>() * DT)
                .fold(f32::MAX, f32::min);
            assert!(least >= 100.0, "pitch {pitch}: {least}");
        }
    }

    #[test]
    fn the_pitch_lift_follows_with_a_3_s_time_constant() {
        let mut d = Dancer::new(0.0);
        for _ in 0..(3.0 / DT) as usize {
            d.step(DT, 0.0, 0.0);
        }
        let expected = 60.0 * (1.0 - (-1.0f32).exp());
        assert!((d.lift - expected).abs() < 1.5, "{}", d.lift);
    }

    #[test]
    fn the_lean_follows_with_a_0_8_s_time_constant() {
        // Held on the fastest point of a lively run for 0.8 s: 63 % of the way.
        let step = follow(0.0, 2.0, 0.8, LEAN_S, LEAN_S);
        assert!(
            (step - 2.0 * (1.0 - (-1.0f32).exp())).abs() < 1e-5,
            "{step}"
        );
        assert_eq!(LEAN_DEG, 1.0);
    }

    #[test]
    fn the_group_leans_into_its_direction_of_travel_by_at_most_1_degree() {
        let ds = run(120.0, 1.0, 0.5);
        let widest = ds.iter().map(|d| d.lean().abs()).fold(0.0, f32::max);
        assert!(widest <= 1.0 + 1e-3, "{widest}");
        assert!(widest > 0.25, "it does lean: {widest}");
        // It follows the travel with a lag: judge the whole run, not each frame.
        let together: f32 = ds.iter().map(|d| d.lean() * d.vx).sum();
        assert!(together > 0.0, "the lean goes with the travel: {together}");
        let fastest = ds
            .iter()
            .max_by(|a, b| a.vx.abs().total_cmp(&b.vx.abs()))
            .unwrap();
        assert_eq!(fastest.lean().signum(), fastest.vx.signum());
    }

    #[test]
    fn the_path_starts_nearest_the_layout_position() {
        let layout = (660.0, 540.0);
        let s = nearest_start(layout);
        let (x, y) = centre(s, 0.0);
        assert!((x - layout.0).hypot(y - layout.1) < 40.0, "{x},{y}");
    }

    #[test]
    fn the_centre_bounds_are_the_safe_area_less_half_the_group() {
        assert_eq!(centre_bounds(), ((440.0, 1480.0), (294.0, 786.0)));
    }

    #[test]
    fn the_centre_follows_the_two_sines_and_the_lift_shrinks_the_vertical_swing() {
        let near = |a: f32, b: f32| (a - b).abs() < 1e-2;
        // A quarter of the first period: the horizontal swing is at its end.
        let (x, y) = centre(PERIOD.0 / 4.0, 0.0);
        assert!(near(x, 960.0 + 520.0), "{x}");
        assert!(near(
            y,
            540.0 + 246.0 * ((2.0 * PI * PERIOD.0 / 4.0 / PERIOD.1) + PI / 3.0).sin()
        ));
        // At 0 with a lift of -30 (up): the swing is 216 and the whole is moved up by 30.
        let (x, y) = centre(0.0, -30.0);
        assert!(near(x, 960.0), "{x}");
        assert!(near(y, 540.0 + 216.0 * (PI / 3.0).sin() - 30.0), "{y}");
        // A lift beyond 60 counts as 60.
        assert_eq!(centre(3.0, 500.0), centre(3.0, 60.0));
    }

    #[test]
    fn the_nearest_start_finds_a_point_on_the_path() {
        for s in [0.0, 13.25, 200.5, 1_000.0] {
            let found = nearest_start(centre(s, 0.0));
            let (x, y) = (centre(found, 0.0), centre(s, 0.0));
            assert!((x.0 - y.0).hypot(x.1 - y.1) < 4.0, "{s}: {found}");
        }
    }

    #[test]
    fn a_step_walks_the_path_forward_and_the_speed_is_what_moved() {
        let mut dancer = Dancer::new(0.0);
        let (s0, x0) = (dancer.s, dancer.at.0);
        dancer.step(1.0, 0.0, 0.5);
        assert!(dancer.s > s0, "{} {}", dancer.s, s0);
        assert!((dancer.vx - (dancer.at.0 - x0) / 1.0).abs() < 1e-3);
        assert!(dancer.vx.abs() > 1.0, "{}", dancer.vx);
        // No time, no speed (and no division by zero).
        let mut still = Dancer::new(5.0);
        still.step(0.0, 1.0, 0.5);
        assert_eq!(still.vx, 0.0);
        assert!(still.lean().is_finite());
    }
}
