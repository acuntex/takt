//! The track change as a timeline: easing curves and where each moving part is after so many
//! milliseconds. Pure functions; `scene` turns the poses into rectangles and tints.
//!
//! Numbers and curves are the mockup's `layers()`.

/// The idle caption after a track change (spec 4.6): in over 400 ms, held to 6 s, out over 600 ms.
pub fn caption_alpha(ms: f32) -> f32 {
    if ms < 6_400.0 {
        EASE_IN_OUT.at(ms / 400.0)
    } else {
        1.0 - EASE_IN_OUT.at((ms - 6_400.0) / 600.0)
    }
}

/// When a transition is over and only the new scene remains.
pub const DONE_MS: f32 = 1500.0;

/// A CSS `cubic-bezier(x1, y1, x2, y2)` timing function.
#[derive(Clone, Copy)]
pub struct Bezier(f32, f32, f32, f32);

pub const EASE_IN_OUT: Bezier = Bezier::new(0.42, 0.0, 0.58, 1.0);
const EASE_IN: Bezier = Bezier::new(0.42, 0.0, 1.0, 1.0);
const COVER_OUT: Bezier = Bezier::new(0.4, 0.0, 1.0, 1.0);
pub const EXPO_OUT: Bezier = Bezier::new(0.16, 1.0, 0.3, 1.0);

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

/// Offset in pixels, scale and opacity of a moving part, relative to its resting place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub dx: f32,
    pub dy: f32,
    pub scale: f32,
    pub alpha: f32,
}

impl Pose {
    pub const REST: Pose = Pose {
        dx: 0.0,
        dy: 0.0,
        scale: 1.0,
        alpha: 1.0,
    };

    fn lerp(self, to: Pose, t: f32) -> Pose {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Pose {
            dx: mix(self.dx, to.dx),
            dy: mix(self.dy, to.dy),
            scale: mix(self.scale, to.scale),
            alpha: mix(self.alpha, to.alpha),
        }
    }
}

/// How far a part with `delay` and `duration` has come after `ms`, 0 to 1.
fn done(ms: f32, delay: f32, duration: f32) -> f32 {
    ((ms - delay) / duration).clamp(0.0, 1.0)
}

/// What identifies a shown scene for deciding how to get from one to the next.
#[derive(Clone, Copy)]
pub struct Shown {
    /// A track is on screen (not Takt's own background).
    pub playing: bool,
    pub track: u64,
    pub cover_id: u64,
    /// Which empty screen it is, when `playing` is false; 0 otherwise.
    pub brand: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Replace at once: pause, palette, first track after idle.
    Cut,
    /// A new track: cover slides, text rises, room crossfades.
    Slide,
    /// The same track with a different cover: the cover and room fade.
    Fade,
    /// A track and an empty screen, either way: the one fades out as the other fades in, the room
    /// follows more slowly.
    Swap,
    /// One empty screen to another: the column crossfades and the symbol stays.
    EmptySwap,
}

pub fn kind(old: Option<Shown>, new: Shown) -> Kind {
    match old {
        Some(old) if old.playing && new.playing => {
            if new.track != old.track {
                Kind::Slide
            } else if new.cover_id != old.cover_id {
                Kind::Fade
            } else {
                Kind::Cut
            }
        }
        Some(old) if old.playing != new.playing => Kind::Swap,
        Some(old) if !new.playing && old.brand != new.brand => Kind::EmptySwap,
        _ => Kind::Cut,
    }
}

/// Whether `new` belongs to the transition of `old` that started `ms` ago and is of kind `running`:
/// the same track while a slide is under way (its artwork, a palette) replaces the entering scene
/// in place instead of starting a second motion.
pub fn joins(old: Shown, new: Shown, running: Kind, ms: f32) -> bool {
    running == Kind::Slide && ms < DONE_MS && old.playing && new.playing && old.track == new.track
}

