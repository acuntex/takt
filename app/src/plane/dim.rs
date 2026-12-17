//! How bright each part of the stage is: full while a track plays, lower while it is paused or the
//! link is lost, and the whole screen lower still after a long pause. Every change takes [`EASE`]
//! and starts from what is shown, so nothing jumps. Factors on brightness, never on size. Pure.

use super::hand::smooth;
use crate::screen::Mode;

/// A change of brightness takes this long (s).
pub const EASE: f32 = 0.4;
/// After this long paused without input (s), the whole screen dims by [`LONG_DIM`].
pub const LONG_PAUSE: f32 = 600.0;
pub const LONG_DIM: f32 = 0.6;

/// The brightness of each part, 0 to 1, and how far the cover has sunk, as a share of its side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    pub sky: f32,
    pub floor: f32,
    pub cover: f32,
    pub text: f32,
    pub figure: f32,
    pub sink: f32,
}

impl Light {
    pub const FULL: Self = Self {
        sky: 1.0,
        floor: 1.0,
        cover: 1.0,
        text: 1.0,
        figure: 1.0,
        sink: 0.0,
    };
}

/// Paused: rest pose in the track's colours, the cover darker than the rest.
pub const PAUSED: Light = Light {
    sky: 0.7,
    floor: 0.8,
    cover: 0.62,
    text: 0.85,
    figure: 1.0,
    sink: 0.0,
};

/// The link is lost: the last track stays, its cover sunk by half.
pub const OFFLINE: Light = Light {
    sky: 0.5,
    floor: 0.7,
    cover: 0.35,
    text: 0.6,
    figure: 0.6,
    sink: 0.5,
};

impl Light {
    /// Each brightness times `k`; the sink stays.
    fn times(self, k: f32) -> Self {
        Self {
            sky: self.sky * k,
            floor: self.floor * k,
            cover: self.cover * k,
            text: self.text * k,
            figure: self.figure * k,
            sink: self.sink,
        }
    }

    /// `t` of the way from `self` to `to`.
    fn towards(self, to: Self, t: f32) -> Self {
        let at = |a: f32, b: f32| a + (b - a) * t;
        Self {
            sky: at(self.sky, to.sky),
            floor: at(self.floor, to.floor),
            cover: at(self.cover, to.cover),
            text: at(self.text, to.text),
            figure: at(self.figure, to.figure),
            sink: at(self.sink, to.sink),
        }
    }
}

/// The light of `mode`, after a long pause if `asleep`.
fn target(mode: Mode, asleep: bool) -> Light {
    match mode {
        Mode::Paused if asleep => PAUSED.times(LONG_DIM),
        Mode::Paused => PAUSED,
        Mode::Offline => OFFLINE,
        Mode::Playing | Mode::Brand(_) => Light::FULL,
    }
}

/// The ease between two lights: from where, to where, how far (s).
#[derive(Clone, Copy)]
struct Ease {
    from: Light,
    to: Light,
    age: f32,
}

impl Ease {
    fn light(&self) -> Light {
        self.from.towards(self.to, smooth(self.age / EASE))
    }
}

pub struct Dim {
    /// `None` before the first frame.
    ease: Option<Ease>,
    /// Seconds paused without input.
    paused: f32,
    /// Input came since the last step: that step's time passed before it (a window that was
    /// hidden steps no frames), so it is not counted as paused without input.
    touched: bool,
}

impl Dim {
    pub fn new() -> Self {
        Self {
            ease: None,
            paused: 0.0,
            touched: false,
        }
    }

    /// `dt` seconds on, in `mode`: the light of this frame.
    pub fn step(&mut self, dt: f32, mode: Mode) -> Light {
        let counted = if std::mem::take(&mut self.touched) {
            0.0
        } else {
            dt
        };
        self.paused = match mode {
            Mode::Paused => self.paused + counted,
            _ => 0.0,
        };
        let to = target(mode, self.asleep());
        let ease = match self.ease {
            None => Ease {
                from: to,
                to,
                age: EASE,
            },
            Some(mut ease) => {
                ease.age += dt;
                if ease.to != to {
                    ease = Ease {
                        from: ease.light(),
                        to,
                        age: 0.0,
                    };
                }
                ease
            }
        };
        self.ease = Some(ease);
        ease.light()
    }

    /// Input: the pause's clock starts again. Whether it woke a long pause.
    pub fn touch(&mut self) -> bool {
        let woke = self.asleep();
        self.paused = 0.0;
        self.touched = true;
        woke
    }

    /// In `mode` as if that many seconds without input had passed, for a still: it has no history,
    /// so its light is taken at once.
    pub fn quiet_for(&mut self, seconds: f32, mode: Mode) -> Light {
        self.ease = None;
        self.paused = 0.0;
        self.touched = false;
        self.step(seconds, mode)
    }

