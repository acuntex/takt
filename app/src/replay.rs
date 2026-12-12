//! Offline replay of recorded `viz` runs through the real reaction engine (spec 7.4b): the
//! calibration is judged by numbers, not by eye. A run is a list of the daemon's `viz` events with
//! their arrival times (what `scripts/viz/record.js` writes); the replay feeds them to the queue
//! and the engine as the screen does, steps at 60 Hz and measures against one table of criteria.
//! Tests only: nothing here ships.
//!
//! | Criterion                          | Music          | Click track | Fade      |
//! | ---------------------------------- | -------------- | ----------- | --------- |
//! | Quiet share of the time            | at most 10 %   | 0 %         | any       |
//! | Dance energy at an end (0.02/0.98) | at most 15 %   | any         | any       |
//! | Beats that pop (outside quiet)     | at least 90 %  | at least 90 % | any      |
//! | Band gains                         | inside 0.6-1.6 | same        | same      |
//! | Mean band gain on music            | 0.7 to 1.5     | any         | any       |
//! | Effects rising after a clear       | none (3.5 s), hermetic streams only | | |
//! | Effects rising after a pause       | none until 3.5 s after the resume | same | same |
//! | The run ends quiet (the fade's tail)| any           | any         | yes       |
//!
//! The hermetic streams below pin the quiet entry, the pop rate, the pause (the queue's flush; the
//! engine's own release, on a pause and on a clear, is covered by `react.rs`), the daemon's clear (the queue drops its frames)
//! and the fade; the gain clamps and the quiet limit are pinned by the unit tests of `calib.rs` and show
//! up here only on a recorded corpus. The clear window assumes the next stream is silent at first,
//! so a recorded run only prints `rise_after_clear` (its new track starts within a second).

use std::time::{Duration, Instant};

use crate::calib;
use crate::dance::Dancer;
use crate::react::{Engine, Intensity, BANDS, LEAD};
use crate::viz::{Batch, Clear, Data, Queue};

