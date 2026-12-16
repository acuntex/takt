//! Idle and burn-in protection: after a while without input the cover and text block shrinks,
//! the screen dims, and the block drifts along the dance path (see `dance`). Pure; `main` feeds it
//! the input and `scene` draws the `Look`.

use std::time::{Duration, Instant};

use crate::dance::{self, Dancer};
use crate::motion::{Bezier, EASE_IN_OUT, EXPO_OUT};

const OUT: Bezier = Bezier::new(0.2, 0.8, 0.2, 1.0);
const AFTER_PLAYING: Duration = Duration::from_secs(30);
const AFTER_OTHER: Duration = Duration::from_secs(15);
const SHRINK_MS: f32 = 600.0;
pub const SCALE: f32 = 0.62;
/// An empty state's column shrinks to this over a second.
const EMPTY_SCALE: f32 = 0.7;
const EMPTY_SHRINK_MS: f32 = 1000.0;
/// The idle dancer's size on screen and its gap to the cover (the group's left part).
pub const FIGURE: f32 = 160.0;
pub const FIGURE_GAP: f32 = 48.0;
/// The cover as the scene lays it out at rest (left, top, side), the figure's reference.
const COVER_BOX: (f32, f32, f32) = (
    crate::scene::COVER_X,
    crate::scene::COVER_Y,
    crate::scene::COVER,
);
const DIM_MS: f32 = 1400.0;
const COVER_PLAYING: f32 = 0.85;
const COVER_SETTLE_MS: f32 = 1200.0;
const COVER_LONG: f32 = 0.70;
const COVER_LONG_AFTER_MS: f32 = 30.0 * 60.0 * 1000.0;
const COVER_LONG_MS: f32 = 10.0 * 60.0 * 1000.0;
const LONG_IDLE_MS: f32 = 20.0 * 60.0 * 1000.0;
const LONG_DIM_MS: f32 = 10_000.0;
const LONG_DIM: f32 = 0.75;
/// The block eases onto the dance path this long, and home again on input.
const ENTER_MS: f32 = 1200.0;
const RETURN_MS: f32 = 840.0;
/// The rest position of the group's centre, where the dance starts.
const REST_CENTRE: (f32, f32) = (960.0, 540.0);

/// The sideways share of the path an empty state's column takes: its tagline is 700 px wide when
/// shrunk, a little wider than the 688 px the path's range was sized for.
const EMPTY_SWING: f32 = 0.98;

fn swing(kind: Kind) -> f32 {
    if kind == Kind::Empty {
        EMPTY_SWING
    } else {
        1.0
    }
}

/// Where the group's centre (the figure, the gap and the shrunk cover) sits on screen while the
/// block is at its idle scale and not moved: the dance path's centre is carried onto it.
fn group_centre(kind: Kind) -> (f32, f32) {
    if kind == Kind::Empty {
        // The empty state's column is laid out about the screen centre.
        return REST_CENTRE;
    }
    let on_screen = |v: f32, c: f32| c + (v - c) * SCALE;
    let (x, y, side) = COVER_BOX;
    let left = on_screen(x - (FIGURE_GAP + FIGURE) / SCALE, REST_CENTRE.0);
    let right = on_screen(x + side, REST_CENTRE.0);
    let middle = on_screen(y + side / 2.0, REST_CENTRE.1);
    ((left + right) / 2.0, middle)
}
/// A frame that comes late moves the dancer by at most this long.
const MAX_DT: f32 = 0.1;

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
    /// The text's opacity: 1 at rest, 0 when idle (the cover, the figure and a caption stay).
    pub text: f32,
    /// The idle dancer's opacity: 0 at rest, 1 once the block has eased onto the path.
    pub figure: f32,
    /// The cover's luminance: 1 at rest, 0.85 while a playing screen idles, down to 0.70 after
    /// 30 minutes (it never dims the screen, so nothing static stays bright).
    pub cover_lum: f32,
    /// The cover's lean into its direction of travel, in degrees (clockwise positive): 0 at rest
    /// and in the empty states, whose column only moves.
    pub lean: f32,
}

