//! The progress line's position between server updates.
//!
//! The screen knows where playback is as the last status plus the time since (`target`). The
//! smoother follows it frame by frame: it advances by rate x dt, never by frame count; a small
//! error closes by changing the rate (a lagging server slows the line down, it never moves it
//! back); a jump or a seek glides; a pause freezes; a change of track fades the fill out, resets it
//! while it is invisible and fades it in.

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
/// The fill fades out and, after the reset, in, this long each.
pub const FADE_MS: f64 = 250.0;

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
    /// How visible the fill is: 1 except while a change of track fades it.
    pub alpha: f32,
    /// The fill is fading out after a change of track: it still shows the old track's place.
    pub out: bool,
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
    /// A change of track: how long the fade has run.
    fade: Option<f64>,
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
        // A new track: the fill fades out, resets while it is invisible and fades back in.
        if self.track.is_some_and(|t| t != input.track) {
            self.fade = Some(0.0);
        }
        self.track = Some(input.track);
        if let Some(t) = self.fade {
            let next = t + dt;
            if t < FADE_MS && next >= FADE_MS {
                shown = target;
                self.glide = None;
            }
            self.fade = if next >= 2.0 * FADE_MS {
                None
            } else {
                Some(next)
            };
        }
        let step = dt / RUN_MS;
        self.run = if input.playing {
            (self.run + step).min(1.0)
        } else {
            (self.run - step).max(0.0)
        };
        let error = target - shown;
        // While the fill fades out it only runs on: the reset waits until it is invisible.
        if self.fade.is_some_and(|t| t < FADE_MS) {
            shown += self.run * input.speed * dt;
            self.shown = Some(shown);
            return self.output();
        }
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
        let alpha = match self.fade {
            None => 1.0,
            Some(t) if t >= FADE_MS => Curve::InOut.at(((t - FADE_MS) / FADE_MS) as f32),
            Some(t) => 1.0 - Curve::InOut.at((t / FADE_MS) as f32),
        };
        Output {
            position_ms: self.shown.unwrap_or(0.0),
            alpha,
            out: self.fade.is_some_and(|t| t < FADE_MS),
        }
    }
}

/// The smoother and the last fraction shown, as the loop keeps them between frames.
#[derive(Default)]
pub struct Line {
    smoother: Smoother,
    last_fraction: f32,
}

impl Line {
    /// The line between updates: by time, with drift and jumps reconciled. Sets the view's
    /// progress, position and fill.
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
        match (view.position_ms, view.duration_ms) {
            // While the old track's fill fades out, the new track's length does not apply to it.
            _ if line.out => view.progress = self.last_fraction,
            (Some(_), Some(duration)) => {
                view.progress = (line.position_ms / duration as f64).clamp(0.0, 1.0) as f32;
                self.last_fraction = view.progress;
                view.position_ms = Some(line.position_ms.max(0.0) as u64);
            }
            _ => {}
        }
        view.fill = line.alpha;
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
    fn a_new_track_fades_the_fill_out_resets_it_unseen_and_fades_it_in() {
        let (mut s, mut c) = (Smoother::default(), Clock::new());
        s.frame(c.now(), playing(200_000.0, 1));
        run(&mut s, &mut c, 200, |t| playing(200_000.0 + t as f64, 1));
        // Track 2 begins at 0 s.
        let at = c.ms;
        let out = run(&mut s, &mut c, 700, |t| playing((t - at) as f64, 2));
        assert!(
            out[0].alpha < 1.0 && out[0].alpha > 0.0,
            "fading out at once"
        );
        let hidden = out.iter().position(|o| o.alpha <= 0.01);
        assert!(hidden.is_some(), "it is invisible at some frame");
        // The jump to 0 happens only while invisible: before it the line has not moved back.
        let reset = out
            .windows(2)
            .position(|p| p[1].position_ms < p[0].position_ms)
            .unwrap();
        assert!(
            out[reset + 1].alpha <= 0.05,
            "reset at alpha {}",
            out[reset + 1].alpha
        );
        assert_eq!(out.last().unwrap().alpha, 1.0);
        assert!(out.last().unwrap().position_ms < 1_000.0);
    }