    /// Whether the screen rests after a long pause.
    pub fn asleep(&self) -> bool {
        self.paused >= LONG_PAUSE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::Empty;

    const FRAME: f32 = 0.02;

    fn run(dim: &mut Dim, mode: Mode, secs: f32) -> Light {
        let mut light = dim.step(0.0, mode);
        for _ in 0..(secs / FRAME).round() as u32 {
            light = dim.step(FRAME, mode);
        }
        light
    }

    fn close(a: Light, b: Light) -> bool {
        let pairs = [
            (a.sky, b.sky),
            (a.floor, b.floor),
            (a.cover, b.cover),
            (a.text, b.text),
            (a.figure, b.figure),
            (a.sink, b.sink),
        ];
        pairs.iter().all(|(x, y)| (x - y).abs() < 1e-4)
    }

    /// The largest change of any part between two lights.
    fn change(a: Light, b: Light) -> f32 {
        [
            a.sky - b.sky,
            a.floor - b.floor,
            a.cover - b.cover,
            a.text - b.text,
            a.figure - b.figure,
            a.sink - b.sink,
        ]
        .iter()
        .fold(0.0_f32, |m, d| m.max(d.abs()))
    }

    fn times(light: Light, k: f32) -> Light {
        Light {
            sky: light.sky * k,
            floor: light.floor * k,
            cover: light.cover * k,
            text: light.text * k,
            figure: light.figure * k,
            sink: light.sink,
        }
    }

    #[test]
    fn each_state_settles_on_its_factors() {
        let cases = [
            (Mode::Playing, Light::FULL),
            (Mode::Paused, PAUSED),
            (Mode::Offline, OFFLINE),
            (Mode::Brand(Empty::Nothing), Light::FULL),
        ];
        for (mode, want) in cases {
            let mut dim = Dim::new();
            run(&mut dim, Mode::Playing, 1.0);
            assert!(close(run(&mut dim, mode, EASE), want), "{mode:?}");
        }
    }

    #[test]
    fn the_first_frame_takes_its_state_at_once() {
        assert!(close(Dim::new().step(0.0, Mode::Paused), PAUSED));
        assert!(close(Dim::new().step(0.0, Mode::Offline), OFFLINE));
    }

    #[test]
    fn a_change_takes_four_hundred_ms_without_a_jump() {
        let mut dim = Dim::new();
        let mut last = run(&mut dim, Mode::Playing, 1.0);
        let span = change(Light::FULL, OFFLINE);
        let bound = span * FRAME / EASE * 1.6;
        let steps = (EASE / FRAME).round() as u32;
        for i in 1..=steps {
            let light = dim.step(FRAME, Mode::Offline);
            assert!(change(light, last) <= bound, "frame {i}");
            if i == steps / 2 {
                assert!(light.cover < 1.0 && light.cover > OFFLINE.cover);
                assert!(light.sink > 0.0 && light.sink < OFFLINE.sink);
            }
            last = light;
        }
        // One frame more: twenty f32 steps of 0.02 s add up to a hair under `EASE`.
        assert!(close(dim.step(FRAME, Mode::Offline), OFFLINE));
    }

    #[test]
    fn a_new_target_starts_where_the_old_ease_stands() {
        let mut dim = Dim::new();
        run(&mut dim, Mode::Playing, 1.0);
        let mut last = dim.step(0.0, Mode::Playing);
        for _ in 0..((EASE / 2.0 / FRAME).round() as u32) {
            last = dim.step(FRAME, Mode::Paused);
        }
        let bound = change(Light::FULL, OFFLINE) * FRAME / EASE * 1.6;
        let next = dim.step(FRAME, Mode::Offline);
        assert!(change(next, last) <= bound, "{last:?} -> {next:?}");
        assert!(close(run(&mut dim, Mode::Offline, EASE), OFFLINE));
    }

    #[test]
    fn ten_minutes_of_pause_dim_the_whole_screen() {
        let mut dim = Dim::new();
        let before = run(&mut dim, Mode::Paused, LONG_PAUSE - 1.0);
        assert!(!dim.asleep());
        assert!(close(before, PAUSED));
        // A second of margin: 30 000 f32 steps of 0.02 s are not exactly 600 s.
        let after = run(&mut dim, Mode::Paused, 2.0 + EASE);
        assert!(dim.asleep());
        assert!(close(after, times(PAUSED, LONG_DIM)), "{after:?}");
    }

    #[test]
    fn a_touch_wakes_once_and_restarts_the_clock() {
        let mut dim = Dim::new();
        run(&mut dim, Mode::Paused, LONG_PAUSE + 1.0);
        assert!(dim.asleep());
        assert!(dim.touch());
        assert!(!dim.asleep());
        assert!(!dim.touch(), "awake: nothing to wake");
        assert!(close(run(&mut dim, Mode::Paused, EASE + FRAME), PAUSED));
        run(&mut dim, Mode::Paused, LONG_PAUSE - EASE - 2.0);
        assert!(!dim.asleep(), "counted from the touch");
        run(&mut dim, Mode::Paused, 3.0);
        assert!(dim.asleep());
    }

    #[test]
    fn the_time_before_a_touch_is_no_pause_without_input() {
        // Back from Home after eleven minutes: the window showed nothing meanwhile, so the frame
        // after the touch carries the whole absence.
        let mut dim = Dim::new();
        run(&mut dim, Mode::Paused, 1.0);
        dim.touch();
        dim.step(660.0, Mode::Paused);
        assert!(!dim.asleep());
        assert!(close(run(&mut dim, Mode::Paused, EASE), PAUSED));
        run(&mut dim, Mode::Paused, LONG_PAUSE + 1.0);
        assert!(dim.asleep(), "the clock runs again from the touch");
    }

    #[test]
    fn only_a_pause_counts() {
        let mut dim = Dim::new();
        run(&mut dim, Mode::Paused, 540.0);
        run(&mut dim, Mode::Playing, 1.0);
        run(&mut dim, Mode::Paused, 90.0);
        assert!(!dim.asleep(), "the pause began anew");
        let mut dim = Dim::new();
        let light = run(&mut dim, Mode::Offline, 660.0);
        assert!(!dim.asleep());
        assert!(close(light, OFFLINE));
    }

    #[test]
    fn the_lost_connection_sinks_the_cover_by_half() {
        assert_eq!(OFFLINE.sink, 0.5);
        assert_eq!(PAUSED.sink, 0.0);
        assert_eq!(Light::FULL.sink, 0.0);
    }
}
