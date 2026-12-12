//! Idle and burn-in protection: after a while without input the cover and text block shrinks,
//! the screen dims, and the block hops to another place every few seconds. Pure; `main` feeds it
//! the input and `scene` draws the `Look`.

use std::time::{Duration, Instant};

use crate::motion::{Bezier, EASE_IN_OUT};

const OUT: Bezier = Bezier::new(0.2, 0.8, 0.2, 1.0);
const AFTER_PLAYING: Duration = Duration::from_secs(30);
const AFTER_OTHER: Duration = Duration::from_secs(15);
const SHRINK_MS: f32 = 600.0;
const SCALE: f32 = 0.62;
const DIM_MS: f32 = 1400.0;
const COVER_PLAYING: f32 = 0.85;
const COVER_SETTLE_MS: f32 = 1200.0;
const COVER_LONG: f32 = 0.70;
const COVER_LONG_AFTER_MS: f32 = 30.0 * 60.0 * 1000.0;
const COVER_LONG_MS: f32 = 10.0 * 60.0 * 1000.0;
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

/// What the screen shows while idle: it decides the dim and the cover's luminance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Playing,
    Paused,
    Offline,
    /// Connecting, Waiting, Nothing playing and Error.
    Empty,
}

impl Kind {
    pub fn of(view: &crate::screen::View) -> Self {
        use crate::screen::Mode;
        match view.mode {
            Mode::Playing => Kind::Playing,
            Mode::Paused => Kind::Paused,
            Mode::Offline => Kind::Offline,
            Mode::Brand(_) => Kind::Empty,
        }
    }

    /// How dark the idle screen is: playing is not dimmed at all, its cover rests instead.
    fn dim(self) -> f32 {
        match self {
            Kind::Playing => 0.0,
            Kind::Paused | Kind::Empty => 0.45,
            Kind::Offline => 0.55,
        }
    }
}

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
    /// The cover's luminance: 1 at rest, 0.85 while a playing screen idles, down to 0.70 after
    /// 30 minutes (it never dims the screen, so nothing static stays bright).
    pub cover_lum: f32,
}

impl Look {
    pub const REST: Look = Look {
        scale: 1.0,
        dx: 0.0,
        dy: 0.0,
        alpha: 1.0,
        dim: 0.0,
        chrome: 1.0,
        cover_lum: 1.0,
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
            cover_lum: mix(self.cover_lum, to.cover_lum),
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
    /// The dim's tween: from where, to what, since when.
    dim: (f32, f32, Instant),
    /// The earliest the long-idle deepening may count from: when idle began, or when the screen
    /// left playing late in a long idle.
    deep_from: Instant,
    kind: Kind,
}

impl Idle {
    pub fn new(now: Instant) -> Self {
        Self {
            last_input: now,
            since: None,
            waking: None,
            dim: (0.0, 0.0, now),
            deep_from: now,
            kind: Kind::Playing,
        }
    }

    pub fn is_idle(&self) -> bool {
        self.since.is_some()
    }

    /// Input: restarts the timer and ends idle. Returns whether it was idle, so the caller can
    /// let a waking key do nothing else.
    pub fn touch(&mut self, now: Instant, kind: Kind) -> bool {
        self.last_input = now;
        if self.since.is_none() {
            return false;
        }
        let from = self.look(now, kind);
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
        self.dim = (0.0, self.kind.dim(), now);
        self.deep_from = now;
    }

    /// Time passing: begins idle after 30 s without input while playing, 15 s otherwise, and
    /// retargets the dim when the screen's state changes.
    pub fn update(&mut self, now: Instant, kind: Kind) {
        let after = if kind == Kind::Playing {
            AFTER_PLAYING
        } else {
            AFTER_OTHER
        };
        if self.since.is_none() && now.saturating_duration_since(self.last_input) >= after {
            let since = self.last_input + after;
            self.since = Some(since);
            self.waking = None;
            self.dim = (0.0, kind.dim(), since);
            self.deep_from = since;
        } else if self.since.is_some() && kind != self.kind {
            // Leaving playing starts the deepening clock afresh; between two other states it runs
            // on and only the base value tweens. Back to playing starts from what is shown.
            let from = if kind == Kind::Playing {
                self.shown_dim(now, self.kind)
            } else {
                self.dim_value(now)
            };
            if self.kind == Kind::Playing {
                self.deep_from = now;
            }
            self.dim = (from, kind.dim(), now);
        }
        self.kind = kind;
    }

