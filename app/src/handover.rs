//! The hand-over from the start intro to the first screen, as pure numbers (spec 7.7 a): while the
//! screen is not ready the figure goes on conducting in the centre, and its flight onto the screen
//! waits for the next beat point.

use crate::figure::{pop, Dot};
use crate::intro;
use crate::react::Reaction;

/// Where the waiting dot's light glows from: the dot's landing point on the 1920 x 1080 screen.
pub const ORIGIN: (f32, f32) = (960.0, 606.0);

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
