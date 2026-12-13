//! "The dot turns the room on": the hand-over from the start intro to the real screen, as pure
//! numbers (spec 7.7 a). `h` is the time in ms since the trigger, normally the landing pop on
//! beat 1; everything is done by [`DONE_MS`]. While the scene is not ready the figure goes on
//! conducting in the centre, and the trigger waits for its next beat point.

use crate::anim::Curve;
use crate::figure::{pop, Dot};
use crate::intro;
use crate::motion::Pose;
use crate::react::Reaction;

/// Where the room blooms from: the dot's landing point on the 1920 x 1080 screen.
pub const ORIGIN: (f32, f32) = (960.0, 606.0);
/// Everything is done this long after the trigger.
pub const DONE_MS: f32 = 1000.0;
/// The room bloom and its exhale take this long.
pub const BLOOM_MS: f32 = 800.0;
/// The bloom's last radius: the farthest corner and a feather.
pub const BLOOM_RADIUS: f32 = 1400.0;
/// The veil's texture is clear inside this fraction of its half size and rises to the splash colour
/// from there, and it is drawn this much larger than the bloom's radius, so the clear part
/// reaches past the farthest corner when the bloom is whole.
pub const VEIL_FEATHER: f32 = 0.65;
pub const VEIL_SCALE: f32 = 1.3;

/// Half the side of the veil's square at `h`.
pub fn veil_half_size(h: f32) -> f32 {
    VEIL_SCALE * bloom_radius(h)
}

/// The radius, in px, that is fully revealed at `h`.
#[cfg(test)]
fn revealed_radius(h: f32) -> f32 {
    VEIL_FEATHER * veil_half_size(h)
}

/// The dot's light: how long it lasts, the radii it grows between, its strongest alpha.
const LIGHT_MS: f32 = 500.0;
const LIGHT_FROM: f32 = 20.0;
const LIGHT_TO: f32 = 240.0;
const LIGHT_ALPHA: f32 = 0.6;
/// The cover rises between these times.
const COVER_START: f32 = 150.0;
const COVER_MS: f32 = 700.0;
/// The tilt the cover starts with, in degrees.
pub const COVER_TILT: f32 = 0.75;
/// Text line `i` starts at `TEXT_START + TEXT_STEP * i` and takes `TEXT_MS`.
const TEXT_START: f32 = 300.0;
const TEXT_STEP: f32 = 60.0;
const TEXT_MS: f32 = 500.0;
/// The progress line draws between these times, then its fill comes in.
const LINE_START: f32 = 500.0;
const LINE_MS: f32 = 400.0;
const FILL_START: f32 = 800.0;
const FILL_MS: f32 = 200.0;
/// The reactions come in over this stretch.
const REACT_START: f32 = 700.0;
const REACT_MS: f32 = 300.0;

/// How far a part that starts at `start` and takes `ms` has gone at `h`, 0 to 1.
fn span(h: f32, start: f32, ms: f32) -> f32 {
    ((h - start) / ms).clamp(0.0, 1.0)
}

/// The bloom's radius in px.
pub fn bloom_radius(h: f32) -> f32 {
    BLOOM_RADIUS * Curve::Expo.at(span(h, 0.0, BLOOM_MS))
}

/// The room field's scale: it exhales from 1.04 to 1.
pub fn exhale(h: f32) -> f32 {
    1.04 - 0.04 * Curve::Expo.at(span(h, 0.0, BLOOM_MS))
}

/// How far the bloom has gone, 0 to 1: the paused dim rises with it.
pub fn bloom(h: f32) -> f32 {
    Curve::Expo.at(span(h, 0.0, BLOOM_MS))
}

/// The dot's light: radius in px and alpha.
pub fn dot_light(h: f32) -> (f32, f32) {
    let t = Curve::Out.at(span(h, 0.0, LIGHT_MS));
    (
        LIGHT_FROM + (LIGHT_TO - LIGHT_FROM) * t,
        LIGHT_ALPHA * (1.0 - t),
    )
}

/// The cover's pose and tilt (degrees, clockwise).
pub fn cover(h: f32) -> (Pose, f32) {
    let t = Curve::Expo.at(span(h, COVER_START, COVER_MS));
    (
        Pose {
            dx: 0.0,
            dy: 40.0 * (1.0 - t),
            scale: 0.96 + 0.04 * t,
            alpha: t,
        },
        COVER_TILT * (1.0 - t),
    )
}

/// Text line `index` (0 the status line, 1 title, 2 artist, 3 album).
pub fn text(index: usize, h: f32) -> Pose {
    let t = Curve::Expo.at(span(h, TEXT_START + TEXT_STEP * index as f32, TEXT_MS));
    Pose {
        dx: 0.0,
        dy: 16.0 * (1.0 - t),
        scale: 1.0,
        alpha: t,
    }
}

