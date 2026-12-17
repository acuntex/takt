//! The splash: the figure's start on the stage (design S 8.1, figure document 10.1). The logo
//! stands where the OS splash showed it, the hand rises, hangs, falls and lands, a neon line shoots
//! from the bar to the edges, the floor drops in, the sky's dots open from the figure and the whole
//! stage sinks to its place. Pure: a clock and what stands where at its time; the hand's way is in
//! units of the logo's frame, the rest in px.

use super::hand::{smooth, Point, AXIS, CROSSING, ICTUS, TOP};
use super::layout::{Layout, CENTRE, PLANE};
use crate::draw::{Rect, HEIGHT};

/// The plane's y in frame 0: the bar's top edge of the OS splash's logo.
pub const START_PLANE: f32 = 430.0;
/// Seconds from the moment the logo starts to move: the hand is at the top, starts to fall, lands,
/// rises again, and the splash is over.
pub const RISE: f32 = 0.6;
pub const HANG: f32 = 0.8;
pub const LANDS: f32 = 1.1;
pub const LIFTS: f32 = 1.22;
pub const ENDS: f32 = 1.8;
/// Seconds the bar takes from the logo's tilt to level.
pub const LEVELS: f32 = 0.6;
/// The neon line on the plane: it goes at this time, grows this long from the bar's ends to past the
/// screen's edges (half widths in px) and is this high.
pub const LINE_ENDS: f32 = 1.25;
pub const LINE_GROWS: f32 = 0.25;
pub const LINE_HALF: (f32, f32) = (150.0, 1000.0);
pub const LINE_HIGH: f32 = 6.0;
/// The floor drops in from this time, this long.
pub const FLOOR_FROM: f32 = 1.3;
pub const FLOOR_DROPS: f32 = 0.4;
/// How fast the front that opens the sky's dots runs, in px a second.
pub const FRONT: f32 = 1500.0;

/// The splash's clock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Splash {
    /// Seconds since the logo started to move.
    u: f32,
}

/// From 0 to 1, fast at first and slowing to the end.
fn ease_out(x: f32) -> f32 {
    1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3)
}

impl Splash {
    /// Frame 0.
    pub fn new() -> Self {
        Self { u: 0.0 }
    }

    /// `dt` seconds on.
    pub fn step(&mut self, dt: f32) {
        self.u = (self.u + dt.max(0.0)).min(ENDS);
    }

    /// Straight to its end.
    pub fn skip(&mut self) {
        self.u = ENDS;
    }

    /// The hand has landed.
    pub fn landed(&self) -> bool {
        self.u >= LANDS
    }

    pub fn over(&self) -> bool {
        self.u >= ENDS
    }

    /// Where the stage stands, given where it would stand without the splash.
    pub fn layout(&self, drift: Layout) -> Layout {
        if self.over() {
            return drift;
        }
        let share = smooth((self.u - LIFTS) / (ENDS - LIFTS));
        let plane = START_PLANE + (drift.plane() - START_PLANE) * share;
        Layout {
            dx: drift.dx * share,
            dy: plane - PLANE,
        }
    }

    /// Half the width of the line and of the floor around the figure's axis, in px.
    fn half(&self) -> f32 {
        let grown = ease_out((self.u - LANDS) / LINE_GROWS);
        LINE_HALF.0 + (LINE_HALF.1 - LINE_HALF.0) * grown
    }

    /// The neon line on the plane, while it shows.
    pub fn line(&self, layout: Layout) -> Option<Rect> {
        (LANDS..LINE_ENDS).contains(&self.u).then(|| {
            let half = self.half();
            Rect {
                x: layout.x(CENTRE) - half,
                y: layout.plane(),
                w: 2.0 * half,
                h: LINE_HIGH,
            }
        })
    }

    /// The floor as far as it has dropped in.
    pub fn floor(&self, layout: Layout) -> Option<Rect> {
        (self.u >= FLOOR_FROM).then(|| {
            let half = self.half();
            let deep = HEIGHT as f32 - layout.plane();
            Rect {
                x: layout.x(CENTRE) - half,
                y: layout.plane(),
                w: 2.0 * half,
                h: deep * smooth((self.u - FLOOR_FROM) / FLOOR_DROPS),
            }
        })
    }