/// One recorded `viz` event: when it arrived (ms on any clock) and its JSON.
pub struct Recorded {
    pub t_ms: f64,
    pub json: String,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Options {
    /// A pause at this time (ms from the start) lasting this long (ms); the screen drops what was
    /// announced and lets the effects go, then plays on.
    pub pause: Option<(f64, f64)>,
}

#[derive(Debug, Default)]
pub struct Report {
    pub seconds: f32,
    pub quiet_share: f32,
    /// Whether the run ends quiet (the fade's tail).
    pub ends_quiet: bool,
    pub flat_share: f32,
    pub beats: usize,
    pub pop_rate: f32,
    pub gain: (f32, f32),
    /// The mean gain of every band over the run.
    pub gains_mean: [f32; BANDS],
    /// The largest rise of any effect above where it stood 100 ms after a clear (until 3.5 s
    /// later), and after a pause (from 100 ms after it to 3.5 s after the resume).
    pub rise_after_clear: f32,
    pub rise_after_pause: f32,
    /// The largest step of one effect between two frames at 60 Hz, with the time (ms from the
    /// start) it happened: the dot's walk on its loop (the short way round), the cover's tilt in
    /// degrees and the dot's pop. A jump the eye sees is a large step here.
    pub step_conduct: (f32, f64),
    pub step_sway: (f32, f64),
    pub step_pop: (f32, f64),
    /// Every step beyond a jump's size: (ms, effect, step, value before, value after).
    pub jumps: Vec<(f64, &'static str, f32, f32, f32)>,
}

#[derive(Clone, Copy)]
pub enum Kind {
    Music,
    Click,
    Fade,
}

/// What the table above asks of a report; the failures, as words.
pub fn failures(r: &Report, kind: Kind) -> Vec<String> {
    let mut out = Vec::new();
    let mut check = |ok: bool, what: String| {
        if !ok {
            out.push(what);
        }
    };
    match kind {
        Kind::Music => {
            check(r.quiet_share <= 0.10, format!("quiet {:.3}", r.quiet_share));
            check(r.flat_share <= 0.15, format!("flat {:.3}", r.flat_share));
        }
        Kind::Click => check(r.quiet_share == 0.0, format!("quiet {:.3}", r.quiet_share)),
        Kind::Fade => check(r.ends_quiet, "the tail did not go quiet".to_owned()),
    }
    if !matches!(kind, Kind::Fade) {
        check(r.pop_rate >= 0.90, format!("pop rate {:.3}", r.pop_rate));
    }
    check(
        r.gain.0 >= 0.6 - 1e-6 && r.gain.1 <= 1.6 + 1e-6,
        format!("gains {:?}", r.gain),
    );
    // On music the settled gains stay inside the clamps' middle: a band pinned at a clamp means
    // the target and the stream do not meet.
    if matches!(kind, Kind::Music) {
        check(
            r.gains_mean.iter().all(|g| (0.7..=1.5).contains(g)),
            format!("mean gains {:?}", r.gains_mean),
        );
    }
    check(
        r.rise_after_pause <= 0.02,
        format!("rise after a pause {:.3}", r.rise_after_pause),
    );
    out
}

/// Replays `events` through the queue and the engine.
pub fn replay(events: &[Recorded], options: Options) -> Report {
    let Some(first) = events.first() else {
        return Report::default();
    };
    let last_t = events.last().map_or(0.0, |e| e.t_ms) - first.t_ms;
    let base = Instant::now() + Duration::from_secs(1);
    let at = |ms: f64| base + Duration::from_secs_f64(ms.max(0.0) / 1000.0);
    let mut queue = Queue::default();
    // As the screen builds it (with the availability gates); the setting is the lively one.
    let mut engine = Engine::new(Intensity::Lively, base).with_availability(base);
    let mut dancer = Dancer::new(0.0);
    let mut next = 0;
    let mut beats: Vec<f64> = Vec::new();
    let (mut active, mut ended) = (false, false);

    let (mut steps, mut quiet, mut flat) = (0u32, 0u32, 0u32);
    let mut gain = (f32::MAX, f32::MIN);
    let (mut gain_sum, mut gain_n) = ([0.0f64; BANDS], 0u32);
    let mut ring_trace: Vec<(f64, f32, bool)> = Vec::new();
    let mut ends_quiet = false;
    let mut clear_at: Option<f64> = None;
    let mut pause_state = options.pause.map(|(p, _)| (p, false));
    let (mut clear_base, mut pause_base): (Option<[f32; 4]>, Option<[f32; 4]>) = (None, None);
    let (mut rise_clear, mut rise_pause) = (0.0f32, 0.0f32);
    let mut steps_max = [(0.0f32, 0.0f64); 3];
    let mut prev: Option<[f32; 3]> = None;
    let mut jumps: Vec<(f64, &'static str, f32, f32, f32)> = Vec::new();

    let step_ms = 1000.0 / 60.0;
    let mut t = 0.0;
    while t <= last_t + 1000.0 {
        let now = at(t);
        let paused = options.pause.is_some_and(|(p, len)| t >= p && t < p + len);
        // The state change to paused: drop what was announced and let the effects go.
        if let Some((p, done)) = &mut pause_state {
            if !*done && t >= *p {
                queue.flush();
                engine.clear(now);
                *done = true;
            }
        }
        while next < events.len() && events[next].t_ms - first.t_ms <= t {
            let ev = &events[next];
            next += 1;
            let received = at(ev.t_ms - first.t_ms);
            let batch = match Batch::parse(&ev.json, received) {
                Ok(b) => b,
                Err(e) => panic!("unreadable event: {e}: {:.200}", ev.json),
            };
            // The daemon's clear: the screen lets the effects go (the queue drops its frames).
            if batch.clear == Some(Clear::All) {
                engine.clear(now);
                clear_at = Some(t);
                clear_base = None;
            }
            if matches!(batch.stream, Some(None)) {
                ended = true;
            } else if matches!(batch.stream, Some(Some(_))) {
                if ended || !active {
                    // A new track: the screen lets the old effects go.
                    if active {
                        engine.clear(now);
                        clear_at = Some(t);
                        clear_base = None;
                    }
                    ended = false;
                }
                active = true;
            }
            for f in &batch.frames {
                if let Data::Beat { .. } = f.data {
                    beats.push(f.at.saturating_duration_since(base).as_secs_f64() * 1000.0);
                }
            }
            if !paused {
                queue.apply(batch);
            }
        }
        engine.push(queue.take_due(now + LEAD));
        let r = engine.step(now, !paused, false);
        let shown = [r.conduct, r.sway, r.pop];
        if let Some(before) = prev {
            for (i, (a, b)) in shown.iter().zip(before).enumerate() {
                let mut d = (a - b).abs();
                if i == 0 {
                    d = d.min(4.0 - d);
                }
                if d > steps_max[i].0 {
                    steps_max[i] = (d, t);
                }
                if d > [0.3, 0.4, 0.3][i] {
                    jumps.push((t, ["conduct", "sway", "pop"][i], d, b, *a));
                }
            }
        }
        prev = Some(shown);
        // A rise is how far an effect climbs above where it stood when the window opened; a slow
        // follower never climbs fast per step, so steps are not compared with each other.
        let now_values = [r.nod, r.ring, r.glow, r.loudness];
        let rise = |base: &[f32; 4]| {
            now_values
                .iter()
                .zip(base)
                .map(|(a, b)| a - b)
                .fold(0.0f32, f32::max)
        };
        // From 100 ms on, as after a pause: a beat that had begun still rings out.
        if clear_at.is_some_and(|c| (100.0..=3_500.0).contains(&(t - c))) {
            let base = clear_base.get_or_insert(now_values);
            rise_clear = rise_clear.max(rise(base));
        }
        if let Some((p, len)) = options.pause {
            // From 100 ms on to 3.5 s after the resume (the data gates let a kind in again only after a
            // while): the frames announced before the pause must not fire.
            if t >= p + 100.0 && t <= p + len + 3500.0 {
                let base = pause_base.get_or_insert(now_values);
                rise_pause = rise_pause.max(rise(base));
            }
        }
        dancer.step(step_ms as f32 / 1000.0, calib::energy(r.loudness), 0.5);
        if active && !paused {
            steps += 1;
            if engine.is_quiet() {
                quiet += 1;
            }
            let e = dancer.energy();
            if e <= 0.02 || e >= 0.98 {
                flat += 1;
            }
            ring_trace.push((t, r.ring, engine.is_quiet()));
        }
        for (band, sum) in gain_sum.iter_mut().enumerate() {
            let g = engine.band_gain(band);
            gain = (gain.0.min(g), gain.1.max(g));
            *sum += f64::from(g);
        }
        gain_n += 1;
        ends_quiet = engine.is_quiet();
        t += step_ms;
    }

    // A beat pops when the ring rises within 100 ms of it; counted from 10 s in (the nod builds
    // over four beats), outside quiet, and at least 250 ms after the one before.
    beats.sort_by(f64::total_cmp);
    let (mut counted, mut popped) = (0usize, 0usize);
    let mut last: Option<f64> = None;
    for &b in &beats {
        let spaced = last.is_none_or(|l| b - l >= 250.0);
        last = Some(b);
        if b < 10_000.0 || !spaced {
            continue;
        }
        let window: Vec<_> = ring_trace
            .iter()
            .filter(|(t, _, _)| *t >= b - 20.0 && *t <= b + 100.0)
            .collect();
        if window.is_empty() || window.iter().any(|(_, _, q)| *q) {
            continue;
        }
        counted += 1;
        if window.iter().any(|(_, ring, _)| *ring > 0.2) {
            popped += 1;
        }
    }
    Report {
        seconds: steps as f32 / 60.0,
        quiet_share: if steps > 0 {
            quiet as f32 / steps as f32
        } else {
            0.0
        },
        ends_quiet,
        flat_share: if steps > 0 {
            flat as f32 / steps as f32
        } else {
            0.0
        },
        beats: counted,
        pop_rate: if counted > 0 {
            popped as f32 / counted as f32
        } else {
            1.0
        },
        gain,
        gains_mean: gain_sum.map(|g| {
            if gain_n > 0 {
                (g / gain_n as f64) as f32
            } else {
                1.0
            }
        }),
        rise_after_clear: rise_clear,
        rise_after_pause: rise_pause,
        step_conduct: steps_max[0],
        step_sway: steps_max[1],
        step_pop: steps_max[2],
        jumps,
    }
}

/// The events of a recording of `scripts/viz/record.js`: one JSON line each, with `t` in ms.
pub fn load_lines(text: &str) -> Vec<Recorded> {
    text.lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|e| e["name"] == "viz")
        .filter_map(|e| {
            Some(Recorded {
                t_ms: e["t"].as_f64()?,
                json: e["data"].to_string(),
            })
        })
        .collect()
}

/// The events of a features file (`scripts/viz/calibrate.js --export`).
pub fn load(json: &str) -> Result<Vec<Recorded>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let events = v["events"].as_array().ok_or("no events")?;
    Ok(events
        .iter()
        .filter(|e| e["name"] == "viz")
        .filter_map(|e| {
            Some(Recorded {
                t_ms: e["t"].as_f64()?,
                json: e["data"].to_string(),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stream of `secs` seconds as the daemon sends it: a batch every 3 s that announces the
    /// next 3 to 6 s, beats every `beat_ms` (none when 0), the loudness level (0 to 1) from
    /// `level(ms)` every 33 ms, and a 16-bin spectrum on the 2.10 shape.
    fn stream(secs: u32, beat_ms: u32, level: impl Fn(u32) -> f32) -> Vec<Recorded> {
        stream_over(secs, 0, beat_ms, level)
    }

    /// The same, announcing `over` ms of frames beyond the end (a track that is skipped).
    fn stream_over(
        secs: u32,
        over: u32,
        beat_ms: u32,
        level: impl Fn(u32) -> f32,
    ) -> Vec<Recorded> {
        let target = |b: usize| match b {
            0..=2 => 0.44,
            3..=9 => 0.44 - (b as f32 - 2.0) / 8.0 * 0.22,
            10..=12 => 0.22,
            _ => 0.17,
        };
        let layout = r#""stream":{"beat":true,"downbeats":false,"loudness":true,"f_peak":false,"peak":false,"spectrum":16}"#;
        let mut out = Vec::new();
        let mut sent = 0u32;
        let mut t = 0u32;
        while t < secs * 1000 + over {
            let until = (t + 6000).min(secs * 1000 + over);
            // The first frames are due 900 ms after the stream starts, as the daemon sends them.
            let from = if t == 0 { 900 } else { sent };
            let beats: Vec<String> = if beat_ms == 0 {
                Vec::new()
            } else {
                (from..until)
                    .filter(|ms| ms % beat_ms == 0)
                    .map(|ms| format!(r#"{{"in_ms":{},"downbeat":false}}"#, ms - t))
                    .collect()
            };
            let mut loud = Vec::new();
            let mut spec = Vec::new();
            let mut ms = from - from % 33 + if from % 33 == 0 { 0 } else { 33 };
            while ms < until {
                let l = level(ms);
                loud.push(format!(
                    r#"{{"in_ms":{},"level":{}}}"#,
                    ms - t,
                    (l * 65535.0) as u32
                ));
                let bins: Vec<String> = (0..BANDS)
                    .map(|b| (((target(b) * (0.6 + l)) * 65535.0).min(65535.0) as u32).to_string())
                    .collect();
                spec.push(format!(
                    r#"{{"in_ms":{},"bins":[{}]}}"#,
                    ms - t,
                    bins.join(",")
                ));
                ms += 33;
            }
            let head = if t == 0 {
                format!("{layout},")
            } else {
                String::new()
            };
            out.push(Recorded {
                t_ms: f64::from(t),
                json: format!(
                    r#"{{{head}"beats":[{}],"loudness":[{}],"spectrum":[{}]}}"#,
                    beats.join(","),
                    loud.join(","),
                    spec.join(",")
                ),
            });
            sent = until;
            t += 3000;
        }
        out
    }

    /// Music: a loudness that wanders around the middle of the range, deterministically.
    fn music(ms: u32) -> f32 {
        let x = ms as f32 / 1000.0;
        0.62 + 0.10 * (x * 0.7).sin() + 0.06 * (x * 2.3).sin() + 0.03 * (x * 7.1).sin()
    }

    /// A click every 500 ms: loud for 50 ms, then near nothing.
    fn click(ms: u32) -> f32 {
        if ms % 500 < 50 {
            0.75
        } else {
            0.30
        }
    }

    /// Music that fades to nothing over its last 30 s of 120.
    fn fade(ms: u32) -> f32 {
        let tail = ms.saturating_sub(90_000) as f32 / 30_000.0;
        music(ms) * (1.0 - tail).max(0.0)
    }

    #[test]
    fn music_meets_the_table() {
        let r = replay(&stream(120, 500, music), Options::default());
        assert!(r.seconds > 100.0, "{r:?}");
        assert_eq!(failures(&r, Kind::Music), Vec::<String>::new(), "{r:?}");
    }

    #[test]
    fn a_click_track_is_never_quiet_and_its_beats_pop() {
        let r = replay(&stream(120, 500, click), Options::default());
        assert!(r.beats > 100, "{r:?}");
        assert_eq!(failures(&r, Kind::Click), Vec::<String>::new(), "{r:?}");
    }

    #[test]
    fn a_fade_goes_quiet_in_its_tail() {
        let r = replay(&stream(120, 500, fade), Options::default());
        assert_eq!(failures(&r, Kind::Fade), Vec::<String>::new(), "{r:?}");
    }

    #[test]
    fn a_pause_lets_no_announced_frame_fire_after_the_resume() {
        // Paused for a second at 40.25 s: the frames announced for 41 to 45 s must be void, the
        // next batch comes at 42 s and is due from 45 s on.
        let opts = Options {
            pause: Some((40_250.0, 1_000.0)),
        };
        let r = replay(&stream(120, 500, music), opts);
        assert!(r.rise_after_pause <= 0.02, "{r:?}");
    }

    #[test]
    fn a_clear_drops_the_old_tracks_announced_frames() {
        // The first track is skipped at 60 s with six seconds still announced, loud (0.95): the
        // daemon sends a clear and the next stream, which is silent for its first five seconds.
        // Without the queue dropping its frames the old loud tail would fire in the next 3.5 s.
        let old = |ms: u32| if ms >= 60_000 { 0.95 } else { music(ms) };
        let mut events = stream_over(60, 6_000, 200, old);
        events.truncate(events.len() - 1); // the batch that would only have been sent after 60 s
        events.push(Recorded {
            t_ms: 60_000.0,
            json: r#"{"clear":"all","stream":null}"#.to_owned(),
        });
        for mut e in stream(60, 500, |ms| if ms < 5_000 { 0.0 } else { music(ms) }) {
            e.t_ms += 60_100.0;
            events.push(e);
        }
        let r = replay(&events, Options::default());
        assert!(r.rise_after_clear <= 0.02, "{r:?}");
    }

    #[test]
    fn a_recording_is_replayed_and_its_largest_steps_are_printed() {
        // TAKT_VIZ_RECORDING names an events.jsonl of record.js; nothing is asserted: the numbers
        // are for the reader (docs/viz-harness.md, "Jumps in the figure and the cover").
        let Ok(path) = std::env::var("TAKT_VIZ_RECORDING") else {
            return;
        };
        let events = load_lines(&std::fs::read_to_string(path).expect("read"));
        let r = replay(&events, Options::default());
        println!(
            "STEPS conduct {:.3} {:.0}",
            r.step_conduct.0, r.step_conduct.1
        );
        println!("STEPS sway {:.3} {:.0}", r.step_sway.0, r.step_sway.1);
        println!("STEPS pop {:.3} {:.0}", r.step_pop.0, r.step_pop.1);
        for (t, what, d, from, to) in &r.jumps {
            println!("JUMP {t:.0} {what} {d:.2} {from:.2} -> {to:.2}");
        }
    }

    #[test]
    fn a_hermetic_stream_never_steps_the_dot_or_the_tilt_by_more_than_a_frame_of_motion() {
        let r = replay(&stream(40, 500, music), Options::default());
        assert!(r.step_conduct.0 < 0.21, "{:?}", r.step_conduct);
        assert!(r.step_sway.0 < 0.34, "{:?}", r.step_sway);
    }

    #[test]
    fn a_recorded_corpus_meets_the_table() {
        // TAKT_VIZ_CORPUS names a directory of features files; `music-`, `click-` and `fade-`
        // prefixes pick the column of the table, other names are only printed.
        let Ok(dir) = std::env::var("TAKT_VIZ_CORPUS") else {
            return;
        };
        for entry in std::fs::read_dir(dir).expect("corpus dir") {
            let path = entry.expect("entry").path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let events = load(&std::fs::read_to_string(&path).expect("read")).expect("features");
            let r = replay(&events, Options::default());
            println!("{name}: {r:?}");
            let kind = if name.starts_with("music-") {
                Kind::Music
            } else if name.starts_with("click-") {
                Kind::Click
            } else if name.starts_with("fade-") {
                Kind::Fade
            } else {
                continue;
            };
            assert_eq!(failures(&r, kind), Vec::<String>::new(), "{name}: {r:?}");
        }
    }
}