/// The progress line: how much of its length is drawn, and how visible the fill is.
pub fn progress(h: f32) -> (f32, f32) {
    (
        Curve::Out.at(span(h, LINE_START, LINE_MS)),
        span(h, FILL_START, FILL_MS),
    )
}

/// The gain of the reactions (ring, sheen, sway, nod): 0 until they start, then 1.
pub fn reactions(h: f32) -> f32 {
    Curve::InOut.at(span(h, REACT_START, REACT_MS))
}

// The conducting before the scene is ready: from the landing the dot goes on round the figure
// and its tempo glides from the intro's to 50 BPM.

/// The intro's beats per second at the landing, and where the tempo comes to rest.
const RATE_LAND: f32 = (intro::LAND_PHASE - 3.0) / (intro::LAND_MS - 375.0) * 1000.0;
const RATE_REST: f32 = 50.0 / 60.0;
/// How fast the tempo glides, in ms.
const GLIDE_MS: f32 = 600.0;

/// The dot's phase `t` ms after the landing; beat points are the whole numbers.
pub fn conduct_phase(t: f32) -> f32 {
    let t = t.max(0.0);
    intro::LAND_PHASE
        + (RATE_REST * t + (RATE_LAND - RATE_REST) * GLIDE_MS * (1.0 - (-t / GLIDE_MS).exp()))
            / 1000.0
}