impl Look {
    pub const REST: Look = Look {
        scale: 1.0,
        dx: 0.0,
        dy: 0.0,
        alpha: 1.0,
        dim: 0.0,
        chrome: 1.0,
        text: 1.0,
        figure: 0.0,
        cover_lum: 1.0,
        lean: 0.0,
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
            text: mix(self.text, to.text),
            figure: mix(self.figure, to.figure),
            cover_lum: mix(self.cover_lum, to.cover_lum),
            lean: mix(self.lean, to.lean),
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
    /// The group's drift along the dance path, stepped once a frame while idle.
    dancer: Dancer,
    danced: Instant,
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
            dancer: Dancer::new(dance::nearest_start(REST_CENTRE)),
            danced: now,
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
        self.begin_dance(now);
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
            self.begin_dance(since);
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

    fn begin_dance(&mut self, now: Instant) {
        self.dancer = Dancer::new(dance::nearest_start(REST_CENTRE));
        self.danced = now;
    }

    /// Once a frame: the dancer moves with the music's `loudness` (0 to 1) and `pitch` (0 low,
    /// 1 high). It stands still while the screen is awake.
    pub fn dance(&mut self, now: Instant, loudness: f32, pitch: f32) {
        if self.since.is_none() {
            return;
        }
        let dt = now.saturating_duration_since(self.danced).as_secs_f32();
        self.danced = now;
        self.dancer
            .step(dt.min(MAX_DT), crate::calib::energy(loudness), pitch);
    }

    /// Once a frame, to what the screen makes of the music: without a dominant frequency the
    /// pitch is neutral, not low.
    pub fn dance_to(&mut self, now: Instant, reaction: &crate::react::Reaction) {
        let pitch = if reaction.light_level > 0.0 {
            reaction.light_pos
        } else {
            0.5
        };
        self.dance(now, reaction.loudness, pitch);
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
        let (scale, shrink_ms) = if kind == Kind::Empty {
            (EMPTY_SCALE, EMPTY_SHRINK_MS)
        } else {
            (SCALE, SHRINK_MS)
        };
        let shrink = OUT.at(ms / shrink_ms);
        let dim = self.shown_dim(now, kind);
        let cover_lum = if kind == Kind::Playing {
            let settle =
                1.0 + (COVER_PLAYING - 1.0) * EASE_IN_OUT.at((ms / COVER_SETTLE_MS).min(1.0));
            let drift = ((ms - COVER_LONG_AFTER_MS) / COVER_LONG_MS).clamp(0.0, 1.0);
            settle + (COVER_LONG - COVER_PLAYING) * drift
        } else {
            1.0
        };
        let enter = EXPO_OUT.at((ms / ENTER_MS).min(1.0));
        let (cx, cy) = self.dancer.centre();
        Look {
            scale: 1.0 + (scale - 1.0) * shrink,
            dx: (cx - group_centre(kind).0) * swing(kind) * enter,
            dy: (cy - group_centre(kind).1) * enter,
            alpha: 1.0,
            dim,
            chrome: 1.0 - shrink,
            // The empty state's column keeps its text and has no extra figure.
            text: if kind == Kind::Empty {
                1.0
            } else {
                1.0 - shrink
            },
            figure: if kind == Kind::Empty { 0.0 } else { enter },
            cover_lum,
            lean: if kind == Kind::Empty {
                0.0
            } else {
                self.dancer.lean() * enter
            },
        }
    }
}

/// The cover's rotation in degrees: the beat's sway plus the idle lean (which needs the sway
/// setting on: `on` is 0 when it is off), together at most 1.5 degrees either way.
pub fn cover_sway(sway: f32, lean: f32, on: f32) -> f32 {
    (sway + lean * on.clamp(0.0, 1.0)).clamp(-1.5, 1.5)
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
    fn every_idle_begins_the_dance_afresh_from_the_rest_centre() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        let home = idle.dancer.centre();
        idle.start(s(t0, 5.0));
        // It dances for half a minute, far from where it began.
        for k in 1..=1_800 {
            idle.dance(s(t0, 5.0 + k as f32 / 60.0), 1.0, 0.5);
        }
        let away = idle.dancer.centre();
        assert!((away.0 - home.0).hypot(away.1 - home.1) > 100.0, "{away:?}");
        // A new idle (here, the start of one) puts it back and restarts its clock.
        idle.start(s(t0, 60.0));
        assert_eq!(idle.dancer.centre(), home);
        assert_eq!(idle.danced, s(t0, 60.0));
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
        // It has eased onto the path by now: the group's centre is the dancer's.
        let (cx, cy) = idle.dancer.centre();
        assert!(
            (look.dx - (cx - group_centre(Kind::Paused).0)).abs() < 1.0,
            "{}",
            look.dx
        );
        assert!(
            (look.dy - (cy - group_centre(Kind::Paused).1)).abs() < 1.0,
            "{}",
            look.dy
        );
        assert_eq!(look.alpha, 1.0);
    }

