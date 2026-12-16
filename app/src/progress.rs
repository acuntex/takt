//! The progress line's position between server updates.
//!
//! The screen knows where playback is as the last status plus the time since (`target`). The
//! smoother follows it frame by frame: it advances by rate x dt, never by frame count; a small
//! error closes by changing the rate (a lagging server slows the line down, it never moves it
//! back); a jump or a seek glides; a pause freezes. On a change of track the time is the new
//! track's at once, and the edge runs home to its place.

use crate::anim::Curve;
use std::time::Instant;

/// An error up to this is drift (the rate closes it); a bigger one is a jump or a seek.
pub const DRIFT_MS: f64 = 250.0;
/// A drift is gone this long after it showed.
const CLOSE_MS: f64 = 500.0;
/// The rate the drift correction may use, as a factor of the playback speed.
pub const RATE_MIN: f64 = 0.5;
pub const RATE_MAX: f64 = 1.5;
/// A seek or jump glides to its place this long.
pub const GLIDE_MS: f64 = 300.0;
/// The line starts or stops running over this long.
const RUN_MS: f64 = 200.0;
/// After a change of track the edge runs from the old place to the new track's this long.
pub const HOME_MS: f64 = 500.0;

/// What the screen says about playback for one frame.
#[derive(Clone, Copy)]
pub struct Input {
    /// Where playback is by the last status plus the time since; `None` without a track.
    pub target_ms: Option<f64>,
    /// Playback speed, 1 for normal.
    pub speed: f64,
    pub playing: bool,
    /// Changes with every new track.
    pub track: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Output {
    /// Where the line is drawn, in milliseconds.
    pub position_ms: f64,
}

#[derive(Default)]
pub struct Smoother {
    shown: Option<f64>,
    last: Option<Instant>,
    track: Option<u64>,
    /// 0 stopped, 1 running; eases over [`RUN_MS`].
    run: f64,
    /// A glide: the error it began with (shown - target) and how long it has run.
    glide: Option<(f64, f64)>,
}

impl Smoother {
    #[cfg(test)]
    fn gliding(&self) -> bool {
        self.glide.is_some()
    }

    pub fn frame(&mut self, now: Instant, input: Input) -> Output {
        let dt = self
            .last
            .map_or(0.0, |last| {
                now.saturating_duration_since(last).as_secs_f64() * 1000.0
            })
            .min(1000.0);
        self.last = Some(now);
        let Some(target) = input.target_ms else {
            return self.output();
        };
        let mut shown = self.shown.unwrap_or(target);
        if self.shown.is_none() {
            self.run = f64::from(u8::from(input.playing));
        }
        if self
            .track
            .replace(input.track)
            .is_some_and(|t| t != input.track)
        {
            self.glide = None;
            self.shown = Some(target);
            return self.output();
        }
        let step = dt / RUN_MS;
        self.run = if input.playing {
            (self.run + step).min(1.0)
        } else {
            (self.run - step).max(0.0)
        };
        let error = target - shown;
        if self.glide.is_none() && error.abs() > DRIFT_MS {
            self.glide = Some((shown - target, 0.0));
        }
        if let Some((from, ran)) = &mut self.glide {
            *ran += dt;
            let ease = f64::from(Curve::Expo.at((*ran / GLIDE_MS) as f32));
            shown = target + *from * (1.0 - ease);
            if *ran >= GLIDE_MS {
                self.glide = None;
                shown = target;
            }
        } else {
            let speed = input.speed;
            // What is left of the error once the line has run on at the playback speed.
            let left = error - self.run * speed * dt;
            let rate = if input.playing {
                (speed + left / CLOSE_MS).clamp(RATE_MIN * speed, RATE_MAX * speed)
            } else {
                speed
            };
            shown += self.run * rate * dt;
        }
        self.shown = Some(shown);
        self.output()
    }

