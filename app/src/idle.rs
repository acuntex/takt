//! Idle and burn-in protection: after a while without input the cover and text block shrinks,
//! the screen dims, and the block hops to another place every few seconds. Pure; `main` feeds it
//! the input and `scene` draws the `Look`.

use std::time::{Duration, Instant};

use crate::motion::Bezier;

const OUT: Bezier = Bezier::new(0.2, 0.8, 0.2, 1.0);
const AFTER_PLAYING: Duration = Duration::from_secs(30);
const AFTER_OTHER: Duration = Duration::from_secs(15);
const SHRINK_MS: f32 = 600.0;
const SCALE: f32 = 0.62;
const DIM_MS: f32 = 1400.0;
const DIM: f32 = 0.45;
const LONG_IDLE_MS: f32 = 20.0 * 60.0 * 1000.0;
const LONG_DIM_MS: f32 = 10_000.0;
const LONG_DIM: f32 = 0.75;
const HOP_EVERY_MS: f32 = 9000.0;
const HOP_OUT_MS: f32 = 900.0;
const HOP_IN_MS: f32 = 1400.0;
const RETURN_MS: f32 = 1000.0;
/// Where the block rests after each hop, in order, from the centre of the screen.
const HOPS: [(f32, f32); 4] = [
    (-420.0, -220.0),
    (460.0, 200.0),
    (-440.0, 230.0),
    (420.0, -210.0),
];

/// How the cover and text block is drawn: about the centre of the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub scale: f32,
    pub dx: f32,
    pub dy: f32,
    pub alpha: f32,
    /// How dark the whole screen is meant to be, 0 to 1 (the larger of this and the state's own).
    pub dim: f32,
    /// 1 at rest, 0 when idle: the progress line and the dock.
    pub chrome: f32,
}

impl Look {
    pub const REST: Look = Look {
        scale: 1.0,
        dx: 0.0,
        dy: 0.0,
        alpha: 1.0,
        dim: 0.0,
        chrome: 1.0,
    };

    /// The black overlay's alpha that brings a screen already darkened by `own` to `self.dim`.
    pub fn overlay(&self, own: f32) -> f32 {
        if self.dim <= own {
            0.0
        } else {
            (self.dim - own) / (1.0 - own)
        }
    }

    fn lerp(self, to: Look, t: f32) -> Look {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Look {
            scale: mix(self.scale, to.scale),
            dx: mix(self.dx, to.dx),
            dy: mix(self.dy, to.dy),
            alpha: mix(self.alpha, to.alpha),
            dim: mix(self.dim, to.dim),
            chrome: mix(self.chrome, to.chrome),
        }
    }
}

/// The black overlay's alpha a layer dimmer (that wants `layer_dim`) adds on top of what idle's own
/// overlay already darkened, over a state already at `own`: stacked, the two reach `layer_dim`
/// exactly and never dip below the idle dimmer.
pub fn extra_overlay(layer_dim: f32, look: &Look, own: f32) -> f32 {
    let wanted = Look {
        dim: layer_dim,
        ..Look::REST
    }
    .overlay(own);
    let done = look.overlay(own);
    if wanted <= done {
        0.0
    } else {
        (wanted - done) / (1.0 - done)
    }
}

pub struct Idle {
    last_input: Instant,
    /// When idle began; `None` while awake.
    since: Option<Instant>,
    /// The look at the moment of waking and when it was, while it returns to rest.
    waking: Option<(Instant, Look)>,
}

impl Idle {
    pub fn new(now: Instant) -> Self {
        Self {
            last_input: now,
            since: None,
            waking: None,
        }
    }

    pub fn is_idle(&self) -> bool {
        self.since.is_some()
    }

    /// Input: restarts the timer and ends idle. Returns whether it was idle, so the caller can
    /// let a waking key do nothing else.
    pub fn touch(&mut self, now: Instant, playing: bool) -> bool {
        self.last_input = now;
        if self.since.is_none() {
            return false;
        }
        let from = self.look(now, playing);
        self.since = None;
        self.waking = Some((now, from));
        true
    }