/// One of the three dots of the connecting screen after `ms` on screen: opacity and scale. Each
/// loops every 1.2 s, rising from 0.25 and 0.8 to 1 and 1 at 40 % of the loop and back; the dots
/// start 0.2 s apart, and a dot that has not started rests.
pub fn dot_pulse(ms: f32, index: usize) -> (f32, f32) {
    let local = ms - 200.0 * index as f32;
    let phase = if local <= 0.0 {
        0.0
    } else {
        (local / 1200.0).fract()
    };
    let up = if phase < 0.4 {
        phase / 0.4
    } else {
        1.0 - (phase - 0.4) / 0.6
    };
    (0.25 + 0.75 * up, 0.8 + 0.2 * up)
}

/// How long the new art takes to come in over the picture it replaces.
pub const ART_FADE_MS: f32 = 450.0;

/// How far the new art has come in over the one it replaces, `ms` after it arrived (0 to 1).
pub fn art_fade(ms: f32) -> f32 {
    EASE_IN_OUT.at(done(ms, 0.0, ART_FADE_MS))
}

/// A track change while the screen idles: the cover crossfades in place over this long, with no
/// slide and no scale.
pub const IDLE_FADE_MS: f32 = 600.0;

/// How far the new cover has come in over the old one `ms` into an idle track change.
pub fn idle_fade(ms: f32) -> f32 {
    EASE_IN_OUT.at(done(ms, 0.0, IDLE_FADE_MS))
}

/// The new room fades in over the old one.
pub fn room_alpha(ms: f32) -> f32 {
    EASE_IN_OUT.at(done(ms, 0.0, 1500.0))
}

/// The leaving cover slides away to the left.
#[cfg(test)]
pub fn cover_out(ms: f32) -> Pose {
    cover_exit(Pose::REST, ms)
}

const COVER_GONE: Pose = Pose {
    dx: -110.0,
    dy: 0.0,
    scale: 0.92,
    alpha: 0.0,
};
const TEXT_GONE: Pose = Pose {
    dx: 0.0,
    dy: -20.0,
    scale: 1.0,
    alpha: 0.0,
};

/// The entering cover comes in from the right, after a short wait.
pub fn cover_in(ms: f32) -> Pose {
    let from = Pose {
        dx: 150.0,
        dy: 0.0,
        scale: 0.96,
        alpha: 0.0,
    };
    from.lerp(Pose::REST, EXPO_OUT.at(done(ms, 120.0, 720.0)))
}

/// The poses of a scene's moving parts at the moment it starts to leave.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Exit {
    pub cover: Pose,
    pub texts: [Pose; 4],
    /// How visible its room is.
    pub room: f32,
    /// How visible the scene's own content is (the cover and lines, or an empty screen's column).
    pub alpha: f32,
    /// How visible an empty screen's symbol is: it stays while one empty screen replaces another.
    pub symbol: f32,
}

impl Exit {
    /// A scene that had settled.
    pub const REST: Exit = Exit {
        cover: Pose::REST,
        texts: [Pose::REST; 4],
        room: 1.0,
        alpha: 1.0,
        symbol: 1.0,
    };
}

/// A scene `ms` into its arrival: what it looks like if it has to leave now.
pub fn entering(ms: f32) -> Exit {
    Exit {
        cover: cover_in(ms),
        texts: [0, 1, 2, 3].map(|group| text_in(group, ms)),
        room: room_alpha(ms),
        alpha: 1.0,
        symbol: 1.0,
    }
}

/// A scene `ms` into a same-track cover fade: what it looks like if it has to leave now.
pub fn fading_in(ms: f32) -> Exit {
    Exit {
        cover: Pose {
            alpha: cover_fade_in(ms),
            ..Pose::REST
        },
        room: room_alpha(ms),
        ..Exit::REST
    }
}

/// How long a swap takes for the scene's own content: a track and an empty screen 600 ms, two
/// empty screens 400 ms.
pub fn swap_ms(kind: Kind) -> Option<f32> {
    match kind {
        Kind::Swap => Some(600.0),
        Kind::EmptySwap => Some(400.0),
        _ => None,
    }
}

/// How far a swapped-in scene has come after `ms`.
pub fn swap_in(kind: Kind, ms: f32) -> f32 {
    swap_ms(kind).map_or(1.0, |dur| EASE_IN_OUT.at(done(ms, 0.0, dur)))
}

