//! The TV volume chip: when it shows. Pure; the drawing is `volume_draw`.
//!
//! The chip appears for 1.5 s after each volume or mute change the daemon reports; it comes in
//! over 250 ms and leaves over 200 ms (S 8.3). The first report after the app starts or the link
//! comes back only records the level: nothing changed, so nothing shows. Without a level there is
//! no chip at all. The app never changes the volume.

use std::time::{Duration, Instant};

use crate::anim::{Curve, Tween};

const HOLD: Duration = Duration::from_millis(1500);
const IN_MS: f32 = crate::plane::controls::IN_MS;
const OUT_MS: f32 = crate::plane::controls::OUT_MS;

pub struct Chip {
    /// The last level and mute state seen; `None` before the first report or after a lost link.
    seen: Option<(u8, bool)>,
    /// The status count when the link was lost: a report still carrying it is the old one the screen
    /// held while offline, not news.
    stale_seq: Option<u64>,
    /// How long the chip stays: until this, then it leaves.
    hold_until: Option<Instant>,
    fade: Tween,
}

impl Chip {
    pub fn new(now: Instant) -> Self {
        Self {
            seen: None,
            stale_seq: None,
            hold_until: None,
            fade: Tween::new(0.0, 1.0, now),
        }
    }

    /// What the daemon reports now: `reachable` is whether it answers at all, `volume` the TV's level
    /// when it has reported one.
    ///
    /// `seq` counts the statuses received; after a lost link the report held from before it (the same
    /// `seq`) is ignored, so the first fresh one is the first report and not a change.
    pub fn observe(
        &mut self,
        (volume, muted): (Option<u8>, bool),
        reachable: bool,
        seq: u64,
        now: Instant,
    ) {
        if !reachable {
            self.seen = None;
            self.stale_seq = Some(seq);
            return;
        }
        if self.stale_seq == Some(seq) {
            return;
        }
        self.stale_seq = None;
        let Some(level) = volume else {
            // No level (yet, or an external speaker rules): no chip, and forget, so the next
            // report is not a change.
            *self = Self::new(now);
            return;
        };
        let current = (level, muted);
        if let Some(old) = self.seen.replace(current) {
            if old != current {
                self.hold_until = Some(now + HOLD);
                self.fade.set(now, 1.0, IN_MS, Curve::Out);
            }
        }
    }

    /// Time passing: after the hold the chip starts to leave.
    pub fn update(&mut self, now: Instant) {
        if self.hold_until.is_some_and(|until| now >= until) {
            self.hold_until = None;
            self.fade.set(now, 0.0, OUT_MS, Curve::CoverOut);
        }
    }

    /// 0 hidden, 1 fully shown.
    pub fn amount(&self, now: Instant) -> f32 {
        self.fade.value(now)
    }