    /// A 3 minute track on the 1392 px dock bar, updates at about 1 Hz with +-150 ms jitter, a
    /// pause, a resume, a seek forward, a seek back and a track change: the line moves at most one
    /// pixel per frame except in a glide, and goes back only in a seek back or while invisible.
    #[test]
    fn replaying_a_session_moves_smoothly() {
        const DURATION: f64 = 180_000.0;
        const PX: f64 = 1392.0;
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
            if t == 80_000 {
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
                if !gliding && out.alpha >= 1.0 && last.alpha >= 1.0 {
                    worst = worst.max(px.abs());
                    assert!(px <= 1.0, "{px} px at {t} ms (step {step})");
                    assert!(px >= 0.0, "backward {px} px at {t} ms");
                }
                if px < 0.0 && t > seeked_back_until && out.alpha > 0.1 && last.alpha > 0.1 {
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
    fn a_change_of_track_fades_out_running_resets_at_the_bottom_and_fades_in() {
        let (mut s, mut c) = started(1.0);
        for n in 1..=4 {
            let o = after(&mut s, &mut c, 50, playing(70_000.0, 2));
            assert_eq!(o.position_ms, 10_000.0 + 50.0 * f64::from(n));
            assert!(o.out);
            let alpha = 1.0 - Curve::InOut.at(n as f32 / 5.0);
            assert!((o.alpha - alpha).abs() < 1e-6, "{n}: {}", o.alpha);
        }
        // Exactly at the bottom: on the new track's position, and no longer fading out.
        let o = after(&mut s, &mut c, 50, playing(70_000.0, 2));
        assert_eq!((o.position_ms, o.out, o.alpha), (70_045.0, false, 0.0));
        // The next frame runs on: it does not jump to the target a second time.
        let o = after(&mut s, &mut c, 50, playing(70_100.0, 2));
        assert!((o.position_ms - 70_095.5).abs() < 1e-6, "{}", o.position_ms);
        assert!((o.alpha - Curve::InOut.at(0.2)).abs() < 1e-6, "{}", o.alpha);
    }

    #[test]
    fn the_fading_line_runs_on_at_the_speed_of_playback() {
        let (mut s, mut c) = started(2.0);
        let next = Input {
            speed: 2.0,
            ..playing(70_000.0, 2)
        };
        assert_eq!(after(&mut s, &mut c, 50, next).position_ms, 10_100.0);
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

    #[test]
    fn the_line_keeps_the_old_fraction_while_the_fill_fades_out() {
        let mut c = Clock::new();
        let mut line = Line::default();
        let mut last = view(c.now(), 1, 50_000, Some(100_000));
        line.apply(&mut last, c.now());
        assert_eq!(last.progress, 0.5);
        assert_eq!(last.fill, 1.0);
        for _ in 0..10 {
            c.tick();
            last = view(c.now(), 1, 50_000 + c.ms, Some(100_000));
            line.apply(&mut last, c.now());
        }
        assert!((last.progress - 0.502).abs() < 1e-4, "{}", last.progress);
        // A seek glides: the line and its position are not yet where the status says.
        c.tick();
        let mut seek = view(c.now(), 1, 80_000, Some(100_000));
        line.apply(&mut seek, c.now());
        let shown = seek.position_ms.expect("a position");
        assert!(shown > 50_200 && shown < 80_000, "{shown}");
        assert!((seek.progress - shown as f32 / 100_000.0).abs() < 1e-4);
        let kept = seek.progress;
        // A new track: for 100 ms the fill fades out over the old track's place.
        for _ in 0..5 {
            c.tick();
            let mut next = view(c.now(), 2, 10_000, Some(200_000));
            line.apply(&mut next, c.now());
            assert_eq!(next.progress, kept);
            assert!(next.fill < 1.0, "{}", next.fill);
        }
    }

    #[test]
    fn a_view_without_a_duration_keeps_its_progress() {
        let c = Clock::new();
        let mut line = Line::default();
        let mut bare = view(c.now(), 1, 5_000, None);
        bare.progress = 0.25;
        bare.fill = 0.5;
        line.apply(&mut bare, c.now());
        assert_eq!(bare.progress, 0.25);
        assert_eq!(bare.position_ms, Some(5_000));
        assert_eq!(bare.fill, 1.0, "the line sets the fill");
    }
}