    /// How far from the figure's axis on the plane the sky's dots are open, in px.
    pub fn front(&self) -> f32 {
        if self.over() {
            f32::INFINITY
        } else {
            FRONT * (self.u - LANDS).max(0.0)
        }
    }
}

/// The hand at `u`, in units of the logo's frame: up out of the crossing, a moment at the top, the
/// fall onto the plane, and up again to the top point of its waiting circle.
pub fn path(u: f32) -> Point {
    let up = |from: f32, to: f32, share: f32| from + (to - from) * (1.0 - (1.0 - share).powi(2));
    let y = if u < RISE {
        up(CROSSING.1, TOP, u.max(0.0) / RISE)
    } else if u < HANG {
        TOP
    } else if u < LANDS {
        TOP + (ICTUS - TOP) * ((u - HANG) / (LANDS - HANG)).powi(2)
    } else if u < LIFTS {
        ICTUS
    } else {
        up(ICTUS, TOP + 1.0, ((u - LIFTS) / (ENDS - LIFTS)).min(1.0))
    };
    (AXIS, y)
}

/// Whether the hand falls onto the plane at `u`: that part of its ribbon is neon.
pub fn falls(u: f32) -> bool {
    (HANG..LIFTS).contains(&u)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::WIDTH;
    use crate::plane::hand::{AXIS, CROSSING, ICTUS, TOP};
    use crate::plane::layout::CENTRE;

    fn at(u: f32) -> Splash {
        let mut splash = Splash::new();
        splash.step(u);
        splash
    }

    fn drift() -> Layout {
        Layout { dx: 21.0, dy: -9.0 }
    }

    #[test]
    fn frame_zero_stands_on_the_start_plane() {
        let splash = Splash::new();
        let layout = splash.layout(Layout::at(37.0));
        assert_eq!(layout.plane(), START_PLANE);
        assert_eq!(layout.dx, 0.0);
        assert_eq!(splash.line(layout), None);
        assert_eq!(splash.floor(layout), None);
        assert_eq!(splash.front(), 0.0);
        assert!(!splash.landed() && !splash.over());
    }

    #[test]
    fn the_stage_sinks_to_its_place_with_the_drift() {
        assert_eq!(at(LIFTS).layout(drift()).plane(), START_PLANE);
        let end = at(ENDS).layout(drift());
        assert_eq!(end.plane(), drift().plane());
        assert_eq!(end.dx, drift().dx);
        let mut last = START_PLANE;
        for i in 1..=58 {
            let plane = at(LIFTS + i as f32 / 100.0).layout(drift()).plane();
            assert!(plane >= last, "{plane} after {last}");
            last = plane;
        }
    }

    #[test]
    fn the_line_shoots_out_and_goes() {
        let layout = Layout { dx: 0.0, dy: 0.0 };
        assert_eq!(at(LANDS - 0.01).line(at(LANDS - 0.01).layout(layout)), None);
        let first = at(LANDS);
        let line = first
            .line(first.layout(layout))
            .expect("a line at the landing");
        assert_eq!(line.w, 2.0 * LINE_HALF.0);
        assert_eq!(line.x + line.w / 2.0, CENTRE);
        assert_eq!(line.y, START_PLANE);
        assert_eq!(line.h, LINE_HIGH);
        let later = at(LANDS + LINE_GROWS / 2.0);
        let wider = later.line(later.layout(layout)).expect("still a line");
        assert!(wider.w > line.w);
        let gone = at(LINE_ENDS);
        assert_eq!(gone.line(gone.layout(layout)), None);
    }

    #[test]
    fn the_floor_drops_from_the_plane() {
        let layout = Layout { dx: 0.0, dy: 0.0 };
        let before = at(FLOOR_FROM - 0.01);
        assert_eq!(before.floor(before.layout(layout)), None);
        let mut last = 0.0;
        for i in 1..=40 {
            let splash = at(FLOOR_FROM + i as f32 / 100.0);
            let placed = splash.layout(layout);
            let floor = splash.floor(placed).expect("a floor");
            assert_eq!(floor.y, placed.plane());
            // The plane still sinks: its lower edge is what only ever comes down.
            assert!(floor.y + floor.h >= last);
            assert_eq!(floor.x + floor.w / 2.0, placed.x(CENTRE));
            assert!(floor.w >= 2.0 * LINE_HALF.0);
            last = floor.y + floor.h;
        }
        let wide = at(LANDS + LINE_GROWS);
        let floor = wide.floor(wide.layout(drift())).expect("a floor");
        assert!(floor.x <= 0.0 && floor.x + floor.w >= WIDTH as f32);
        let dropped = at(FLOOR_FROM + FLOOR_DROPS);
        let placed = dropped.layout(layout);
        let floor = dropped.floor(placed).expect("a floor");
        assert_eq!(floor.y + floor.h, HEIGHT as f32);
    }

    #[test]
    fn the_front_runs_at_its_speed() {
        assert_eq!(at(LANDS - 0.01).front(), 0.0);
        assert!((at(LANDS + 0.5).front() - FRONT * 0.5).abs() < 0.01);
        assert_eq!(at(ENDS).front(), f32::INFINITY);
    }

    #[test]
    fn the_path_meets_its_points() {
        assert_eq!(path(0.0), CROSSING);
        assert_eq!(path(RISE), (AXIS, TOP));
        assert_eq!(path(HANG), (AXIS, TOP));
        assert_eq!(path(LANDS), (AXIS, ICTUS));
        assert_eq!(path(ENDS), (AXIS, TOP + 1.0));
        let mut last = path(0.0);
        for ms in 1..=1800 {
            let next = path(ms as f32 / 1000.0);
            let step = (next.0 - last.0).hypot(next.1 - last.1);
            assert!(step < 0.35, "a jump of {step} at {ms} ms");
            last = next;
        }
    }

    #[test]
    fn only_the_fall_is_neon() {
        assert!(!falls(HANG - 0.01));
        assert!(falls(HANG + 0.01) && falls(LANDS + 0.1));
        assert!(!falls(LIFTS));
    }

    #[test]
    fn a_skip_ends_it() {
        let mut splash = Splash::new();
        splash.step(0.3);
        splash.skip();
        assert!(splash.over() && splash.landed());
        assert_eq!(splash.layout(drift()), drift());
    }

    #[test]
    fn a_long_frame_ends_in_the_same_state() {
        let layout = drift();
        let (mut long, mut short) = (Splash::new(), Splash::new());
        long.step(1.5);
        for _ in 0..75 {
            short.step(0.02);
        }
        let (a, b) = (long.layout(layout), short.layout(layout));
        assert!((a.plane() - b.plane()).abs() < 0.01);
        assert_eq!(long.line(a).is_some(), short.line(b).is_some());
        let (fa, fb) = (
            long.floor(a).expect("floor"),
            short.floor(b).expect("floor"),
        );
        assert!((fa.h - fb.h).abs() < 0.01);
        assert!((long.front() - short.front()).abs() < 0.01);
    }

    #[test]
    fn the_stage_is_half_way_down_half_way_through() {
        let drift = Layout::at(0.0);
        let splash = Splash {
            u: (LIFTS + ENDS) / 2.0,
        };
        let half = START_PLANE + (drift.plane() - START_PLANE) * smooth(0.5);
        assert!((splash.layout(drift).plane() - half).abs() < 1e-3);
    }

    #[test]
    fn line_and_floor_grow_on_their_own_clocks() {
        let layout = Layout::at(0.0);
        let at = |u: f32| Splash { u };
        let u = LANDS + LINE_GROWS / 2.0;
        let half = LINE_HALF.0 + (LINE_HALF.1 - LINE_HALF.0) * ease_out(0.5);
        let line = at(u).line(layout).expect("the line");
        assert!((line.w - 2.0 * half).abs() < 1e-3, "{}", line.w);
        let u = FLOOR_FROM + FLOOR_DROPS / 2.0;
        let deep = HEIGHT as f32 - layout.plane();
        let floor = at(u).floor(layout).expect("the floor");
        assert!((floor.h - deep * smooth(0.5)).abs() < 1e-3, "{}", floor.h);
    }
}
