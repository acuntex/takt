//! The floor below the plane: the whole width always, and the played part lighter up to the
//! progress edge, which crosses the screen once per track. A kick lifts its brightness and sends two
//! runners outwards along the plane. Pure: rectangles and colours.

use super::colours::Scene;
use super::layout::{Layout, CENTRE};
use crate::bar::{Place, GUESS};
use crate::draw::{Rect, HEIGHT, WIDTH};
use crate::music::{FPeak, Facts, Source};
use crate::palette::{luma, set_luma};
use crate::viz::Band;

type Rgb = [u8; 3];

/// Brightness a full kick adds to both fields of the floor (G1: 14 was too hard on the panel).
pub const KICK_GAIN: f32 = 7.0;
/// A kick's envelope: a linear rise this long, then an exponential fall with this time constant.
const RISE: f32 = 0.03;
const FALL: f32 = 0.25;
/// A kick closer than this to the last one taken is dropped, so the floor steps at most four times
/// a second.
const GAP: f32 = 0.25;
/// A kick older than this has died away.
const KEEP: f32 = 1.0;
/// Before beats are known, a kick has this share of its onset's strength; after, the softest beat
/// still gives `SOFT` of it.
const ONSETS_SHARE: f32 = 0.6;
const SOFT: f32 = 0.3;
/// Runners: how long they run, where their near end starts and how fast it moves, their length
/// and height at no and more strength, and their top under the plane.
const RUNNER_SECS: f32 = 0.45;
const RUNNER_START: f32 = 152.0;
const RUNNER_SPEED: f32 = 1500.0;
const RUNNER_LENGTH: (f32, f32) = (90.0, 170.0);
const RUNNER_HEIGHT: (f32, f32) = (10.0, 16.0);
const RUNNER_TOP: f32 = 8.0;

/// The server's spectrum: its axis (HTK mel) from this to this many hertz.
const MEL_FROM: f32 = 30.0;
const MEL_TO: f32 = 16_000.0;
/// The markers of the dominant frequency: the screen's half width they slide over, their width,
/// height at no and more amplitude, top under the plane, and the amplitude they need to show.
const MARKER_SPAN: f32 = 960.0;
const MARKER_WIDTH: f32 = 56.0;
const MARKER_HEIGHT: (f32, f32) = (10.0, 10.0);
const MARKER_TOP: f32 = 42.0;
const MARKER_LEAST: f32 = 0.05;
/// The line of a known one: its height, how long it shows, and the shortest bar it shows for.
const LINE: f32 = 6.0;
const LINE_SECS: f32 = 0.15;
const LINE_BAR: f32 = 1.2;

/// A kick taken: how long ago and how strong, with the beat reaction's share in it.
#[derive(Debug, Clone, Copy)]
struct Kick {
    age: f32,
    strength: f32,
}

/// The kicks of the last second, from the low onsets.
#[derive(Debug)]
pub struct Kicks {
    kicks: Vec<Kick>,
    /// The age of the last kick taken. The same onset seen again is never further from it than
    /// the gap, so this tells a new one too.
    taken: f32,
}

impl Kicks {
    pub fn new() -> Self {
        Self {
            kicks: Vec::new(),
            taken: f32::INFINITY,
        }
    }

    /// On by `dt` seconds; `facts` are the music's at this moment, if it plays, and `share` is the
    /// beat reaction's gain behind the loudness gate.
    pub fn step(&mut self, dt: f32, facts: Option<&Facts>, share: f32) {
        for kick in &mut self.kicks {
            kick.age += dt;
        }
        self.kicks.retain(|kick| kick.age < KEEP);
        self.taken += dt;
        let Some((facts, low)) = facts.and_then(|f| Some((f, f.onsets[Band::Low as usize]?)))
        else {
            return;
        };
        if self.taken - low.age < GAP {
            return;
        }
        let strength = low.strength * share * beat_share(facts);
        if strength > 0.0 {
            self.kicks.push(Kick {
                age: low.age,
                strength,
            });
            self.taken = low.age;
        }
    }