/// How visible a swapped-out scene is `ms` after it started to leave, from `from`.
pub fn swap_out(kind: Kind, from: f32, ms: f32) -> f32 {
    from * (1.0 - swap_in(kind, ms))
}

/// The new room over the old one in a swap between a track and an empty screen (1 s); two empty
/// screens share the brand room, which does not change.
pub fn swap_room(kind: Kind, ms: f32) -> f32 {
    if kind == Kind::Swap {
        EASE_IN_OUT.at(done(ms, 0.0, 1000.0))
    } else {
        1.0
    }
}

/// A scene `ms` into a swap: what it looks like if it has to leave now.
pub fn swapping_in(kind: Kind, ms: f32) -> Exit {
    let faded = Pose {
        alpha: swap_in(kind, ms),
        ..Pose::REST
    };
    Exit {
        cover: faded,
        texts: [faded; 4],
        room: swap_room(kind, ms),
        alpha: swap_in(kind, ms),
        symbol: if kind == Kind::EmptySwap {
            1.0
        } else {
            swap_in(kind, ms)
        },
    }
}

/// The cover leaving `ms` after it started, from the pose `from`.
pub fn cover_exit(from: Pose, ms: f32) -> Pose {
    from.lerp(COVER_GONE, COVER_OUT.at(done(ms, 0.0, 420.0)))
}

/// Group `group` of the text leaving `ms` after it started, from the pose `from`.
pub fn text_exit(from: Pose, group: usize, ms: f32) -> Pose {
    from.lerp(TEXT_GONE, EASE_IN.at(done(ms, group as f32 * 35.0, 240.0)))
}

/// Same track, new cover: the old one fades out while the new one fades in.
pub fn cover_fade_out(ms: f32) -> f32 {
    1.0 - done(ms, 0.0, 400.0)
}

pub fn cover_fade_in(ms: f32) -> f32 {
    done(ms, 0.0, 600.0)
}

/// Group `group` (state line, title, artist, album) of the leaving text.
#[cfg(test)]
pub fn text_out(group: usize, ms: f32) -> Pose {
    text_exit(Pose::REST, group, ms)
}