    #[test]
    fn the_text_fades_out_over_600_ms_with_the_shrink_and_returns_on_input() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 15.0), Kind::Paused);
        assert_eq!(idle.look(s(t0, 15.0), Kind::Paused).text, 1.0);
        let mid = idle.look(s(t0, 15.3), Kind::Paused).text;
        assert!((mid - (1.0 - OUT.at(300.0 / 600.0))).abs() < 1e-3, "{mid}");
        assert!(
            idle.look(s(t0, 15.7), Kind::Paused).text < 0.01,
            "gone after 600 ms"
        );
        assert!(idle.touch(s(t0, 20.0), Kind::Paused));
        let back = idle.look(s(t0, 20.6), Kind::Paused).text;
        assert!(
            back > 0.99,
            "text is back once the look has returned: {back}"
        );
        assert_eq!(Look::REST.text, 1.0);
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

    /// Steps the dancer once a frame for `secs` seconds with a loudness and a pitch.
    fn dance(idle: &mut Idle, t0: Instant, from: f32, secs: f32, loud: f32) {
        let mut at = from;
        while at < from + secs {
            at += 1.0 / 30.0;
            idle.dance(s(t0, at), loud, 0.5);
        }
    }

    #[test]
    fn the_block_eases_onto_the_dance_path_over_1200_ms() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 15.0), Kind::Paused);
        let start = idle.look(s(t0, 15.0), Kind::Paused);
        assert_eq!((start.dx, start.dy), (0.0, 0.0), "starts at rest");
        dance(&mut idle, t0, 15.0, 1.2, 0.5);
        let on = idle.look(s(t0, 16.2), Kind::Paused);
        let (cx, cy) = idle.dancer.centre();
        assert!(
            (on.dx - (cx - group_centre(Kind::Paused).0)).abs() < 0.5,
            "{} vs {}",
            on.dx,
            cx
        );
        assert!(
            (on.dy - (cy - group_centre(Kind::Paused).1)).abs() < 0.5,
            "{} vs {}",
            on.dy,
            cy
        );
        // Expo out: most of the way is done early.
        let half = {
            let mut i = Idle::new(t0);
            i.update(s(t0, 15.0), Kind::Paused);
            dance(&mut i, t0, 15.0, 0.3, 0.5);
            let (hx, hy) = i.dancer.centre();
            let look = i.look(s(t0, 15.3), Kind::Paused);
            let (gx, gy) = group_centre(Kind::Paused);
            (look.dx / (hx - gx + 1e-6), look.dy / (hy - gy + 1e-6))
        };
        assert!(half.0 > 0.5 || (half.1 > 0.5), "{half:?}");
    }

    #[test]
    fn an_empty_screens_column_shrinks_to_0_7_over_1_s_and_keeps_its_text() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 15.0), Kind::Empty);
        let mid = idle.look(s(t0, 15.6), Kind::Empty);
        let want = 1.0 + (0.7 - 1.0) * OUT.at(0.6);
        assert!((mid.scale - want).abs() < 1e-3, "{} vs {want}", mid.scale);
        assert!(mid.scale > 0.7 + 1e-3, "not done at 600 ms");
        let done = idle.look(s(t0, 16.2), Kind::Empty);
        assert!((done.scale - 0.7).abs() < 1e-3, "{}", done.scale);
        assert_eq!(
            (done.text, done.figure),
            (1.0, 0.0),
            "text stays, no extra figure"
        );
    }

    #[test]
    fn an_empty_screens_column_stays_inside_the_safe_area_along_the_path() {
        // The column at rest: x 460..1460 (the tagline), y 275..815.
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 15.0), Kind::Empty);
        let mut at = 15.0;
        while at < 15.0 + 47.0 * 29.0 {
            at += 1.0 / 15.0;
            idle.dance(s(t0, at), 0.9, 0.5);
            let look = idle.look(s(t0, at), Kind::Empty);
            let block = crate::draw::Block {
                scale: look.scale,
                dx: look.dx,
                dy: look.dy,
                alpha: 1.0,
            };
            let column = block.apply(crate::draw::Rect {
                x: 460.0,
                y: 275.0,
                w: 1000.0,
                h: 540.0,
            });
            assert!(
                column.x >= 96.0 - 0.5 && column.x + column.w <= 1824.5,
                "{column:?} at {at}"
            );
            assert!(
                column.y >= 54.0 - 0.5 && column.y + column.h <= 1026.5,
                "{column:?} at {at}"
            );
        }
    }

    #[test]
    fn the_dancing_group_stays_inside_the_safe_area_along_the_whole_path() {
        // The figure (left) and the cover (right), shrunk about the centre and moved: the group
        // keeps the 96 px side and 54 px top and bottom margins.
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 15.0), Kind::Paused);
        let mut at = 15.0;
        while at < 15.0 + 47.0 * 29.0 {
            at += 1.0 / 15.0;
            idle.dance(s(t0, at), 0.9, 0.5);
            let look = idle.look(s(t0, at), Kind::Paused);
            let block = crate::draw::Block {
                scale: look.scale,
                dx: look.dx,
                dy: look.dy,
                alpha: 1.0,
            };
            let (x, y, side) = COVER_BOX;
            let cover = block.apply(crate::draw::Rect {
                x,
                y,
                w: side,
                h: side,
            });
            let figure_left = cover.x - FIGURE_GAP - FIGURE;
            let (top, bottom) = (cover.y, cover.y + cover.h);
            assert!(
                figure_left >= 96.0 - 0.5,
                "the figure reaches {figure_left} at {at}"
            );
            assert!(
                cover.x + cover.w <= 1824.5,
                "the cover reaches {}",
                cover.x + cover.w
            );
            assert!(top >= 54.0 && bottom <= 1026.0, "{top}..{bottom} at {at}");
        }
    }

    #[test]
    fn the_idle_dancer_fades_in_with_the_block_and_is_gone_at_rest() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        assert_eq!(idle.look(t0, Kind::Paused).figure, 0.0);
        idle.update(s(t0, 15.0), Kind::Paused);
        assert_eq!(idle.look(s(t0, 15.0), Kind::Paused).figure, 0.0);
        let mid = idle.look(s(t0, 15.3), Kind::Paused).figure;
        assert!(mid > 0.3 && mid < 1.0, "{mid}");
        assert!(idle.look(s(t0, 16.3), Kind::Paused).figure > 0.999);
        assert_eq!(Look::REST.figure, 0.0);
    }

    #[test]
    fn the_block_drifts_without_hopping_or_fading() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 15.0), Kind::Paused);
        // The ease onto the path is a move of its own (the test above); this is the drift.
        dance(&mut idle, t0, 15.0, 1.3, 0.5);
        let (mut prev, mut worst) = (idle.look(s(t0, 16.3), Kind::Paused), 0.0f32);
        let mut at = 16.3;
        while at < 16.3 + 120.0 {
            at += 1.0 / 30.0;
            idle.dance(s(t0, at), 0.5, 0.5);
            let look = idle.look(s(t0, at), Kind::Paused);
            assert_eq!(look.alpha, 1.0, "never fades");
            worst = worst.max((look.dx - prev.dx).hypot(look.dy - prev.dy));
            prev = look;
        }
        assert!(worst < 6.0, "no jump: the largest step was {worst} px");
    }

    #[test]
    fn loud_music_makes_the_block_drift_faster() {
        let t0 = Instant::now();
        let run = |loud: f32| {
            let mut idle = Idle::new(t0);
            idle.update(s(t0, 15.0), Kind::Paused);
            let mut at = 15.0;
            let (mut last, mut len) = (idle.look(s(t0, at), Kind::Paused), 0.0f32);
            while at < 15.0 + 40.0 {
                at += 1.0 / 30.0;
                idle.dance(s(t0, at), loud, 0.5);
                let look = idle.look(s(t0, at), Kind::Paused);
                len += (look.dx - last.dx).hypot(look.dy - last.dy);
                last = look;
            }
            len
        };
        assert!(run(0.9) > run(0.0) * 1.5, "{} vs {}", run(0.9), run(0.0));
    }

    #[test]
    fn the_dance_energy_is_the_calibrated_loudness_itself() {
        let t0 = Instant::now();
        let run = |loud: f32| {
            let mut idle = Idle::new(t0);
            idle.update(s(t0, 15.0), Kind::Paused);
            let mut at = 15.0;
            while at < 15.0 + 40.0 {
                at += 1.0 / 30.0;
                idle.dance(s(t0, at), loud, 0.5);
            }
            idle.look(s(t0, at), Kind::Paused)
        };
        // No dead zones: a quiet 0.12 and a silent 0.0 dance differently, and so do 0.85 and 1.0.
        let (a, b) = (run(0.0), run(0.12));
        assert_ne!((a.dx, a.dy), (b.dx, b.dy));
        let (c, d) = (run(0.85), run(1.0));
        assert_ne!((c.dx, c.dy), (d.dx, d.dy));
        // Beyond the range it is clamped.
        let (e, f) = (run(1.0), run(1.7));
        assert_eq!((e.dx, e.dy), (f.dx, f.dy));
        let (g, h) = (run(0.0), run(-0.3));
        assert_eq!((g.dx, g.dy), (h.dx, h.dy));
    }

    #[test]
    fn waking_brings_the_block_home_over_840_ms() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 30.0), Kind::Playing);
        dance(&mut idle, t0, 30.0, 20.0, 0.5);
        let t = s(t0, 50.0);
        let from = idle.look(t, Kind::Playing);
        assert!(from.dx.hypot(from.dy) > 20.0, "it is away from rest");
        assert!(idle.touch(t, Kind::Playing));
        let mid = idle.look(s(t, 0.3), Kind::Playing);
        let slow = OUT.at(0.3 / 0.84);
        let quick = OUT.at(300.0 / 600.0);
        assert!((mid.dx - from.dx * (1.0 - slow)).abs() < 1e-2, "{}", mid.dx);
        assert!((mid.dy - from.dy * (1.0 - slow)).abs() < 1e-2, "{}", mid.dy);
        assert!((mid.scale - (from.scale + (1.0 - from.scale) * quick)).abs() < 1e-3);
        assert_eq!(idle.look(s(t, 0.85), Kind::Playing), Look::REST);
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

    #[test]
    fn a_moving_idle_block_leans_its_cover_and_an_empty_screen_or_rest_does_not() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        assert_eq!(idle.look(t0, Kind::Paused).lean, 0.0, "at rest");
        idle.update(s(t0, 15.0), Kind::Paused);
        dance(&mut idle, t0, 15.0, 120.0, 1.0);
        let mut widest = 0.0f32;
        for k in 0..600 {
            idle.dance(s(t0, 135.0 + k as f32 / 30.0), 1.0, 0.5);
            let lean = idle.look(s(t0, 135.0 + k as f32 / 30.0), Kind::Paused).lean;
            widest = widest.max(lean.abs());
            assert_eq!(
                lean,
                idle.dancer.lean(),
                "the dancer's lean, once on the path"
            );
            assert_eq!(
                idle.look(s(t0, 135.0 + k as f32 / 30.0), Kind::Empty).lean,
                0.0
            );
        }
        assert!(widest > 0.25 && widest <= 1.0 + 1e-3, "{widest}");
    }

    #[test]
    fn the_lean_eases_in_with_the_block_instead_of_arriving_at_once() {
        let t0 = Instant::now();
        let mut idle = Idle::new(t0);
        idle.update(s(t0, 15.0), Kind::Paused);
        let (mut seen, mut eased) = (false, false);
        for k in 0..36 {
            let at = 15.0 + (k + 1) as f32 / 30.0;
            idle.dance(s(t0, at), 1.0, 0.5);
            let (lean, full) = (idle.look(s(t0, at), Kind::Paused).lean, idle.dancer.lean());
            assert!(lean.abs() <= full.abs() + 1e-6, "{at}: {lean} of {full}");
            if full.abs() > 0.01 {
                seen = true;
                eased |= lean.abs() < full.abs() * 0.99;
            }
        }
        assert!(seen && eased, "a lean to ease (seen {seen}, eased {eased})");
    }

    #[test]
    fn the_cover_sways_by_the_beat_plus_the_lean_within_one_and_a_half_degrees() {
        assert_eq!(cover_sway(0.0, 0.8, 1.0), 0.8, "no beats: the lean alone");
        assert!((cover_sway(0.35, 0.5, 1.0) - 0.85).abs() < 1e-6, "they add");
        assert_eq!(cover_sway(0.75, 1.0, 1.0), 1.5, "clamped");
        assert_eq!(cover_sway(-0.75, -1.0, 1.0), -1.5);
        assert_eq!(
            cover_sway(0.3, 1.0, 0.0),
            0.3,
            "the sway setting off: no lean"
        );
        assert_eq!(cover_sway(0.0, 1.0, 0.0), 0.0);
    }

    #[test]
    fn a_reaction_without_a_frequency_dances_at_neutral_pitch() {
        let t0 = Instant::now();
        // Ten seconds of frames, 20 ms apart, from the start of idle.
        let danced = |step: &dyn Fn(&mut Idle, Instant)| {
            let mut idle = Idle::new(t0);
            idle.start(t0);
            for k in 1..=500 {
                step(&mut idle, s(t0, k as f32 * 0.02));
            }
            idle.look(s(t0, 10.0), Kind::Playing)
        };
        let reaction = |light_level| crate::react::Reaction {
            loudness: 0.6,
            light_pos: 1.0,
            light_level,
            ..crate::react::Reaction::REST
        };
        let neutral = danced(&|idle, at| idle.dance(at, 0.6, 0.5));
        let high = danced(&|idle, at| idle.dance(at, 0.6, 1.0));
        assert_ne!(neutral, high, "the pitch shows in the look");
        assert_eq!(
            danced(&|idle, at| idle.dance_to(at, &reaction(0.0))),
            neutral
        );
        assert_eq!(danced(&|idle, at| idle.dance_to(at, &reaction(1.0))), high);
    }

    #[test]
    fn at_rest_the_look_has_no_lean() {
        assert_eq!(Look::REST.lean, 0.0);
    }
}