    /// The floor's lift, 0 to 1: the strongest kick's envelope now.
    pub fn level(&self) -> f32 {
        let lift = |kick: &Kick| kick.strength * envelope(kick.age);
        self.kicks.iter().map(lift).fold(0.0, f32::max).min(1.0)
    }

    /// The runners of the kicks that still run, two each.
    pub fn runners(&self, layout: Layout) -> Vec<Rect> {
        let (centre, top) = (layout.x(CENTRE), layout.plane() + RUNNER_TOP);
        let mut rects = Vec::new();
        for kick in self
            .kicks
            .iter()
            .filter(|k| (0.0..RUNNER_SECS).contains(&k.age))
        {
            let s = kick.strength.min(1.0);
            let near = RUNNER_START + RUNNER_SPEED * kick.age;
            let w = (RUNNER_LENGTH.0 + RUNNER_LENGTH.1 * s) * (1.0 - kick.age / RUNNER_SECS);
            let h = RUNNER_HEIGHT.0 + RUNNER_HEIGHT.1 * s;
            for x in [centre - near - w, centre + near] {
                rects.push(Rect { x, y: top, w, h });
            }
        }
        rects
    }
}

/// Mel of `hz`, as the server spaces its bands.
fn mel(hz: f32) -> f32 {
    2595.0 * (1.0 + hz / 700.0).log10()
}

/// Where `hz` lies on the spectrum's axis, 0 at its low end and 1 at its high end; `None` for no
/// frequency.
pub fn position(hz: f32) -> Option<f32> {
    if !(hz.is_finite() && hz > 0.0) {
        return None;
    }
    let (lo, hi) = (mel(MEL_FROM), mel(MEL_TO));
    Some(((mel(hz) - lo) / (hi - lo)).clamp(0.0, 1.0))
}

/// The two markers of the dominant frequency, mirrored about the axis below the ridge's band of
/// that frequency; `None` while it is weak, unheard, or the beat reaction is off.
pub fn markers(layout: Layout, f_peak: FPeak, share: f32) -> Option<[Rect; 2]> {
    let amplitude = f_peak.amplitude.min(1.0) * share;
    if amplitude.is_nan() || amplitude <= MARKER_LEAST {
        return None;
    }
    let off = position(f_peak.hz)? * MARKER_SPAN;
    let (centre, h) = (
        layout.x(CENTRE),
        MARKER_HEIGHT.0 + MARKER_HEIGHT.1 * amplitude,
    );
    let at = |x: f32| Rect {
        x: x - MARKER_WIDTH / 2.0,
        y: layout.plane() + MARKER_TOP,
        w: MARKER_WIDTH,
        h,
    };
    Some([at(centre - off), at(centre + off)])
}

/// The line on the plane while a known one sounds, if its bar is long enough to bear it.
pub fn line(layout: Layout, facts: &Facts, place: Option<Place>, share: f32) -> Option<Rect> {
    let beat = facts.beats[0].filter(|b| b.downbeat && b.age < LINE_SECS && share > 0.0)?;
    let interval = match (facts.next, facts.beats[1]) {
        (Some(next), _) => next.ahead + beat.age,
        (None, Some(before)) => before.age - beat.age,
        (None, None) => return None,
    };
    let count = place.map_or(GUESS, |place| place.count);
    (interval * count as f32 >= LINE_BAR).then(|| Rect {
        x: 0.0,
        y: layout.plane(),
        w: WIDTH as f32,
        h: LINE,
    })
}

/// The share of an onset's strength that kicks: before beats are known a fixed one, after it the
/// newest beat's strength decides.
fn beat_share(facts: &Facts) -> f32 {
    match (facts.source, facts.beats[0]) {
        (Source::Server | Source::Pulse, Some(beat)) => SOFT + (1.0 - SOFT) * beat.strength,
        _ => ONSETS_SHARE,
    }
}