/// Group `group` of the entering text, rising line by line.
pub fn text_in(group: usize, ms: f32) -> Pose {
    let from = Pose {
        dx: 0.0,
        dy: 36.0,
        scale: 1.0,
        alpha: 0.0,
    };
    from.lerp(
        Pose::REST,
        EXPO_OUT.at(done(ms, 220.0 + group as f32 * 70.0, 560.0)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_idle_track_change_crossfades_the_cover_over_600_ms() {
        assert_eq!(idle_fade(0.0), 0.0);
        assert!((idle_fade(300.0) - 0.5).abs() < 1e-3);
        assert_eq!(idle_fade(IDLE_FADE_MS), 1.0);
        assert_eq!(idle_fade(9_000.0), 1.0);
    }

    #[test]
    fn a_change_of_track_never_cuts_whatever_the_state_or_the_cover() {
        // Paused or playing is not part of the identity: a new title always slides, also from one
        // paused track to another and with the cover unchanged (held while its art is awaited).
        for cover in [0, 1] {
            let old = Shown {
                playing: true,
                track: 3,
                cover_id: 1,
                brand: 0,
            };
            let new = Shown {
                track: 4,
                cover_id: cover,
                ..old
            };
            assert_eq!(kind(Some(old), new), Kind::Slide, "cover {cover}");
        }
    }

    #[test]
    fn the_art_that_comes_during_a_slide_crossfades_over_450_ms() {
        assert_eq!(art_fade(0.0), 0.0);
        assert!((art_fade(225.0) - 0.5).abs() < 1e-3);
        assert_eq!(art_fade(ART_FADE_MS), 1.0);
        assert_eq!(art_fade(5_000.0), 1.0);
        let mut last = 0.0;
        for ms in 0..=450 {
            let f = art_fade(ms as f32);
            assert!(f >= last, "{ms} ms");
            last = f;
        }
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    fn shown(playing: bool, track: u64, cover_id: u64) -> Shown {
        Shown {
            playing,
            track,
            cover_id,
            brand: u8::from(!playing),
        }
    }

    fn empty(brand: u8) -> Shown {
        Shown {
            playing: false,
            track: 0,
            cover_id: 0,
            brand,
        }
    }

    #[test]
    fn a_track_and_an_empty_screen_swap_and_two_kinds_of_empty_screen_swap() {
        assert_eq!(kind(Some(shown(true, 1, 1)), empty(2)), Kind::Swap);
        assert_eq!(kind(Some(empty(2)), shown(true, 1, 1)), Kind::Swap);
        assert_eq!(kind(Some(empty(1)), empty(2)), Kind::EmptySwap);
        assert_eq!(
            kind(Some(empty(2)), empty(2)),
            Kind::Cut,
            "the same screen again"
        );
        assert_eq!(kind(None, empty(2)), Kind::Cut, "the first screen");
    }

    #[test]
    fn a_swap_eases_over_600_ms_and_two_empty_screens_over_400() {
        assert_eq!(swap_in(Kind::Swap, 0.0), 0.0);
        assert!(close(swap_in(Kind::Swap, 300.0), 0.5));
        assert_eq!(swap_in(Kind::Swap, 600.0), 1.0);
        assert!(close(swap_in(Kind::EmptySwap, 200.0), 0.5));
        assert_eq!(swap_in(Kind::EmptySwap, 400.0), 1.0);
        assert_eq!(
            swap_in(Kind::Slide, 0.0),
            1.0,
            "not a swap: nothing to ease"
        );
        assert!(close(swap_out(Kind::Swap, 0.8, 300.0), 0.4));
        assert_eq!(swap_out(Kind::Swap, 0.8, 600.0), 0.0);
    }

    #[test]
    fn the_room_of_a_swap_follows_over_a_second_but_the_brand_room_stays() {
        assert_eq!(swap_room(Kind::Swap, 0.0), 0.0);
        assert!(close(swap_room(Kind::Swap, 500.0), 0.5));
        assert_eq!(swap_room(Kind::Swap, 1000.0), 1.0);
        assert_eq!(swap_room(Kind::EmptySwap, 0.0), 1.0);
    }

    #[test]
    fn a_swap_interrupted_leaves_from_where_it_is() {
        let half = swapping_in(Kind::Swap, 300.0);
        assert!(close(half.alpha, 0.5) && close(half.room, swap_room(Kind::Swap, 300.0)));
        let between = swapping_in(Kind::EmptySwap, 200.0);
        assert!(close(between.alpha, 0.5));
        assert_eq!(between.room, 1.0);
        assert_eq!(between.symbol, 1.0, "the symbol stays through the swap");
        assert!(close(half.symbol, 0.5));
        assert_eq!(swapping_in(Kind::Cut, 100.0), Exit::REST);
        assert!(
            close(half.cover.alpha, 0.5),
            "a slide sends it out from this alpha"
        );
        assert!(half.texts.iter().all(|pose| close(pose.alpha, 0.5)));
    }

    #[test]
    fn a_text_group_waits_its_35_ms_step_before_it_leaves() {
        let from = Pose::REST;
        for group in 0..4 {
            let start = group as f32 * 35.0;
            assert_eq!(text_exit(from, group, start), from, "group {group} waits");
            let half = text_exit(from, group, start + 120.0);
            assert_eq!(half, from.lerp(TEXT_GONE, EASE_IN.at(0.5)), "group {group}");
        }
    }

    #[test]
    fn a_fading_scene_brings_its_room_in_on_the_room_curve() {
        for ms in [0.0, 300.0, 900.0] {
            let fading = fading_in(ms);
            assert_eq!(fading.room, room_alpha(ms), "{ms}");
            assert_eq!(fading.cover.alpha, cover_fade_in(ms), "{ms}");
        }
        assert!(fading_in(300.0).room < 1.0);
    }

    #[test]
    fn leaving_from_rest_is_the_old_leaving_motion() {
        for ms in [0.0, 100.0, 300.0, 420.0, 900.0] {
            assert_eq!(cover_exit(Pose::REST, ms), cover_out(ms));
            for group in 0..4 {
                assert_eq!(text_exit(Pose::REST, group, ms), text_out(group, ms));
            }
        }
    }

    #[test]
    fn a_scene_interrupted_while_arriving_leaves_from_where_it_is() {
        let arriving = entering(300.0);
        // No snap: at the instant it starts to leave it is exactly where it was.
        assert_eq!(cover_exit(arriving.cover, 0.0), arriving.cover);
        for (group, text) in arriving.texts.into_iter().enumerate() {
            assert_eq!(text_exit(text, group, 0.0), text);
        }
        // It still ends where a leaving scene ends: gone.
        let end = cover_exit(arriving.cover, 420.0);
        assert!(close(end.alpha, 0.0) && close(end.dx, -110.0) && close(end.scale, 0.92));
        // And it moves toward it monotonically in x.
        assert!(cover_exit(arriving.cover, 200.0).dx < arriving.cover.dx);
        assert!(close(arriving.room, room_alpha(300.0)));
    }

    #[test]
    fn the_cover_arriving_during_a_slide_joins_it() {
        // The title comes first and its artwork a moment later: one motion, not two.
        let (a, b) = (shown(true, 2, 1), shown(true, 2, 2));
        assert!(joins(a, b, Kind::Slide, 80.0));
        assert!(joins(a, shown(true, 2, 1), Kind::Slide, 80.0));
        assert!(!joins(a, b, Kind::Slide, DONE_MS));
        assert!(!joins(a, b, Kind::Fade, 80.0));
        assert!(!joins(a, shown(true, 3, 2), Kind::Slide, 80.0));
        assert!(!joins(a, shown(false, 2, 1), Kind::Slide, 80.0));
    }

    #[test]
    fn a_new_track_slides() {
        assert_eq!(
            kind(Some(shown(true, 1, 1)), shown(true, 2, 2)),
            Kind::Slide
        );
        assert_eq!(
            kind(Some(shown(true, 1, 1)), shown(true, 2, 1)),
            Kind::Slide
        );
    }

    #[test]
    fn late_artwork_in_the_same_track_fades() {
        assert_eq!(kind(Some(shown(true, 1, 0)), shown(true, 1, 1)), Kind::Fade);
    }

    #[test]
    fn a_pause_a_palette_or_nothing_cuts() {
        assert_eq!(kind(Some(shown(true, 1, 1)), shown(true, 1, 1)), Kind::Cut);
    }

    #[test]
    fn the_first_track_after_an_empty_screen_swaps_and_the_very_first_screen_cuts() {
        assert_eq!(
            kind(Some(shown(false, 1, 0)), shown(true, 2, 1)),
            Kind::Swap
        );
        assert_eq!(kind(None, shown(true, 1, 0)), Kind::Cut);
    }

    #[test]
    fn an_empty_screen_after_a_track_swaps() {
        assert_eq!(
            kind(Some(shown(true, 2, 1)), shown(false, 2, 1)),
            Kind::Swap
        );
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
        assert!(close(EASE_IN_OUT.at(0.5), 0.5));
        assert!(EASE_IN_OUT.at(0.25) < 0.25 && EASE_IN_OUT.at(0.75) > 0.75);
    }

    #[test]
    fn before_the_delay_an_entering_part_is_invisible() {
        assert_eq!(cover_in(0.0).alpha, 0.0);
        assert_eq!(cover_in(119.0).alpha, 0.0);
        assert!(cover_in(300.0).alpha > 0.0);
        assert_eq!(text_in(2, 220.0 + 2.0 * 70.0 - 1.0).alpha, 0.0);
        assert!(text_in(2, 220.0 + 2.0 * 70.0 + 100.0).alpha > 0.0);
        assert_eq!(cover_in(0.0).dx, 150.0);
        assert!(close(cover_in(0.0).scale, 0.96));
    }

    #[test]
    fn a_leaving_cover_ends_invisible_and_an_entering_one_at_rest() {
        assert_eq!(cover_out(0.0), Pose::REST);
        let gone = cover_out(420.0);
        assert!(close(gone.alpha, 0.0) && close(gone.dx, -110.0) && close(gone.scale, 0.92));
        let rest = cover_in(120.0 + 720.0);
        assert!(close(rest.alpha, 1.0) && close(rest.dx, 0.0) && close(rest.scale, 1.0));
    }

    #[test]
    fn text_groups_are_staggered() {
        // Group 1 starts 35 ms after group 0 on the way out and 70 ms on the way in.
        assert!(text_out(0, 100.0).alpha < text_out(1, 100.0).alpha);
        assert!(text_in(0, 400.0).alpha > text_in(1, 400.0).alpha);
        assert!(close(text_out(3, 3.0 * 35.0 + 240.0).dy, -20.0));
        assert!(close(text_in(3, 220.0 + 3.0 * 70.0 + 560.0).dy, 0.0));
    }

    #[test]
    fn the_fade_is_linear_and_the_room_follows_ease_in_out() {
        assert!(close(cover_fade_out(200.0), 0.5));
        assert!(close(cover_fade_in(300.0), 0.5));
        assert!(close(room_alpha(750.0), 0.5));
    }

    #[test]
    fn times_outside_the_timeline_clamp() {
        assert_eq!(cover_out(-50.0), cover_out(0.0));
        assert_eq!(text_in(1, 99_999.0), Pose::REST);
        assert_eq!(room_alpha(-1.0), 0.0);
        assert_eq!(room_alpha(1e9), 1.0);
    }

    #[test]
    fn every_pose_stays_in_range_for_any_time() {
        let mut ms = -100.0;
        while ms < 3000.0 {
            let mut poses = vec![cover_out(ms), cover_in(ms)];
            for g in 0..4 {
                poses.push(text_out(g, ms));
                poses.push(text_in(g, ms));
            }
            for p in poses {
                assert!((0.0..=1.0).contains(&p.alpha), "{ms}: {p:?}");
                assert!(
                    p.dx.is_finite() && p.dy.is_finite() && p.scale > 0.0,
                    "{ms}: {p:?}"
                );
            }
            for a in [room_alpha(ms), cover_fade_in(ms), cover_fade_out(ms)] {
                assert!((0.0..=1.0).contains(&a), "{ms}: {a}");
            }
            ms += 7.0;
        }
    }

    #[test]
    fn a_dot_pulses_between_quarter_and_full_and_the_dots_are_staggered() {
        let (alpha, scale) = dot_pulse(0.0, 0);
        assert!((alpha - 0.25).abs() < 1e-4 && (scale - 0.8).abs() < 1e-4);
        let (alpha, scale) = dot_pulse(480.0, 0);
        assert!(
            (alpha - 1.0).abs() < 1e-4 && (scale - 1.0).abs() < 1e-4,
            "peak at 40 %"
        );
        let (alpha, _) = dot_pulse(1200.0, 0);
        assert!((alpha - 0.25).abs() < 1e-4, "the loop is 1.2 s");
        assert_eq!(dot_pulse(680.0, 1), dot_pulse(480.0, 0), "0.2 s apart");
        assert_eq!(dot_pulse(880.0, 2), dot_pulse(480.0, 0));
        assert_eq!(dot_pulse(100.0, 2).0, 0.25, "not started yet: at rest");
        // Half way up (a fifth of the loop) and half way down (seven tenths of it).
        for ms in [240.0, 840.0] {
            let (alpha, scale) = dot_pulse(ms, 0);
            assert!((alpha - 0.625).abs() < 1e-4, "{ms}: {alpha}");
            assert!((scale - 0.9).abs() < 1e-4, "{ms}: {scale}");
        }
    }

    #[test]
    fn the_caption_comes_in_over_400_ms_stays_6_s_and_leaves_over_600_ms() {
        assert_eq!(caption_alpha(0.0), 0.0);
        assert!((caption_alpha(200.0) - 0.5).abs() < 0.01);
        assert_eq!(caption_alpha(400.0), 1.0);
        assert_eq!(caption_alpha(6_000.0), 1.0);
        assert_eq!(caption_alpha(6_400.0), 1.0);
        assert!((caption_alpha(6_700.0) - 0.5).abs() < 0.01);
        assert_eq!(caption_alpha(7_000.0), 0.0);
        assert_eq!(caption_alpha(60_000.0), 0.0);
    }
}