    fn output(&self) -> Output {
        Output {
            position_ms: self.shown.unwrap_or(0.0),
        }
    }
}

/// The smoother and where the edge stands, as the loop keeps them between frames.
#[derive(Default)]
pub struct Line {
    smoother: Smoother,
    track: u64,
    /// The share of the width shown last; `None` while no place is known.
    shown: Option<f32>,
    /// The edge's way home after a change of track: where it began and when.
    home: Option<(f32, Instant)>,
}

impl Line {
    /// The line between updates: by time, with drift and jumps reconciled. Sets the view's
    /// progress and position.
    pub fn apply(&mut self, view: &mut crate::screen::View, now: Instant) {
        let line = self.smoother.frame(
            now,
            Input {
                target_ms: view.position_ms.map(|p| p as f64),
                speed: view.speed,
                playing: view.playing,
                track: view.track,
            },
        );
        let place = view.position_ms.zip(view.duration_ms);
        if let Some((_, duration)) = place {
            view.progress = (line.position_ms / duration as f64).clamp(0.0, 1.0) as f32;
            view.position_ms = Some(line.position_ms.max(0.0) as u64);
        }
        if std::mem::replace(&mut self.track, view.track) != view.track {
            self.home = self.shown.map(|from| (from, now));
        }
        if let Some((from, began)) = self.home {
            let run = now.saturating_duration_since(began).as_secs_f64() * 1000.0;
            if run < HOME_MS {
                let left = (1.0 - run / HOME_MS).powi(3) as f32;
                view.progress += (from - view.progress) * left;
            } else {
                self.home = None;
            }
        }
        self.shown = (place.is_some() || self.home.is_some()).then_some(view.progress);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const FRAME_MS: u64 = 20;

    struct Clock {
        base: Instant,
        ms: u64,
    }

    impl Clock {
        fn new() -> Self {
            Self {
                base: Instant::now(),
                ms: 0,
            }
        }
        fn now(&self) -> Instant {
            self.base + Duration::from_millis(self.ms)
        }
        fn tick(&mut self) {
            self.ms += FRAME_MS;
        }
    }

    fn playing(target: f64, track: u64) -> Input {
        Input {
            target_ms: Some(target),
            speed: 1.0,
            playing: true,
            track,
        }
    }

    /// Runs `ms` of frames against a target that follows `target_at(elapsed ms)`; returns the
    /// outputs, one per frame.
    fn run(s: &mut Smoother, c: &mut Clock, ms: u64, input: impl Fn(u64) -> Input) -> Vec<Output> {
        let start = c.ms;
        let mut out = Vec::new();
        while c.ms < start + ms {
            c.tick();
            out.push(s.frame(c.now(), input(c.ms)));
        }
        out
    }

    #[test]
    fn the_line_runs_at_the_speed_of_playback_by_time_not_by_frames() {
        let (mut s, mut c) = (Smoother::default(), Clock::new());
        s.frame(c.now(), playing(10_000.0, 1));
        // 1 s of frames at 50 fps against a target that moves along: 1000 ms further.
        let out = run(&mut s, &mut c, 1_000, |t| playing(10_000.0 + t as f64, 1));
        assert!(
            (out.last().unwrap().position_ms - 11_000.0).abs() < 1.0,
            "{}",
            out.last().unwrap().position_ms
        );
        // The same second at 25 fps (every other frame) lands in the same place.
        let (mut s, mut c) = (Smoother::default(), Clock::new());
        s.frame(c.now(), playing(10_000.0, 1));
        for _ in 0..25 {
            c.ms += 2 * FRAME_MS;
            s.frame(c.now(), playing(10_000.0 + c.ms as f64, 1));
        }
        assert!((s.output().position_ms - 11_000.0).abs() < 1.0);
    }

    #[test]
    fn a_server_that_lags_slows_the_line_and_never_moves_it_back() {
        let (mut s, mut c) = (Smoother::default(), Clock::new());
        s.frame(c.now(), playing(10_000.0, 1));
        run(&mut s, &mut c, 1_000, |t| playing(10_000.0 + t as f64, 1));
        // The next status puts the target 200 ms behind the line.
        let shown = s.output().position_ms;
        let behind = |t: u64| playing(shown - 200.0 + (t - 1_000) as f64, 1);
        let out = run(&mut s, &mut c, 2_000, behind);
        let mut last = shown;
        for o in &out {
            assert!(o.position_ms >= last, "never backward");
            last = o.position_ms;
        }
        let end = out.last().unwrap().position_ms;
        let target = behind(c.ms).target_ms.unwrap();
        assert!(
            (end - target).abs() < 50.0,
            "the gap has closed: {}",
            end - target
        );
    }

    #[test]
    fn a_drift_closes_within_a_second_with_a_clamped_rate() {
        let (mut s, mut c) = (Smoother::default(), Clock::new());
        s.frame(c.now(), playing(10_000.0, 1));
        // The target is 200 ms ahead.
        let out = run(&mut s, &mut c, 1_000, |t| playing(10_200.0 + t as f64, 1));
        let end = out.last().unwrap();
        assert!((10_200.0 + c.ms as f64 - end.position_ms).abs() < 50.0);
        for pair in out.windows(2) {
            let rate = (pair[1].position_ms - pair[0].position_ms) / FRAME_MS as f64;
            assert!((0.0..=RATE_MAX + 1e-6).contains(&rate), "rate {rate}");
        }
    }

    #[test]
    fn a_jump_forward_glides_in_300_ms_and_a_jump_back_is_the_one_backward_move() {
        for jump in [60_000.0, -30_000.0] {
            let (mut s, mut c) = (Smoother::default(), Clock::new());
            s.frame(c.now(), playing(100_000.0, 1));
            let at = c.ms;
            let out = run(&mut s, &mut c, 600, |t| {
                playing(100_000.0 + (t - at) as f64 + jump, 1)
            });
            let target = 100_000.0 + 600.0 + jump;
            assert!(!s.gliding());
            assert!((out.last().unwrap().position_ms - target).abs() < 5.0);
            // Done within 300 ms (+ a frame): the 17th frame is on the target.
            let done = &out[GLIDE_MS as usize / FRAME_MS as usize];
            assert!(
                (done.position_ms - (100_000.0 + 320.0 + jump)).abs() < 5.0,
                "{jump}"
            );
            if jump > 0.0 {
                assert!(out.windows(2).all(|p| p[1].position_ms >= p[0].position_ms));
            }
        }
    }

    #[test]
    fn a_pause_freezes_and_a_pause_position_within_250_ms_is_ignored() {
        let (mut s, mut c) = (Smoother::default(), Clock::new());
        s.frame(c.now(), playing(50_000.0, 1));
        run(&mut s, &mut c, 1_000, |t| playing(50_000.0 + t as f64, 1));
        // Paused: the server says 100 ms behind where the line is.
        let at = s.output().position_ms;
        let paused = |_| Input {
            playing: false,
            ..playing(at - 100.0, 1)
        };
        let out = run(&mut s, &mut c, 1_000, paused);
        let mut last = at;
        for o in &out {
            assert!(o.position_ms >= last, "no back-step");
            last = o.position_ms;
        }
        let end = out.last().unwrap().position_ms;
        assert!(
            end - at < RUN_MS,
            "it stopped within the ramp: {}",
            end - at
        );
        let frozen = run(&mut s, &mut c, 500, paused);
        assert!(frozen.iter().all(|o| o.position_ms == end), "frozen");
    }

    #[test]
    fn a_pause_position_beyond_250_ms_is_a_seek_and_resume_goes_on_from_the_shown_place() {
        let (mut s, mut c) = (Smoother::default(), Clock::new());
        s.frame(c.now(), playing(50_000.0, 1));
        run(&mut s, &mut c, 400, |t| playing(50_000.0 + t as f64, 1));
        let at = s.output().position_ms;
        let paused = |_| Input {
            playing: false,
            ..playing(at - 5_000.0, 1)
        };
        run(&mut s, &mut c, 600, paused);
        assert!((s.output().position_ms - (at - 5_000.0)).abs() < 1.0);
        // Resume: the target moves on from there.
        let from = s.output().position_ms;
        let out = run(&mut s, &mut c, 1_000, |t| {
            playing(from + (t - 1_000) as f64, 1)
        });
        assert!(out.windows(2).all(|p| p[1].position_ms >= p[0].position_ms));
        assert!(out.last().unwrap().position_ms > from + 700.0);
    }

    #[test]
    fn without_a_track_nothing_moves_and_the_last_place_is_kept() {
        let (mut s, mut c) = (Smoother::default(), Clock::new());
        s.frame(c.now(), playing(1_000.0, 1));
        let none = Input {
            target_ms: None,
            ..playing(0.0, 1)
        };
        c.tick();
        let out = s.frame(c.now(), none);
        assert_eq!(out.position_ms, 1_000.0);
    }

    #[test]
    fn a_new_track_counts_from_its_own_place_at_once() {
        let (mut s, mut c) = (Smoother::default(), Clock::new());
        s.frame(c.now(), playing(200_000.0, 1));
        run(&mut s, &mut c, 200, |t| playing(200_000.0 + t as f64, 1));
        // A seek is under way when track 2 begins at 4 s.
        run(&mut s, &mut c, 100, |_| playing(100_000.0, 1));
        assert!(s.gliding());
        c.tick();
        assert_eq!(s.frame(c.now(), playing(4_000.0, 2)).position_ms, 4_000.0);
        assert!(!s.gliding());
    }

    /// A 3 minute track on the 1392 px dock bar, updates at about 1 Hz with +-150 ms jitter, a
    /// pause, a resume, a seek forward, a seek back and a track change: the line moves at most one
    /// pixel per frame except in a glide, and goes back only in a seek back or with a new track.
    #[test]
    fn replaying_a_session_moves_smoothly() {
        const DURATION: f64 = 180_000.0;
        const PX: f64 = 1392.0;
        /// When the second track begins.
        const NEXT: u64 = 80_000;
        let (mut s, mut c) = (Smoother::default(), Clock::new());
        // The server: position at update time (it does not account for its own delay, so a
        // jittered arrival shows as an error), the paused flag, and the base of the extrapolation.
        let mut base = (0u64, 30_000.0f64); // (arrival ms, position)
        let mut playing_now = true;
        let mut track = 1u64;
        let mut next_update = 1_000u64;
        let mut seed = 12345u64;
        let mut jitter = move || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) % 301) as f64 - 150.0
        };
        let mut truth = 30_000.0f64; // true position, moves while playing
        let mut last_out: Option<Output> = None;
        let mut glide_until = 0u64;
        let mut seeked_back_until = 0u64;
        let mut worst = 0.0f64;
        for step in 0..(100_000 / FRAME_MS) {
            c.tick();
            let t = c.ms;
            if playing_now {
                truth += FRAME_MS as f64;
            }
            // Scripted events.
            let mut event = false;
            if t == 20_000 {
                playing_now = false;
                event = true;
            }
            if t == 30_000 {
                playing_now = true;
                event = true;
            }
            if t == 40_000 {
                truth += 60_000.0;
                event = true;
                glide_until = t + 400;
            }
            if t == 60_000 {
                truth -= 30_000.0;
                event = true;
                glide_until = t + 400;
                seeked_back_until = t + 400;
            }
            if t == NEXT {
                truth = 0.0;
                track = 2;
                event = true;
            }
            if event || t >= next_update {
                // The update arrives `jitter` ms off: it carries the position of its nominal time.
                let j = if event { 0.0 } else { jitter() };
                base = (t, truth - j);
                next_update = t + 1_000;
            }
            let target = if playing_now {
                base.1 + (t - base.0) as f64
            } else {
                base.1
            };
            let out = s.frame(
                c.now(),
                Input {
                    target_ms: Some(target),
                    speed: 1.0,
                    playing: playing_now,
                    track,
                },
            );
            if let Some(last) = last_out {
                let px = (out.position_ms - last.position_ms) / DURATION * PX;
                let gliding = t <= glide_until + 400 && t >= glide_until.saturating_sub(400);
                if !gliding && t != NEXT {
                    worst = worst.max(px.abs());
                    assert!(px <= 1.0, "{px} px at {t} ms (step {step})");
                    assert!(px >= 0.0, "backward {px} px at {t} ms");
                }
                if px < 0.0 && t > seeked_back_until && t != NEXT {
                    assert!(
                        t <= glide_until + 400 && t >= glide_until.saturating_sub(400),
                        "backward at {t} ms"
                    );
                }
            }
            last_out = Some(out);
        }
        assert!(worst > 0.0);
    }

    /// One frame `ms` after the last one.
    fn after(s: &mut Smoother, c: &mut Clock, ms: u64, input: Input) -> Output {
        c.ms += ms;
        s.frame(c.now(), input)
    }

    fn started(speed: f64) -> (Smoother, Clock) {
        let (mut s, c) = (Smoother::default(), Clock::new());
        s.frame(
            c.now(),
            Input {
                speed,
                ..playing(10_000.0, 1)
            },
        );
        (s, c)
    }

    #[test]
    fn the_line_runs_on_from_a_new_track_s_place() {
        let (mut s, mut c) = started(1.0);
        after(&mut s, &mut c, 50, playing(70_000.0, 2));
        // It does not jump to the target a second time: a drift closes by the rate.
        let o = after(&mut s, &mut c, 50, playing(70_100.0, 2));
        assert!((o.position_ms - 70_055.0).abs() < 1e-6, "{}", o.position_ms);
    }

    #[test]
    fn a_pause_ramps_the_line_down() {
        let (mut s, mut c) = started(1.0);
        let paused = Input {
            playing: false,
            ..playing(10_000.0, 1)
        };
        assert_eq!(after(&mut s, &mut c, 50, paused).position_ms, 10_037.5);
    }

    #[test]
    fn an_error_of_exactly_the_drift_limit_does_not_glide() {
        let (mut s, mut c) = started(1.0);
        after(&mut s, &mut c, 50, playing(10_000.0 + DRIFT_MS, 1));
        assert!(!s.gliding());
    }

    #[test]
    fn the_catch_up_rate_follows_the_speed_and_stays_inside_its_bounds() {
        for (speed, error, moved) in [(2.0, 40.0, 94.0), (0.5, 240.0, 37.5), (0.5, -240.0, 12.5)] {
            let (mut s, mut c) = started(speed);
            let input = Input {
                speed,
                ..playing(10_000.0 + error, 1)
            };
            let o = after(&mut s, &mut c, 50, input);
            assert!(
                (o.position_ms - 10_000.0 - moved).abs() < 1e-6,
                "{speed} {error}: {}",
                o.position_ms
            );
        }
    }

    /// A playing view of `track` at `position` of `duration` ms.
    fn view(now: Instant, track: u64, position: u64, duration: Option<u64>) -> crate::screen::View {
        let mut view = crate::screen::Screen::new().view(now);
        view.track = track;
        view.playing = true;
        view.speed = 1.0;
        view.position_ms = Some(position);
        view.duration_ms = duration;
        view
    }

    /// What the line makes of `view`: progress and position.
    fn applied(line: &mut Line, c: &Clock, mut view: crate::screen::View) -> (f32, Option<u64>) {
        line.apply(&mut view, c.now());
        (view.progress, view.position_ms)
    }

    #[test]
    fn a_seek_glides_the_edge_and_its_position() {
        let mut c = Clock::new();
        let mut line = Line::default();
        let first = applied(&mut line, &c, view(c.now(), 1, 50_000, Some(100_000)));
        assert_eq!(first.0, 0.5);
        c.tick();
        let (progress, position) = applied(&mut line, &c, view(c.now(), 1, 80_000, Some(100_000)));
        let shown = position.expect("a position");
        assert!(shown > 50_000 && shown < 80_000, "{shown}");
        assert!((progress - shown as f32 / 100_000.0).abs() < 1e-4);
    }

    #[test]
    fn a_new_track_runs_the_edge_home() {
        let mut c = Clock::new();
        let mut line = Line::default();
        applied(&mut line, &c, view(c.now(), 1, 50_000, Some(100_000)));
        c.tick();
        let begins = c.ms;
        // The track runs on from 2 s of 200 s.
        let place = |c: &Clock| 2_000 + c.ms - begins;
        let mut last = 0.5;
        for frame in 0..=HOME_MS as u64 / FRAME_MS {
            let at = place(&c);
            let (progress, position) = applied(&mut line, &c, view(c.now(), 2, at, Some(200_000)));
            assert_eq!(position, Some(at), "the time is the new track's");
            match frame {
                0 => assert_eq!(progress, 0.5, "it starts where it stood"),
                // At the end the new track's own pace is all that is left.
                _ => assert!(
                    progress < last + FRAME_MS as f32 / 200_000.0,
                    "{frame}: {progress} after {last}"
                ),
            }
            if frame * FRAME_MS == 260 {
                assert!(progress < 0.08, "fast at first: {progress}");
            }
            last = progress;
            c.tick();
        }
        assert_eq!(last, (place(&c) - FRAME_MS) as f32 / 200_000.0);
    }

    #[test]
    fn a_second_new_track_runs_on_from_where_the_edge_is() {
        let mut c = Clock::new();
        let mut line = Line::default();
        applied(&mut line, &c, view(c.now(), 1, 90_000, Some(100_000)));
        let mut last = 0.9;
        for _ in 0..6 {
            c.tick();
            last = applied(&mut line, &c, view(c.now(), 2, 0, Some(100_000))).0;
        }
        c.tick();
        let next = applied(&mut line, &c, view(c.now(), 3, 0, Some(100_000))).0;
        assert_eq!(next, last);
    }

    #[test]
    fn the_edge_runs_home_to_a_track_without_a_length() {
        let mut c = Clock::new();
        let mut line = Line::default();
        applied(&mut line, &c, view(c.now(), 1, 50_000, Some(100_000)));
        let bare = |c: &Clock| {
            let mut bare = view(c.now(), 2, 0, None);
            bare.position_ms = None;
            bare
        };
        c.tick();
        assert_eq!(applied(&mut line, &c, bare(&c)).0, 0.5);
        c.ms += HOME_MS as u64 / 2;
        let half = applied(&mut line, &c, bare(&c)).0;
        assert!(half > 0.0 && half < 0.1, "{half}");
        c.ms += HOME_MS as u64 / 2;
        assert_eq!(applied(&mut line, &c, bare(&c)).0, 0.0);
    }

    #[test]
    fn a_track_after_nothing_starts_at_its_place() {
        let mut c = Clock::new();
        let mut line = Line::default();
        applied(&mut line, &c, view(c.now(), 1, 50_000, Some(100_000)));
        let mut none = view(c.now(), 1, 0, None);
        none.position_ms = None;
        c.tick();
        applied(&mut line, &c, none);
        c.tick();
        let first = applied(&mut line, &c, view(c.now(), 2, 1_000, Some(100_000)));
        assert_eq!(first.0, 0.01);
    }

    #[test]
    fn a_view_without_a_duration_keeps_its_progress() {
        let c = Clock::new();
        let mut line = Line::default();
        let mut bare = view(c.now(), 1, 5_000, None);
        bare.progress = 0.25;
        line.apply(&mut bare, c.now());
        assert_eq!(bare.progress, 0.25);
        assert_eq!(bare.position_ms, Some(5_000));
    }
}