    /// The dim on screen `ms` into idle: the tween, deepened after 20 minutes without playback.
    /// The deepening counts from the later of that mark and `deep_from`, so a state change late
    /// in a long idle tweens instead of jumping.
    fn shown_dim(&self, now: Instant, kind: Kind) -> f32 {
        let dim = self.dim_value(now);
        if kind == Kind::Playing {
            return dim;
        }
        let mark = self.since.map_or(self.deep_from, |s| {
            s + Duration::from_millis(LONG_IDLE_MS as u64)
        });
        let long_ms = now
            .saturating_duration_since(mark.max(self.deep_from))
            .as_secs_f32()
            * 1000.0;
        let t = (long_ms / LONG_DIM_MS).clamp(0.0, 1.0);
        dim + (LONG_DIM - dim).max(0.0) * t
    }

    /// The dim's tween at `now`, before the long idle's deepening.
    fn dim_value(&self, now: Instant) -> f32 {
        let (from, to, at) = self.dim;
        let ms = now.saturating_duration_since(at).as_secs_f32() * 1000.0;
        from + (to - from) * EASE_IN_OUT.at((ms / DIM_MS).clamp(0.0, 1.0))
    }

    /// The look of the cover and text block at `now`.
    pub fn look(&self, now: Instant, kind: Kind) -> Look {
        if let Some(since) = self.since {
            let ms = now.saturating_duration_since(since).as_secs_f32() * 1000.0;
            return self.idle_look(now, ms, kind);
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

    fn idle_look(&self, now: Instant, ms: f32, kind: Kind) -> Look {
        let shrink = OUT.at(ms / SHRINK_MS);
        let dim = self.shown_dim(now, kind);
        let cover_lum = if kind == Kind::Playing {
            let settle =
                1.0 + (COVER_PLAYING - 1.0) * EASE_IN_OUT.at((ms / COVER_SETTLE_MS).min(1.0));
            let drift = ((ms - COVER_LONG_AFTER_MS) / COVER_LONG_MS).clamp(0.0, 1.0);
            settle + (COVER_LONG - COVER_PLAYING) * drift
        } else {
            1.0
        };
        let (dx, dy, alpha) = Self::hop(ms);
        Look {
            scale: 1.0 + (SCALE - 1.0) * shrink,
            dx,
            dy,
            alpha,
            dim,
            chrome: 1.0 - shrink,
            cover_lum,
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
        idle.update(s(t0, 40.0), Kind::Playing);
        assert!(!idle.is_idle(), "30 s count from the last hold");
        idle.update(s(t0, 51.0), Kind::Playing);
        assert!(idle.is_idle());
    }

    #[test]
    fn starting_goes_straight_into_idle_from_now() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 5.0), Kind::Paused);
        idle.start(s(t0, 5.0));
        assert!(idle.is_idle());
        assert_eq!(idle.look(s(t0, 5.0), Kind::Paused).dim, 0.0);
        assert!((idle.look(s(t0, 7.0), Kind::Paused).dim - 0.45).abs() < 1e-4);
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
        idle.update(s(t0, 29.9), Kind::Playing);
        assert!(!idle.is_idle());
        idle.update(s(t0, 30.0), Kind::Playing);
        assert!(idle.is_idle());
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 14.9), Kind::Paused);
        assert!(!idle.is_idle());
        idle.update(s(t0, 15.0), Kind::Paused);
        assert!(idle.is_idle());
    }

    #[test]
    fn idle_shrinks_dims_and_removes_the_chrome() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 15.0), Kind::Paused);
        let early = idle.look(s(t0, 15.0), Kind::Paused);
        assert_eq!((early.scale, early.dim, early.chrome), (1.0, 0.0, 1.0));
        let look = idle.look(s(t0, 17.0), Kind::Paused);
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
        idle.update(s(t0, 15.0), Kind::Paused);
        let at = |idle: &Idle, ms: f32| idle.look(s(t0, 15.0 + ms / 1000.0), Kind::Paused);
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
        idle.update(s(t0, 15.0), Kind::Paused);
        let at = |ms: f32| idle.look(s(t0, 15.0 + ms / 1000.0), Kind::Paused);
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
        idle.update(s(t0, 15.0), Kind::Paused);
        let look = idle.look(s(t0, 15.3), Kind::Paused);
        let shrink = OUT.at(300.0 / 600.0);
        assert!((look.scale - (1.0 + (0.62 - 1.0) * shrink)).abs() < 1e-3);
        assert!(
            (look.dim - 0.45 * EASE_IN_OUT.at(300.0 / 1400.0)).abs() < 1e-3,
            "{}",
            look.dim
        );
        assert!((look.chrome - (1.0 - shrink)).abs() < 1e-3);
    }

    #[test]
    fn waking_in_a_hopped_place_brings_the_block_home_over_a_second() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 30.0), Kind::Playing);
        let t = s(t0, 30.0 + 9.0 + 3.0);
        let from = idle.look(t, Kind::Playing);
        assert_eq!((from.dx, from.dy), (-420.0, -220.0));
        assert!(idle.touch(t, Kind::Playing));
        let mid = idle.look(s(t, 0.3), Kind::Playing);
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
        idle.update(s(t0, 15.0), Kind::Paused);
        let base = 15.0 + 20.0 * 60.0;
        assert!((idle.look(s(t0, base - 1.0), Kind::Paused).dim - 0.45).abs() < 1e-3);
        assert!((idle.look(s(t0, base + 5.0), Kind::Paused).dim - 0.60).abs() < 0.01);
        assert!((idle.look(s(t0, base + 10.0), Kind::Paused).dim - 0.75).abs() < 1e-3);
        let mut playing = Idle::new(t0);
        playing.update(s(t0, 30.0), Kind::Playing);
        assert!(
            playing.look(s(t0, base + 60.0), Kind::Playing).dim.abs() < 1e-3,
            "not while playing"
        );
    }

    #[test]
    fn input_wakes_and_the_look_returns_over_a_second() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        assert!(
            !idle.touch(s(t0, 1.0), Kind::Playing),
            "awake: nothing to swallow"
        );
        idle.update(s(t0, 31.0), Kind::Playing);
        let t = s(t0, 50.0);
        let before = idle.look(t, Kind::Playing);
        assert!(idle.touch(t, Kind::Playing), "it was idle");
        assert!(!idle.is_idle());
        let start = idle.look(t, Kind::Playing);
        assert!((start.scale - before.scale).abs() < 1e-3);
        let mid = idle.look(s(t, 0.3), Kind::Playing);
        assert!(mid.scale > start.scale && mid.scale < 1.0);
        assert_eq!(idle.look(s(t, 1.0), Kind::Playing), Look::REST);
        // The timer restarted from the wake.
        idle.update(s(t, 29.0), Kind::Playing);
        assert!(!idle.is_idle());
        idle.update(s(t, 30.0), Kind::Playing);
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

    #[test]
    fn a_playing_screen_is_not_dimmed_but_the_cover_settles_to_85_percent_over_1_2_s() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 30.0), Kind::Playing);
        for ms in [0.0, 600.0, 1400.0, 5000.0] {
            let look = idle.look(s(t0, 30.0 + ms / 1000.0), Kind::Playing);
            assert_eq!(look.dim, 0.0, "{ms}");
        }
        assert_eq!(idle.look(s(t0, 30.0), Kind::Playing).cover_lum, 1.0);
        let end = idle.look(s(t0, 31.3), Kind::Playing).cover_lum;
        assert!((end - 0.85).abs() < 1e-4, "{end}");
        let mid = idle.look(s(t0, 30.6), Kind::Playing).cover_lum;
        assert!(mid < 1.0 && mid > 0.85, "{mid}");
    }

    #[test]
    fn after_30_minutes_the_playing_cover_drifts_to_70_percent_over_10_minutes_linearly() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 30.0), Kind::Playing);
        let at = |secs: f32| idle.look(s(t0, 30.0 + secs), Kind::Playing).cover_lum;
        assert!((at(30.0 * 60.0 - 1.0) - 0.85).abs() < 1e-4);
        assert!(
            (at(35.0 * 60.0) - 0.775).abs() < 1e-3,
            "{}",
            at(35.0 * 60.0)
        );
        assert!((at(40.0 * 60.0) - 0.70).abs() < 1e-4);
        assert!((at(90.0 * 60.0) - 0.70).abs() < 1e-4);
    }

    #[test]
    fn each_state_dims_to_its_own_level_over_1_4_s_and_the_cover_stays_full() {
        for (kind, dim) in [
            (Kind::Paused, 0.45),
            (Kind::Offline, 0.55),
            (Kind::Empty, 0.45),
        ] {
            let t0 = Instant::now();
            let mut idle = Idle::new(t0);
            idle.update(s(t0, 15.0), kind);
            let look = |ms: f32| idle.look(s(t0, 15.0 + ms / 1000.0), kind);
            assert_eq!(look(0.0).dim, 0.0);
            assert!((look(700.0).dim - dim / 2.0).abs() < 1e-3, "{kind:?} mid");
            assert!((look(1400.0).dim - dim).abs() < 1e-4, "{kind:?} end");
            assert_eq!(look(3000.0).cover_lum, 1.0, "{kind:?}");
        }
    }

    #[test]
    fn frames_in_idle_with_the_same_state_leave_the_dim_tween_running() {
        // The loop calls `update` every frame: with the state unchanged it must not restart the
        // tween, or the dim would never get past its first step.
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 15.0), Kind::Paused);
        for frame in 1..=40 {
            idle.update(s(t0, 15.0 + frame as f32 * 0.05), Kind::Paused);
        }
        let d = idle.look(s(t0, 17.0), Kind::Paused).dim;
        assert!(
            (d - 0.45).abs() < 1e-4,
            "2 s in, with a frame every 50 ms: {d}"
        );
    }

    #[test]
    fn a_state_change_late_in_a_long_idle_tweens_instead_of_jumping() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 30.0), Kind::Playing);
        let late = 30.0 + 25.0 * 60.0;
        idle.update(s(t0, late), Kind::Paused);
        assert!(idle.look(s(t0, late), Kind::Paused).dim < 0.05);
        assert!(idle.look(s(t0, late + 1.4), Kind::Paused).dim >= 0.45);
        assert!((idle.look(s(t0, late + 60.0), Kind::Paused).dim - 0.75).abs() < 1e-3);
        // And back to playing from the deep dim: it starts where it was.
        let before = idle.look(s(t0, late + 60.0), Kind::Paused).dim;
        idle.update(s(t0, late + 60.0), Kind::Playing);
        let after = idle.look(s(t0, late + 60.0), Kind::Playing).dim;
        assert!((before - after).abs() < 1e-4, "{before} {after}");
        assert!(idle.look(s(t0, late + 63.0), Kind::Playing).dim < 1e-4);
    }

    #[test]
    fn changing_between_two_dimmed_states_in_a_long_idle_never_lightens_the_screen() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 15.0), Kind::Offline);
        let late = 15.0 + 25.0 * 60.0;
        idle.update(s(t0, late), Kind::Paused);
        for ms in (0..12_000).step_by(250) {
            let d = idle
                .look(s(t0, late + ms as f32 / 1000.0), Kind::Paused)
                .dim;
            assert!(d >= 0.74, "{ms}: {d}");
        }
    }

    #[test]
    fn a_state_change_in_idle_retargets_the_dim_over_1_4_s_from_where_it_is() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 30.0), Kind::Playing);
        idle.update(s(t0, 40.0), Kind::Paused);
        let at = |secs: f32| idle.look(s(t0, 40.0 + secs), Kind::Paused).dim;
        assert!(at(0.0).abs() < 1e-5);
        assert!((at(0.7) - 0.225).abs() < 1e-3, "{}", at(0.7));
        assert!((at(1.4) - 0.45).abs() < 1e-4);
        // And back, from partway: it does not jump.
        idle.update(s(t0, 41.0), Kind::Paused);
        let from = idle.look(s(t0, 41.0), Kind::Paused).dim;
        idle.update(s(t0, 41.0), Kind::Playing);
        let back = idle.look(s(t0, 41.0), Kind::Playing).dim;
        assert!((from - back).abs() < 1e-4, "{from} {back}");
        assert!(idle.look(s(t0, 43.0), Kind::Playing).dim < 1e-4);
    }
}