    /// The level and mute state to draw, once one has been seen.
    pub fn shown(&self) -> Option<(u8, bool)> {
        self.seen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    #[test]
    fn the_first_report_does_not_show_the_chip() {
        let t0 = Instant::now();
        let mut chip = Chip::new(t0);
        chip.observe((Some(30), false), true, 1, t0);
        chip.update(at(t0, 100));
        assert_eq!(chip.amount(at(t0, 100)), 0.0);
        assert_eq!(chip.shown(), Some((30, false)));
    }

    #[test]
    fn a_change_comes_in_over_250_ms_holds_1500_ms_and_leaves_over_200_ms() {
        let t0 = Instant::now();
        let mut chip = Chip::new(t0);
        chip.observe((Some(30), false), true, 1, t0);
        chip.observe((Some(31), false), true, 1, at(t0, 1000));
        let mid = chip.amount(at(t0, 1125));
        assert!(mid > 0.0 && mid < 1.0, "{mid}");
        assert!((chip.amount(at(t0, 1300)) - 1.0).abs() < 1e-4);
        chip.update(at(t0, 2400));
        assert!(
            (chip.amount(at(t0, 2400)) - 1.0).abs() < 1e-4,
            "held until 1.5 s after the change"
        );
        assert!(
            (chip.amount(at(t0, 2450)) - 1.0).abs() < 1e-4,
            "no fade has begun before the hold is over"
        );
        chip.update(at(t0, 2500));
        let fading = chip.amount(at(t0, 2600));
        assert!(fading > 0.5 && fading < 1.0, "accelerating: {fading}");
        assert!(chip.amount(at(t0, 2699)) > 0.0);
        assert_eq!(chip.amount(at(t0, 2700)), 0.0);
    }

    #[test]
    fn each_change_extends_the_hold() {
        let t0 = Instant::now();
        let mut chip = Chip::new(t0);
        chip.observe((Some(30), false), true, 1, t0);
        chip.observe((Some(31), false), true, 1, at(t0, 100));
        chip.observe((Some(32), false), true, 1, at(t0, 1400));
        chip.update(at(t0, 2600));
        assert!(
            (chip.amount(at(t0, 2600)) - 1.0).abs() < 1e-4,
            "1.5 s from the last change at 1400"
        );
        chip.update(at(t0, 2950));
        assert!(chip.amount(at(t0, 3300)) < 1.0);
    }

    #[test]
    fn muting_and_unmuting_are_changes() {
        let t0 = Instant::now();
        let mut chip = Chip::new(t0);
        chip.observe((Some(30), false), true, 1, t0);
        chip.observe((Some(30), true), true, 1, at(t0, 500));
        assert!((chip.amount(at(t0, 900)) - 1.0).abs() < 1e-4);
        assert_eq!(chip.shown(), Some((30, true)));
    }

    #[test]
    fn the_same_report_again_changes_nothing() {
        let t0 = Instant::now();
        let mut chip = Chip::new(t0);
        chip.observe((Some(30), false), true, 1, t0);
        chip.observe((Some(30), false), true, 1, at(t0, 400));
        assert_eq!(chip.amount(at(t0, 700)), 0.0);
    }

    #[test]
    fn a_lost_link_forgets_so_the_first_report_after_it_is_not_a_change() {
        let t0 = Instant::now();
        let mut chip = Chip::new(t0);
        chip.observe((Some(30), false), true, 1, t0);
        chip.observe((Some(30), false), false, 1, at(t0, 100));
        // Back online with the status held from before: ignored. The first fresh one only records.
        chip.observe((Some(30), false), true, 1, at(t0, 4000));
        assert_eq!(chip.shown(), None);
        chip.observe((Some(55), false), true, 2, at(t0, 5000));
        assert_eq!(
            chip.amount(at(t0, 5300)),
            0.0,
            "a different level after reconnecting is only recorded"
        );
        assert_eq!(chip.shown(), Some((55, false)));
        chip.observe((Some(56), false), true, 3, at(t0, 6000));
        assert!(
            chip.amount(at(t0, 6300)) > 0.9,
            "after that, changes show again"
        );
    }

    #[test]
    fn losing_the_level_takes_the_chip_away_and_the_next_report_does_not_bring_it_back() {
        let t0 = Instant::now();
        let mut chip = Chip::new(t0);
        chip.observe((Some(30), false), true, 1, t0);
        chip.observe((Some(31), false), true, 2, at(t0, 100));
        chip.observe((None, true), true, 3, at(t0, 600));
        assert_eq!(chip.shown(), None);
        // The level is back while the old chip would still be up: recorded, not shown.
        chip.observe((Some(31), false), true, 4, at(t0, 700));
        assert_eq!(chip.amount(at(t0, 1000)), 0.0);
    }

    #[test]
    fn no_level_yet_shows_nothing() {
        let t0 = Instant::now();
        let mut chip = Chip::new(t0);
        chip.observe((None, false), true, 1, t0);
        assert_eq!(chip.shown(), None);
    }
}