/// A kick's envelope `age` seconds after it: a linear rise, then an exponential fall.
fn envelope(age: f32) -> f32 {
    if age < 0.0 {
        0.0
    } else if age < RISE {
        age / RISE
    } else {
        (-(age - RISE) / FALL).exp()
    }
}

/// The floor's two fields with `kick` (0 to 1) on them: not played and played.
pub fn colours(scene: &Scene, kick: f32) -> (Rgb, Rgb) {
    let lift = |c: Rgb| {
        if kick <= 0.0 {
            c
        } else {
            set_luma(c, luma(c) + KICK_GAIN * kick.min(1.0))
        }
    };
    (lift(scene.floor), lift(scene.floor_played))
}

/// The whole floor and its played part.
pub fn rects(layout: Layout, progress: f32) -> (Rect, Rect) {
    let (w, h) = (WIDTH as f32, HEIGHT as f32);
    let top = layout.plane();
    let floor = Rect {
        x: 0.0,
        y: top,
        w,
        h: h - top,
    };
    let edge = layout.x(w * progress.clamp(0.0, 1.0)).clamp(0.0, w);
    (floor, Rect { w: edge, ..floor })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::music::{Beat, FPeak, Hit};
    use crate::plane::layout::DRIFT;
    use crate::react::BANDS;

    /// Music from `source` with a beat of `beat` strength, and a low onset `age` old.
    fn music(source: Source, beat: f32, onset: Option<(f32, f32)>) -> Facts {
        let beats = match source {
            Source::Onsets => [None; 3],
            _ => [
                Some(Beat {
                    id: 1,
                    age: 0.0,
                    strength: beat,
                    downbeat: false,
                }),
                None,
                None,
            ],
        };
        let mut onsets = [None; 3];
        onsets[Band::Low as usize] = onset.map(|(age, strength)| Hit { age, strength });
        Facts {
            source,
            confidence: 1.0,
            downbeats: false,
            beats,
            next: None,
            onsets,
            levels: [0.0; BANDS],
            f_peak: FPeak {
                hz: 0.0,
                amplitude: 0.0,
            },
            loudness: 0.5,
            gate: true,
            energy: 0.5,
        }
    }

    /// Steps of `dt` up to `secs`, with a low onset at each of `at` (seconds), its age as the
    /// music would report it; the level after each step.
    fn play(at: &[f32], secs: f32, share: f32) -> (Kicks, Vec<(f32, f32)>) {
        let (mut kicks, dt) = (Kicks::new(), 0.01);
        let mut seen = Vec::new();
        for i in 1..=(secs / dt).round() as usize {
            let now = i as f32 * dt;
            let last = at
                .iter()
                .copied()
                .filter(|&t| t <= now)
                .fold(None, |_, t| Some(t));
            let facts = music(Source::Onsets, 0.0, last.map(|t| (now - t, 1.0)));
            kicks.step(dt, Some(&facts), share);
            seen.push((now, kicks.level()));
        }
        (kicks, seen)
    }

    /// The level at `t` in a play.
    fn at(seen: &[(f32, f32)], t: f32) -> f32 {
        seen.iter()
            .find(|(now, _)| (now - t).abs() < 0.005)
            .unwrap()
            .1
    }

    /// The frequency at `share` of the way along the server's mel axis.
    fn hz_at(share: f32) -> f32 {
        let (lo, hi) = (mel(MEL_FROM), mel(MEL_TO));
        700.0 * (10f32.powf((lo + share * (hi - lo)) / 2595.0) - 1.0)
    }

    #[test]
    fn a_frequency_lies_under_its_band() {
        use crate::plane::ridge::{BAND, FLANK};
        let layout = Layout {
            dx: -DRIFT.0,
            dy: DRIFT.1,
        };
        let centre = layout.x(CENTRE);
        for i in 0..BANDS {
            let f_peak = FPeak {
                hz: hz_at((i as f32 + 0.5) / BANDS as f32),
                amplitude: 1.0,
            };
            let [left, right] = markers(layout, f_peak, 1.0).unwrap();
            let plateau = i as f32 * BAND + FLANK..(i + 1) as f32 * BAND - FLANK;
            let off = right.x + right.w / 2.0 - centre;
            assert!(plateau.contains(&off), "band {i}: {off}");
            assert!((centre - (left.x + left.w / 2.0) - off).abs() < 1e-3);
        }
    }

    #[test]
    fn markers_hide_when_weak_or_unheard() {
        let layout = Layout::at(0.0);
        let peak = |hz, amplitude| FPeak { hz, amplitude };
        assert!(markers(layout, peak(440.0, MARKER_LEAST), 1.0).is_none());
        assert!(markers(layout, peak(0.0, 1.0), 1.0).is_none());
        assert!(markers(layout, peak(f32::NAN, 1.0), 1.0).is_none());
        assert!(markers(layout, peak(440.0, 1.0), 0.0).is_none());
        let [left, right] = markers(layout, peak(20_000.0, 1.0), 1.0).unwrap();
        assert!(left.x + left.w / 2.0 >= 0.0 - 1e-3);
        assert!(right.x + right.w / 2.0 <= WIDTH as f32 + 1e-3);
        assert_eq!(position(20_000.0), Some(1.0));
        assert_eq!(position(10.0), Some(0.0));
    }

    #[test]
    fn markers_grow_with_the_amplitude() {
        let layout = Layout {
            dx: 0.0,
            dy: DRIFT.1,
        };
        let peak = |amplitude| FPeak {
            hz: 440.0,
            amplitude,
        };
        let [half, _] = markers(layout, peak(0.5), 1.0).unwrap();
        let [full, _] = markers(layout, peak(1.0), 1.0).unwrap();
        assert!(full.h > half.h);
        assert_eq!(full.w, MARKER_WIDTH);
        assert_eq!(full.y, layout.plane() + MARKER_TOP);
        assert!((half.h - (MARKER_HEIGHT.0 + MARKER_HEIGHT.1 * 0.5)).abs() < 1e-3);
        let [soft, _] = markers(layout, peak(1.0), 0.5).unwrap();
        assert_eq!(soft.h, half.h, "the beat reaction scales them");
    }

    /// A one `age` old, flagged or not, the next beat `interval` after it.
    fn one(age: f32, flagged: bool, interval: f32) -> Facts {
        let mut facts = music(Source::Server, 1.0, None);
        facts.downbeats = true;
        facts.beats[0] = Some(Beat {
            id: 1,
            age,
            strength: 1.0,
            downbeat: flagged,
        });
        facts.next = Some(crate::music::Next {
            ahead: interval - age,
            strength: 1.0,
            downbeat: false,
        });
        facts
    }

    #[test]
    fn a_known_one_draws_the_line() {
        let four = Some(Place {
            beat: 1,
            count: 4,
            metre: Some(4),
            w: 1.0,
            known: true,
            last: false,
        });
        for (dx, dy) in [(-DRIFT.0, -DRIFT.1), (DRIFT.0, DRIFT.1)] {
            let layout = Layout { dx, dy };
            let rect = line(layout, &one(0.05, true, 0.5), four, 1.0).unwrap();
            assert_eq!((rect.x, rect.w), (0.0, WIDTH as f32));
            assert_eq!((rect.y, rect.h), (layout.plane(), LINE));
        }
        let layout = Layout::at(0.0);
        assert!(line(layout, &one(LINE_SECS, true, 0.5), four, 1.0).is_none());
        assert!(line(layout, &one(0.05, false, 0.5), four, 1.0).is_none());
        assert!(line(layout, &one(0.05, true, 0.5), four, 0.0).is_none());
        // Four beats of 0.29 s: a bar under 1.2 s.
        assert!(line(layout, &one(0.05, true, 0.29), four, 1.0).is_none());
        // Without a place the guessed four count; without a next beat the last two tell.
        assert!(line(layout, &one(0.05, true, 0.31), None, 1.0).is_some());
        let mut two = one(0.05, true, 0.5);
        two.next = None;
        two.beats[1] = Some(Beat {
            id: 0,
            age: 0.55,
            strength: 1.0,
            downbeat: false,
        });
        assert!(line(layout, &two, four, 1.0).is_some());
        // 0.25 s between the last two: a bar of 1 s.
        two.beats[1] = Some(Beat {
            id: 0,
            age: 0.3,
            strength: 1.0,
            downbeat: false,
        });
        assert!(
            line(layout, &two, four, 1.0).is_none(),
            "the bar is too short"
        );
        two.beats[1] = None;
        assert!(line(layout, &two, four, 1.0).is_none(), "no interval known");
    }

    #[test]
    fn kicks_closer_than_the_gap_do_not_step_the_floor() {
        let (_, seen) = play(&[0.1, 0.2, 0.3], 0.7, 1.0);
        // After the first rise the level only falls while the two close onsets come.
        let peak = at(&seen, 0.1 + RISE);
        for pair in seen.windows(2).filter(|p| p[0].0 >= 0.1 + RISE) {
            assert!(pair[1].1 <= pair[0].1 + 1e-6, "{pair:?}");
        }
        assert!(peak > 0.5);
        let (_, seen) = play(&[0.1, 0.1 + GAP + 0.01], 0.7, 1.0);
        let second = 0.1 + GAP + 0.01;
        assert!(
            at(&seen, second + RISE) > at(&seen, second - 0.01),
            "a second kick"
        );
    }

    #[test]
    fn an_onset_heard_late_still_keeps_the_gap() {
        // A kick at 0; the next onset sounded at 0.1 s but is first reported at 0.2 s, 0.1 s old.
        let mut kicks = Kicks::new();
        kicks.step(
            0.01,
            Some(&music(Source::Onsets, 0.0, Some((0.0, 1.0)))),
            1.0,
        );
        kicks.step(
            0.19,
            Some(&music(Source::Onsets, 0.0, Some((0.1, 1.0)))),
            1.0,
        );
        assert_eq!(kicks.kicks.len(), 1, "0.1 s after the last kick");
        // Reported at 0.4 s, 0.1 s old: it sounded 0.3 s after the first, past the gap.
        let mut kicks = Kicks::new();
        kicks.step(
            0.01,
            Some(&music(Source::Onsets, 0.0, Some((0.0, 1.0)))),
            1.0,
        );
        kicks.step(
            0.39,
            Some(&music(Source::Onsets, 0.0, Some((0.1, 1.0)))),
            1.0,
        );
        assert_eq!(kicks.kicks.len(), 2);
    }

    #[test]
    fn a_kick_exactly_the_gap_later_counts() {
        let mut kicks = Kicks::new();
        kicks.step(
            0.0,
            Some(&music(Source::Onsets, 0.0, Some((0.0, 1.0)))),
            1.0,
        );
        kicks.step(
            GAP,
            Some(&music(Source::Onsets, 0.0, Some((0.0, 1.0)))),
            1.0,
        );
        assert_eq!(kicks.kicks.len(), 2);
    }

    #[test]
    fn the_same_onset_reported_past_the_gap_is_one_kick() {
        let mut kicks = Kicks::new();
        for i in 0..100 {
            let age = i as f32 * 0.01;
            kicks.step(
                0.01,
                Some(&music(Source::Onsets, 0.0, Some((age, 1.0)))),
                1.0,
            );
        }
        assert_eq!(kicks.kicks.len(), 1);
    }

    #[test]
    fn a_kick_is_gone_once_it_is_kept_no_longer() {
        let mut kicks = Kicks::new();
        kicks.kicks.push(Kick {
            age: KEEP / 2.0,
            strength: 1.0,
        });
        kicks.step(KEEP / 2.0, None, 1.0);
        assert_eq!(kicks.level(), 0.0);
        assert!(kicks.kicks.is_empty());
    }

    #[test]
    fn the_envelope_is_nothing_before_the_kick() {
        assert_eq!(envelope(-0.1), 0.0);
        assert_eq!(envelope(RISE / 2.0), 0.5);
        assert_eq!(envelope(RISE + FALL), (-1.0f32).exp());
    }

    #[test]
    fn a_locked_kick_has_its_share_of_the_beat() {
        let beat = |strength| {
            let facts = music(Source::Server, strength, None);
            beat_share(&facts)
        };
        assert_eq!(beat(0.0), SOFT);
        assert_eq!(beat(1.0), 1.0);
        assert!((beat(0.5) - (SOFT + 1.0) / 2.0).abs() < 1e-6);
        assert_eq!(beat_share(&music(Source::Onsets, 1.0, None)), ONSETS_SHARE);
    }

    #[test]
    fn a_runner_has_its_place_length_and_height() {
        let layout = Layout {
            dx: DRIFT.0,
            dy: 0.0,
        };
        let centre = layout.x(CENTRE);
        let (age, strength) = (0.1, 0.5);
        let mut kicks = Kicks::new();
        kicks.kicks.push(Kick { age, strength });
        let r = kicks.runners(layout);
        let near = RUNNER_START + RUNNER_SPEED * age;
        let w = (RUNNER_LENGTH.0 + RUNNER_LENGTH.1 * strength) * (1.0 - age / RUNNER_SECS);
        let h = RUNNER_HEIGHT.0 + RUNNER_HEIGHT.1 * strength;
        let close = |a: f32, b: f32| (a - b).abs() < 1e-3;
        let (left, right) = (r[0], r[1]);
        assert!(close(right.x, centre + near) && close(left.x + left.w, centre - near));
        assert!(close(right.w, w) && close(right.h, h), "{right:?}");
    }

    #[test]
    fn the_same_onset_seen_again_is_one_kick() {
        let (kicks, seen) = play(&[0.05], 0.5, 1.0);
        assert_eq!(kicks.kicks.len(), 1);
        let top = seen.iter().map(|s| s.1).fold(0.0, f32::max);
        assert!((top - ONSETS_SHARE).abs() < 0.01, "{top}");
    }

    #[test]
    fn the_envelope_rises_then_dies_away() {
        let (_, seen) = play(&[0.1], 1.3, 1.0);
        assert_eq!(at(&seen, 0.05), 0.0);
        assert!(at(&seen, 0.1 + RISE / 2.0) < at(&seen, 0.1 + RISE));
        let top = seen.iter().map(|s| s.1).fold(0.0, f32::max);
        assert!(
            (at(&seen, 0.1 + RISE) - top).abs() < 0.05,
            "highest after the rise"
        );
        assert!(at(&seen, 0.1 + RISE + FALL) < top / 2.5);
        assert_eq!(at(&seen, 0.1 + KEEP + 0.05), 0.0);
    }

    #[test]
    fn a_locked_kick_follows_the_beat_s_strength() {
        let top = |source, beat| {
            let mut kicks = Kicks::new();
            kicks.step(0.01, Some(&music(source, beat, Some((0.0, 1.0)))), 1.0);
            kicks.step(RISE, Some(&music(source, beat, Some((RISE, 1.0)))), 1.0);
            kicks.level()
        };
        assert!(top(Source::Server, 1.0) > top(Source::Server, 0.2));
        assert!(top(Source::Pulse, 1.0) > top(Source::Pulse, 0.2));
        assert!(
            top(Source::Server, 0.0) > 0.0,
            "the softest beat still kicks"
        );
        assert!((top(Source::Onsets, 1.0) - ONSETS_SHARE).abs() < 1e-3);
    }

    #[test]
    fn off_or_quiet_leaves_the_floor_still() {
        let (kicks, seen) = play(&[0.1, 0.5], 0.6, 0.0);
        assert!(seen.iter().all(|s| s.1 == 0.0));
        assert!(kicks.runners(Layout::at(0.0)).is_empty());
        let (_, half) = play(&[0.1], 0.3, 0.5);
        let (_, full) = play(&[0.1], 0.3, 1.0);
        assert!(at(&half, 0.15) < at(&full, 0.15));
    }

    #[test]
    fn steps_without_facts_let_a_kick_die() {
        let (mut kicks, _) = play(&[0.1], 0.15, 1.0);
        assert!(kicks.level() > 0.0 && !kicks.runners(Layout::at(0.0)).is_empty());
        for _ in 0..120 {
            kicks.step(0.01, None, 1.0);
        }
        assert_eq!(kicks.level(), 0.0);
        assert!(kicks.runners(Layout::at(0.0)).is_empty());
    }

    #[test]
    fn the_floor_rises_by_the_kick_gain() {
        let colours_ = crate::status::Colors {
            primary: Some([194, 54, 122]),
            background_dark: Some([58, 16, 48]),
            ..Default::default()
        };
        let scene = crate::plane::colours::derive(Some(&colours_));
        assert_eq!(colours(&scene, 0.0), (scene.floor, scene.floor_played));
        let (floor, played) = colours(&scene, 1.0);
        for (lit, rest) in [(floor, scene.floor), (played, scene.floor_played)] {
            let lift = luma(lit) - luma(rest);
            assert!((lift - KICK_GAIN).abs() < 1.5, "{lift}");
        }
        let half = luma(colours(&scene, 0.5).0) - luma(scene.floor);
        assert!((half - KICK_GAIN / 2.0).abs() < 1.0, "{half}");
    }

    #[test]
    fn two_runners_shoot_outwards_and_leave() {
        let layout = Layout {
            dx: DRIFT.0,
            dy: -DRIFT.1,
        };
        let centre = layout.x(CENTRE);
        let runners = |kicks: &Kicks| {
            let r = kicks.runners(layout);
            assert_eq!(r.len(), 2);
            let (left, right) = if r[0].x < r[1].x {
                (r[0], r[1])
            } else {
                (r[1], r[0])
            };
            assert!(
                (centre - (left.x + left.w) - (right.x - centre)).abs() < 1e-3,
                "mirrored"
            );
            assert_eq!(left.y, layout.plane() + RUNNER_TOP);
            assert_eq!((left.w, left.h), (right.w, right.h));
            right
        };
        let (mut kicks, _) = play(&[0.0], 0.05, 1.0);
        let early = runners(&kicks);
        for _ in 0..20 {
            kicks.step(0.01, None, 1.0);
        }
        let later = runners(&kicks);
        assert!(later.x > early.x && later.w < early.w);
        for _ in 0..((RUNNER_SECS / 0.01) as usize) {
            kicks.step(0.01, None, 1.0);
        }
        assert!(kicks.runners(layout).is_empty());
    }

    #[test]
    fn the_floor_covers_the_width_at_every_drift() {
        let (w, h) = (WIDTH as f32, HEIGHT as f32);
        for (dx, dy) in [(-DRIFT.0, -DRIFT.1), (0.0, 0.0), (DRIFT.0, DRIFT.1)] {
            let layout = Layout { dx, dy };
            for progress in [0.0, 0.5, 1.0] {
                let (floor, played) = rects(layout, progress);
                assert_eq!((floor.x, floor.w), (0.0, w));
                assert_eq!(floor.y, layout.plane());
                assert_eq!(floor.y + floor.h, h);
                assert_eq!((played.x, played.y, played.h), (floor.x, floor.y, floor.h));
                let edge = (w * progress + dx).clamp(0.0, w);
                assert_eq!(played.w, edge, "progress {progress} drift {dx}");
            }
        }
    }

    #[test]
    fn the_edge_moves_with_the_stage_and_never_leaves_the_screen() {
        let left = Layout {
            dx: -DRIFT.0,
            dy: 0.0,
        };
        let right = Layout {
            dx: DRIFT.0,
            dy: 0.0,
        };
        assert!(rects(left, 0.5).1.w < rects(right, 0.5).1.w);
        assert_eq!(rects(right, 1.0).1.w, WIDTH as f32);
        assert_eq!(rects(left, 0.0).1.w, 0.0);
        assert_eq!(rects(right, 2.0).1.w, WIDTH as f32);
    }
}