    /// A layer is open (Settings): it counts as activity and idle does not start, and nothing
    /// returns from idle because it is not idle.
    pub fn hold(&mut self, now: Instant) {
        self.last_input = now;
    }

    /// Goes straight into idle now, as when a layer closes itself after its own timeout.
    pub fn start(&mut self, now: Instant) {
        self.last_input = now;
        self.since = Some(now);
        self.waking = None;
    }

    /// Time passing: begins idle after 30 s without input while playing, 15 s otherwise.
    pub fn update(&mut self, now: Instant, playing: bool) {
        let after = if playing { AFTER_PLAYING } else { AFTER_OTHER };
        if self.since.is_none() && now.saturating_duration_since(self.last_input) >= after {
            self.since = Some(self.last_input + after);
            self.waking = None;
        }
    }

    /// The look of the cover and text block at `now`.
    pub fn look(&self, now: Instant, playing: bool) -> Look {
        if let Some(since) = self.since {
            let ms = now.saturating_duration_since(since).as_secs_f32() * 1000.0;
            return Self::idle_look(ms, playing);
        }
        if let Some((at, from)) = self.waking {
            let ms = now.saturating_duration_since(at).as_secs_f32() * 1000.0;
            if ms >= RETURN_MS {
                return Look::REST;
            }
            // Position returns over 1 s; the rest (scale, dim, fade) over the shrink time.
            let quick = OUT.at(ms / SHRINK_MS);
            let slow = OUT.at(ms / RETURN_MS);
            let mut look = from.lerp(Look::REST, quick);
            look.dx = from.dx * (1.0 - slow);
            look.dy = from.dy * (1.0 - slow);
            return look;
        }
        Look::REST
    }

    fn idle_look(ms: f32, playing: bool) -> Look {
        let shrink = OUT.at(ms / SHRINK_MS);
        let mut dim = DIM * (ms / DIM_MS).clamp(0.0, 1.0);
        if !playing && ms >= LONG_IDLE_MS {
            let t = ((ms - LONG_IDLE_MS) / LONG_DIM_MS).clamp(0.0, 1.0);
            dim = DIM + (LONG_DIM - DIM) * t;
        }
        let (dx, dy, alpha) = Self::hop(ms);
        Look {
            scale: 1.0 + (SCALE - 1.0) * shrink,
            dx,
            dy,
            alpha,
            dim,
            chrome: 1.0 - shrink,
        }
    }

    /// The block's offset and opacity `ms` into idle: it rests, fades out, jumps while invisible
    /// and fades in at the next place, every 9 s.
    fn hop(ms: f32) -> (f32, f32, f32) {
        let k = (ms / HOP_EVERY_MS).floor() as usize;
        let into = ms - k as f32 * HOP_EVERY_MS;
        let at = |n: usize| {
            if n == 0 {
                (0.0, 0.0)
            } else {
                HOPS[(n - 1) % HOPS.len()]
            }
        };
        if k == 0 {
            return (0.0, 0.0, 1.0);
        }
        if into < HOP_OUT_MS {
            let (x, y) = at(k - 1);
            (x, y, 1.0 - into / HOP_OUT_MS)
        } else {
            let (x, y) = at(k);
            let alpha = ((into - HOP_OUT_MS) / HOP_IN_MS).clamp(0.0, 1.0);
            (x, y, alpha)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(base: Instant, secs: f32) -> Instant {
        base + Duration::from_secs_f32(secs)
    }

    #[test]
    fn holding_keeps_idle_from_starting_while_a_layer_is_open() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.hold(s(t0, 20.0));
        idle.update(s(t0, 40.0), true);
        assert!(!idle.is_idle(), "30 s count from the last hold");
        idle.update(s(t0, 51.0), true);
        assert!(idle.is_idle());
    }

    #[test]
    fn starting_goes_straight_into_idle_from_now() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.start(s(t0, 5.0));
        assert!(idle.is_idle());
        assert_eq!(idle.look(s(t0, 5.0), true).dim, 0.0);
        assert!((idle.look(s(t0, 7.0), true).dim - 0.45).abs() < 1e-4);
    }

