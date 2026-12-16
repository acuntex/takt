//! The focus and the press of a button: their times and the scale they give.

use std::time::Instant;

use crate::anim::{Curve, Tween};

/// The focus comes in over this long.
pub const FOCUS_MS: f32 = 160.0;
/// A press comes in over this long, and goes out over this.
const PRESS_IN_MS: f32 = 80.0;
const PRESS_OUT_MS: f32 = 180.0;

/// The scale of a control: focus grows it by `grow` (0.08 for the circles, 0.06 for the pill), a
/// held button shrinks it to 0.96 instead.
pub fn button_scale(focused: f32, pressed: f32, grow: f32) -> f32 {
    let at_focus = 1.0 + grow * focused;
    at_focus + (0.96 - at_focus) * pressed
}

/// How focused and how held one control is, each 0 to 1.
#[derive(Clone, Copy)]
pub struct Feel {
    focus: Tween,
    press: Tween,
}

impl Feel {
    /// Neither focused nor held.
    pub fn new(now: Instant) -> Self {
        let rest = Tween::new(0.0, 1.0, now);
        Self {
            focus: rest,
            press: rest,
        }
    }

    /// Aims both tweens; `focus_ms` is [`FOCUS_MS`] but for the dock.
    pub fn set(&mut self, now: Instant, focused: bool, held: bool, focus_ms: f32) {
        self.focus
            .set(now, f32::from(u8::from(focused)), focus_ms, Curve::Out);
        if held {
            self.press.set(now, 1.0, PRESS_IN_MS, Curve::Lin);
        } else {
            self.press.set(now, 0.0, PRESS_OUT_MS, Curve::Out);
        }
    }

    pub fn focused(&self, now: Instant) -> f32 {
        self.focus.value(now)
    }

    pub fn held(&self, now: Instant) -> f32 {
        self.press.value(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn ms(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn a_new_feel_rests() {
        let t0 = Instant::now();
        let mut feel = Feel::new(t0);
        assert_eq!((feel.focused(t0), feel.held(t0)), (0.0, 0.0));
        // Told the same every frame, a control that was never focused stays where it was.
        feel.set(ms(t0, 16), false, false, FOCUS_MS);
        assert_eq!(
            (feel.focused(ms(t0, 32)), feel.held(ms(t0, 32))),
            (0.0, 0.0)
        );
    }

    #[test]
    fn focus_takes_its_time() {
        let t0 = Instant::now();
        let mut feel = Feel::new(t0);
        feel.set(t0, true, false, FOCUS_MS);
        assert_eq!(feel.focused(ms(t0, 80)), Curve::Out.at(0.5));
        assert!(feel.focused(ms(t0, 80)) > 0.5 && feel.focused(ms(t0, 80)) < 1.0);
        assert!(feel.focused(ms(t0, 159)) < 1.0);
        assert_eq!(feel.focused(ms(t0, 160)), 1.0);
        assert_eq!(feel.held(ms(t0, 80)), 0.0, "focus is not a press");
        // And leaves in the same time.
        feel.set(ms(t0, 200), false, false, FOCUS_MS);
        assert!(feel.focused(ms(t0, 359)) > 0.0);
        assert_eq!(feel.focused(ms(t0, 360)), 0.0);
        // A slower control is told so.
        let mut slow = Feel::new(t0);
        slow.set(t0, true, false, 180.0);
        assert!(slow.focused(ms(t0, 160)) < 1.0);
        assert_eq!(slow.focused(ms(t0, 180)), 1.0);
    }

    #[test]
    fn a_press_goes_in_fast_and_out_slowly() {
        let t0 = Instant::now();
        let mut feel = Feel::new(t0);
        feel.set(t0, false, true, FOCUS_MS);
        assert_eq!(feel.held(ms(t0, 40)), 0.5, "linear");
        assert!(feel.held(ms(t0, 79)) < 1.0);
        assert_eq!(feel.held(ms(t0, 80)), 1.0);
        assert_eq!(feel.focused(ms(t0, 80)), 0.0, "a press is not the focus");
        feel.set(ms(t0, 100), false, false, FOCUS_MS);
        assert_eq!(feel.held(ms(t0, 190)), 1.0 - Curve::Out.at(0.5));
        assert!(feel.held(ms(t0, 279)) > 0.0);
        assert_eq!(feel.held(ms(t0, 280)), 0.0);
    }

    #[test]
    fn setting_the_same_again_changes_nothing() {
        let t0 = Instant::now();
        let mut feel = Feel::new(t0);
        feel.set(t0, true, true, FOCUS_MS);
        feel.set(ms(t0, 40), true, true, FOCUS_MS);
        assert_eq!(feel.focused(ms(t0, 80)), Curve::Out.at(0.5));
        assert_eq!(feel.focused(ms(t0, 160)), 1.0);
        assert_eq!(feel.held(ms(t0, 80)), 1.0);
    }

    #[test]
    fn a_button_grows_with_focus_and_shrinks_while_held() {
        assert_eq!(button_scale(0.0, 0.0, 0.08), 1.0);
        assert!((button_scale(1.0, 0.0, 0.08) - 1.08).abs() < 1e-6);
        assert!((button_scale(1.0, 1.0, 0.08) - 0.96).abs() < 1e-6);
        assert!(
            (button_scale(1.0, 0.0, 0.06) - 1.06).abs() < 1e-6,
            "the pill grows less"
        );
        let half = button_scale(0.5, 0.0, 0.08);
        assert!(
            half > 1.0 && half < 1.08,
            "in between while the focus fades"
        );
    }
}