/// When (ms after the landing) the dot is on beat point `k` counted from the landing (0 is the
/// landing itself).
fn beat_time(k: u32) -> f32 {
    let target = intro::LAND_PHASE + k as f32;
    let (mut lo, mut hi) = (0.0_f32, 60_000.0_f32);
    for _ in 0..40 {
        let mid = (lo + hi) / 2.0;
        if conduct_phase(mid) >= target {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

/// The first beat point at or after `t` ms after the landing (the landing itself at 0).
pub fn next_beat(t: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    let ahead = (conduct_phase(t) - intro::LAND_PHASE).ceil() as u32;
    beat_time(ahead).max(t)
}

/// The phases of the five ghosts behind the conducting dot, newest first: before the landing they
/// are the intro's own.
pub fn conduct_trail(t: f32) -> Vec<f32> {
    intro::TRAIL_MS
        .iter()
        .map(|back| {
            if t - back >= 0.0 {
                conduct_phase(t - back)
            } else {
                intro::phase(intro::LAND_MS + t - back)
            }
        })
        .collect()
}

/// The dot's phase `progress` (0 to 1) of the way into the first screen's figure: from the beat
/// point it was on, on along the path to beat 1, where the status figure rests.
pub fn arrival_phase(from: f32, progress: f32) -> f32 {
    let to_go = (4.0 - from.rem_euclid(4.0)).rem_euclid(4.0);
    from + to_go * progress
}

/// The dot's radius factor while it conducts: ×1.40 on the landing, ×1.30 on each beat after.
pub fn conduct_pop(t: f32) -> f32 {
    let beats = (conduct_phase(t) - intro::LAND_PHASE).floor().max(0.0) as u32;
    let peak = if beats == 0 { 1.40 } else { 1.30 };
    pop(t - beat_time(beats), peak)
}

/// The dot `since` ms after the landing: the beats' own like every figure's, and until one has
/// come the fixed conducting at 50 BPM.
pub fn dot(since: f32, heard: bool, react: &Reaction) -> Dot {
    Dot::follow(heard, react, || Dot {
        phase: conduct_phase(since),
        pop: conduct_pop(since),
        trail: conduct_trail(since),
        breath: breath(since),
    })
}

/// The dot light's alpha while the scene is awaited: it breathes on each beat point.
pub fn breath(t: f32) -> f32 {
    let beats = (conduct_phase(t) - intro::LAND_PHASE).floor().max(0.0) as u32;
    0.3 * (-(t - beat_time(beats)).max(0.0) / 250.0).exp()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every value of a layer, stepped by 1 ms over the whole hand-over, never jumps.
    fn smooth(name: &str, value: impl Fn(f32) -> f32, per_ms: f32) {
        let mut last = value(0.0);
        for ms in 1..=1100 {
            let now = value(ms as f32);
            assert!(
                (now - last).abs() <= per_ms,
                "{name} jumps by {} at {ms} ms",
                (now - last).abs()
            );
            last = now;
        }
    }

    #[test]
    fn every_layer_is_continuous_from_its_start_to_rest() {
        smooth("bloom", bloom_radius, 12.0);
        smooth("exhale", exhale, 0.002);
        smooth("light radius", |h| dot_light(h).0, 3.0);
        smooth("light alpha", |h| dot_light(h).1, 0.006);
        smooth("cover alpha", |h| cover(h).0.alpha, 0.025);
        smooth("cover dy", |h| cover(h).0.dy, 1.0);
        smooth("cover scale", |h| cover(h).0.scale, 0.001);
        smooth("tilt", |h| cover(h).1, 0.02);
        for i in 0..4 {
            smooth("text alpha", move |h| text(i, h).alpha, 0.02);
            smooth("text dy", move |h| text(i, h).dy, 0.4);
        }
        smooth("line", |h| progress(h).0, 0.02);
        smooth("fill", |h| progress(h).1, 0.01);
        smooth("reactions", reactions, 0.012);
    }

    #[test]
    fn every_layer_starts_at_its_start_value_and_ends_at_rest() {
        assert_eq!(bloom_radius(0.0), 0.0);
        assert_eq!(exhale(0.0), 1.04);
        assert_eq!(dot_light(0.0), (LIGHT_FROM, LIGHT_ALPHA));
        let (pose, tilt) = cover(0.0);
        assert_eq!(
            (pose.alpha, pose.dy, pose.scale, tilt),
            (0.0, 40.0, 0.96, COVER_TILT)
        );
        for i in 0..4 {
            assert_eq!(text(i, 0.0).alpha, 0.0);
            assert_eq!(text(i, DONE_MS), Pose::REST);
        }
        assert_eq!(progress(0.0), (0.0, 0.0));
        assert_eq!(reactions(0.0), 0.0);
        let end = DONE_MS;
        assert!((exhale(end) - 1.0).abs() < 1e-6);
        assert_eq!(dot_light(end).1, 0.0);
        assert_eq!(cover(end), (Pose::REST, 0.0));
        assert_eq!(progress(end), (1.0, 1.0));
        assert_eq!(reactions(end), 1.0);
    }

    #[test]
    fn nothing_is_visible_before_its_start() {
        assert_eq!(cover(COVER_START).0.alpha, 0.0);
        assert_eq!(text(0, TEXT_START).alpha, 0.0);
        assert_eq!(text(3, TEXT_START + 3.0 * TEXT_STEP).alpha, 0.0);
        assert_eq!(text(3, TEXT_START + 3.0 * TEXT_STEP - 1.0).alpha, 0.0);
        assert_eq!(progress(LINE_START), (0.0, 0.0));
        assert_eq!(reactions(REACT_START), 0.0);
    }

    #[test]
    fn the_bloom_covers_the_screen_by_800_ms() {
        let corners = [(0.0, 0.0), (1920.0, 0.0), (0.0, 1080.0), (1920.0, 1080.0)];
        let far = corners
            .iter()
            .map(|(x, y)| ((x - ORIGIN.0).powi(2) + (y - ORIGIN.1).powi(2)).sqrt())
            .fold(0.0, f32::max);
        assert!(revealed_radius(BLOOM_MS) >= far, "{far}");
        assert!(bloom_radius(BLOOM_MS) >= BLOOM_RADIUS - 0.5);
        // Nothing is revealed before the bloom starts.
        assert_eq!(revealed_radius(0.0), 0.0);
    }

    #[test]
    fn the_whole_hand_over_is_done_within_a_second() {
        // The last thing to settle is the reactions' gain.
        const { assert!(REACT_START + REACT_MS <= DONE_MS) };
        const { assert!(TEXT_START + TEXT_STEP * 3.0 + TEXT_MS <= DONE_MS) };
        const { assert!(FILL_START + FILL_MS <= DONE_MS) };
        const { assert!(COVER_START + COVER_MS <= DONE_MS) };
        const { assert!(intro::FLIGHT_MS <= DONE_MS) };
    }

    #[test]
    fn the_figure_has_landed_on_its_place_by_700_ms() {
        assert_eq!(intro::flight(700.0), 1.0);
        assert_eq!(
            intro::flight_box(intro::flight(700.0), (100.0, 200.0, 32.0)),
            (100.0, 200.0, 32.0)
        );
    }

    #[test]
    fn a_scene_ready_on_the_landing_starts_the_hand_over_there() {
        assert_eq!(next_beat(0.0), 0.0);
    }

    #[test]
    fn a_late_scene_starts_the_hand_over_on_the_next_beat_point_within_one_beat() {
        // Whenever it arrives, the trigger is a whole beat point of the dot's phase, no later than
        // one beat after the arrival.
        for t in (1..8_000).step_by(7) {
            let t = t as f32;
            let start = next_beat(t);
            assert!(start >= t, "{t}");
            let phase = conduct_phase(start) - intro::LAND_PHASE;
            assert!((phase - phase.round()).abs() < 0.01, "{t}: phase {phase}");
            let beat = beat_time(phase.round() as u32 + 1) - beat_time(phase.round() as u32);
            assert!(start - t <= beat + 1.0, "{t}: waits {}", start - t);
        }
    }

    #[test]
    fn the_conducting_dot_slows_toward_50_bpm_and_pops_on_each_beat() {
        let late = beat_time(20) - beat_time(19);
        assert!((late - 1200.0).abs() < 30.0, "{late}");
        assert!(conduct_phase(0.0) == intro::LAND_PHASE);
        assert!(conduct_pop(beat_time(3) + 35.0) > 1.29);
        assert!(conduct_pop(0.0 + 35.0) > 1.39);
        assert!(conduct_pop(beat_time(3) + 600.0) < 1.05);
        assert!(breath(beat_time(10)) > 0.29 && breath(beat_time(10) + 1000.0) < 0.01);
    }

    fn close(got: f32, want: f32) -> bool {
        (got - want).abs() < 1e-3
    }

    #[test]
    fn the_bloom_runs_from_0_to_1_with_its_radius() {
        assert_eq!(bloom(0.0), 0.0);
        assert!(bloom(BLOOM_MS) > 0.99);
        assert!(close(bloom(200.0), bloom_radius(200.0) / BLOOM_RADIUS));
    }

    #[test]
    fn the_dots_light_grows_and_fades_on_the_way() {
        let t = Curve::Out.at(0.5);
        let (radius, alpha) = dot_light(250.0);
        assert!(close(radius, 20.0 + 220.0 * t), "{radius}");
        assert!(close(alpha, 0.6 * (1.0 - t)), "{alpha}");
    }

    #[test]
    fn the_tempo_glides_from_the_intros_to_50_bpm() {
        let land = (intro::LAND_PHASE - 3.0) / (intro::LAND_MS - 375.0) * 1000.0;
        let rest = 50.0 / 60.0;
        for t in [0.0_f32, 100.0, 600.0, 3_000.0] {
            let turns = rest * t + (land - rest) * 600.0 * (1.0 - (-t / 600.0).exp());
            let want = intro::LAND_PHASE + turns / 1000.0;
            assert!(close(conduct_phase(t), want), "{t}: {}", conduct_phase(t));
        }
    }

    #[test]
    fn the_trail_is_the_dots_own_past_and_before_the_landing_the_intros() {
        for t in [0.0_f32, 30.0, 45.0, 500.0] {
            let want: Vec<f32> = intro::TRAIL_MS
                .iter()
                .map(|back| {
                    if t < *back {
                        intro::phase(intro::LAND_MS - (back - t))
                    } else {
                        conduct_phase(t - back)
                    }
                })
                .collect();
            let got = conduct_trail(t);
            assert_eq!(got.len(), want.len());
            assert!(
                got.iter().zip(&want).all(|(a, b)| close(*a, *b)),
                "{t}: {got:?}"
            );
        }
    }

    #[test]
    fn the_dot_goes_on_forward_to_beat_1() {
        assert!(close(arrival_phase(5.5, 0.0), 5.5));
        assert!(close(arrival_phase(5.5, 0.5), 6.75));
        assert!(close(arrival_phase(5.5, 1.0), 8.0));
        assert!(close(arrival_phase(4.0, 1.0), 4.0));
    }

    #[test]
    fn the_dots_light_breathes_out_after_a_beat() {
        let got = breath(beat_time(2) + 250.0);
        assert!(close(got, 0.3 * (-1.0_f32).exp()), "{got}");
    }

    #[test]
    fn the_dot_follows_real_beats_when_there_are_some() {
        use crate::react::Reaction;
        // No beats: the fixed conducting.
        let quiet = Reaction::REST;
        assert!(!Dot::heard(&quiet));
        let d = dot(1500.0, false, &quiet);
        assert_eq!(d.phase, conduct_phase(1500.0));
        assert_eq!(d.pop, conduct_pop(1500.0));
        assert_eq!(d.trail, conduct_trail(1500.0));
        assert_eq!(d.breath, breath(1500.0));
        // A beat has come: the figure's own reaction, as the status figure does it.
        let beat = Reaction {
            conduct: 1.5,
            pop: 1.25,
            ..Reaction::REST
        };
        assert!(Dot::heard(&beat));
        let d = dot(1500.0, true, &beat);
        assert_eq!((d.phase, d.pop), (1.5, 1.25));
        assert!(d.trail.is_empty());
        assert!(d.breath > 0.0 && d.breath <= 0.3, "{}", d.breath);
        // On beat 1 the dot rests at 0 but pops: still live.
        let down = Reaction {
            pop: 1.3,
            ..Reaction::REST
        };
        assert!(Dot::heard(&down));
        // Latched: between two beats the reaction is at rest again, the dot stays the beats'.
        let d = dot(1500.0, true, &Reaction::REST);
        assert_eq!((d.phase, d.pop), (0.0, 1.0));
    }
}