    #[test]
    fn the_layer_dimmer_adds_only_what_idle_has_not_darkened_yet() {
        let rest = Look::REST;
        let idle_half = Look {
            dim: 0.2,
            ..Look::REST
        };
        // The layer wants 0.45 over a state that is already 0.0: the plain overlay.
        let plain = extra_overlay(0.45, &rest, 0.0);
        assert!((plain - 0.45).abs() < 1e-6);
        // Idle has darkened to 0.2 already: stacked, the two reach exactly 0.45.
        let extra = extra_overlay(0.45, &idle_half, 0.0);
        let stacked = 1.0 - (1.0 - idle_half.overlay(0.0)) * (1.0 - extra);
        assert!((stacked - 0.45).abs() < 1e-5, "{stacked}");
        // Idle already darker than the layer: no dip, nothing added.
        let dark = Look {
            dim: 0.6,
            ..Look::REST
        };
        assert_eq!(extra_overlay(0.45, &dark, 0.0), 0.0);
        assert_eq!(extra_overlay(0.0, &rest, 0.0), 0.0);
    }

    #[test]
    fn idle_begins_after_30_seconds_playing_and_15_otherwise() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 29.9), true);
        assert!(!idle.is_idle());
        idle.update(s(t0, 30.0), true);
        assert!(idle.is_idle());
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 14.9), false);
        assert!(!idle.is_idle());
        idle.update(s(t0, 15.0), false);
        assert!(idle.is_idle());
    }

    #[test]
    fn idle_shrinks_dims_and_removes_the_chrome() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 30.0), true);
        let early = idle.look(s(t0, 30.0), true);
        assert_eq!((early.scale, early.dim, early.chrome), (1.0, 0.0, 1.0));
        let look = idle.look(s(t0, 32.0), true);
        assert!(
            (look.scale - 0.62).abs() < 1e-3,
            "after 600 ms: {}",
            look.scale
        );
        assert!((look.dim - 0.45).abs() < 1e-3, "after 1.4 s: {}", look.dim);
        assert!(look.chrome < 0.01);
        assert_eq!((look.dx, look.dy, look.alpha), (0.0, 0.0, 1.0));
    }

    #[test]
    fn the_block_hops_every_nine_seconds_through_the_four_places() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 15.0), false);
        let at = |idle: &Idle, ms: f32| idle.look(s(t0, 15.0 + ms / 1000.0), false);
        assert_eq!(
            (at(&idle, 8_900.0).dx, at(&idle, 8_900.0).alpha),
            (0.0, 1.0)
        );
        let fading = at(&idle, 9_450.0);
        assert!(
            (fading.alpha - 0.5).abs() < 0.01 && fading.dx == 0.0,
            "fades out in place"
        );
        let invisible = at(&idle, 9_900.0);
        assert!(invisible.alpha < 0.01);
        assert_eq!(
            (invisible.dx, invisible.dy),
            (-420.0, -220.0),
            "jumps while invisible"
        );
        assert_eq!(at(&idle, 11_400.0).alpha, 1.0);
        assert_eq!(
            (at(&idle, 18_000.0 + 1_000.0).dx, at(&idle, 19_000.0).dy),
            (460.0, 200.0)
        );
        assert_eq!(at(&idle, 27_000.0 + 1_000.0).dx, -440.0);
        assert_eq!(at(&idle, 36_000.0 + 1_000.0).dx, 420.0);
        assert_eq!(at(&idle, 45_000.0 + 1_000.0).dx, -420.0, "and round again");
    }

    #[test]
    fn every_place_has_its_own_offset_and_the_block_fades_back_in_gradually() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 15.0), false);
        let at = |ms: f32| idle.look(s(t0, 15.0 + ms / 1000.0), false);
        let places = [
            (-420.0, -220.0),
            (460.0, 200.0),
            (-440.0, 230.0),
            (420.0, -210.0),
        ];
        for (n, place) in places.into_iter().enumerate() {
            let look = at((n + 1) as f32 * 9_000.0 + 1_000.0);
            assert_eq!((look.dx, look.dy), place, "hop {}", n + 1);
        }
        // 700 ms into the fade-in, which takes 1.4 s after the 0.9 s fade-out.
        let mid = at(9_000.0 + 900.0 + 700.0);
        assert!((mid.alpha - 0.5).abs() < 0.01, "{}", mid.alpha);
    }

    #[test]
    fn the_shrink_and_the_dim_are_under_way_a_third_of_a_second_in() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 30.0), true);
        let look = idle.look(s(t0, 30.3), true);
        let shrink = OUT.at(300.0 / 600.0);
        assert!((look.scale - (1.0 + (0.62 - 1.0) * shrink)).abs() < 1e-3);
        assert!(
            (look.dim - 0.45 * (300.0 / 1400.0)).abs() < 1e-3,
            "{}",
            look.dim
        );
        assert!((look.chrome - (1.0 - shrink)).abs() < 1e-3);
    }

    #[test]
    fn waking_in_a_hopped_place_brings_the_block_home_over_a_second() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 30.0), true);
        let t = s(t0, 30.0 + 9.0 + 3.0);
        let from = idle.look(t, true);
        assert_eq!((from.dx, from.dy), (-420.0, -220.0));
        assert!(idle.touch(t, true));
        let mid = idle.look(s(t, 0.3), true);
        let slow = OUT.at(0.3 / 1.0);
        let quick = OUT.at(300.0 / 600.0);
        assert!((mid.dx - from.dx * (1.0 - slow)).abs() < 1e-2, "{}", mid.dx);
        assert!((mid.dy - from.dy * (1.0 - slow)).abs() < 1e-2, "{}", mid.dy);
        assert!((mid.scale - (from.scale + (1.0 - from.scale) * quick)).abs() < 1e-3);
    }

    #[test]
    fn long_idle_without_playback_dims_to_three_quarters() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 15.0), false);
        let base = 15.0 + 20.0 * 60.0;
        assert!((idle.look(s(t0, base - 1.0), false).dim - 0.45).abs() < 1e-3);
        assert!((idle.look(s(t0, base + 5.0), false).dim - 0.60).abs() < 0.01);
        assert!((idle.look(s(t0, base + 10.0), false).dim - 0.75).abs() < 1e-3);
        assert!(
            (idle.look(s(t0, base + 60.0), true).dim - 0.45).abs() < 1e-3,
            "not while playing"
        );
    }

    #[test]
    fn input_wakes_and_the_look_returns_over_a_second() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        assert!(!idle.touch(s(t0, 1.0), true), "awake: nothing to swallow");
        idle.update(s(t0, 31.0), true);
        let t = s(t0, 50.0);
        let before = idle.look(t, true);
        assert!(idle.touch(t, true), "it was idle");
        assert!(!idle.is_idle());
        let start = idle.look(t, true);
        assert!((start.scale - before.scale).abs() < 1e-3);
        let mid = idle.look(s(t, 0.3), true);
        assert!(mid.scale > start.scale && mid.scale < 1.0);
        assert_eq!(idle.look(s(t, 1.0), true), Look::REST);
        // The timer restarted from the wake.
        idle.update(s(t, 29.0), true);
        assert!(!idle.is_idle());
        idle.update(s(t, 30.0), true);
        assert!(idle.is_idle());
    }

    #[test]
    fn the_overlay_brings_the_screen_up_to_the_larger_of_the_two_dims() {
        let look = Look {
            dim: 0.45,
            ..Look::REST
        };
        assert_eq!(look.overlay(0.0), 0.45);
        assert_eq!(look.overlay(0.55), 0.0, "offline is darker already");
        let o = look.overlay(0.22);
        assert!((1.0 - (1.0 - 0.22) * (1.0 - o) - 0.45).abs() < 1e-4);
    }
}
