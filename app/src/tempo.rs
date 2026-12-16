//! The daemon's pulse estimate (the viz batch's `pulse` field) as a swing phase for the cover:
//! it is carried on between the messages (about four a second), a new message moves the phase
//! only slowly, and its gain follows the confidence while the daemon says it is locked.

use std::time::Instant;

/// How far the phase may be pulled toward a new message: a quarter of a period per beat.
const SLEW: f32 = 0.25;
/// No message for this long: the gain fades out (time constant `FADE_TAU`), and after `OFF_AFTER`
/// the pulse is gone.
const FADE_AFTER: f32 = 2.0;
const OFF_AFTER: f32 = 4.0;
const FADE_TAU: f32 = 1.5;
/// How fast the gain follows a locked pulse's confidence.
const FOLLOW_TAU: f32 = 0.4;

pub struct Tempo {
    /// A beat of the extrapolated grid, and its period in seconds.
    anchor: Option<Instant>,
    period: f32,
    /// What is left of the last message's correction of the anchor, seconds.
    pending: f32,
    locked: bool,
    confidence: f32,
    gain: f32,
    heard: Option<Instant>,
    last: Option<Instant>,
}

impl Tempo {
    pub fn new() -> Self {
        Self {
            anchor: None,
            period: 0.5,
            pending: 0.0,
            locked: false,
            confidence: 0.0,
            gain: 0.0,
            heard: None,
            last: None,
        }
    }

    pub fn clear(&mut self) {
        *self = Self::new();
    }

    /// A message received at `now`: the next beat is at `beat`.
    pub fn push(
        &mut self,
        now: Instant,
        beat: Instant,
        period_ms: u32,
        confidence: f32,
        locked: bool,
    ) {
        let period = period_ms as f32 / 1000.0;
        // A nonsense period is the daemon's bug: ignore the message.
        if !(0.3..=1.0).contains(&period) || !confidence.is_finite() {
            return;
        }
        self.locked = locked;
        self.confidence = confidence.clamp(0.0, 1.0);
        self.heard = Some(now);
        match self.anchor {
            None => {
                self.anchor = Some(beat);
                self.pending = 0.0;
                self.period = period;
            }
            Some(_) => {
                // The phase stays where it is when the period changes; the beat error then
                // is taken out slowly.
                let phase = self.phase(now).unwrap_or(0.0);
                self.period = period;
                let anchor = shifted(now, -phase * period);
                self.anchor = Some(anchor);
                let error = signed_s(beat, anchor);
                // To the nearer beat: within half a period either way.
                self.pending = error - period * (error / period).round();
            }
        }
    }

    /// The phase in beats (a beat is a whole number), or none without a pulse.
    pub fn phase(&self, now: Instant) -> Option<f32> {
        self.anchor.map(|a| signed_s(now, a) / self.period)
    }

    /// Advances to `now`: the swing's phase and its gain (0 to 1). `others` is how much the
    /// server's beats already carry the swing (0 to 1).
    pub fn step(&mut self, now: Instant, others: f32) -> Option<(f32, f32)> {
        let dt = self.last.map_or(0.0, |last| {
            now.saturating_duration_since(last).as_secs_f32().min(0.25)
        });
        self.last = Some(now);
        let age = self.heard.map_or(f32::INFINITY, |h| signed_s(now, h));
        if age > OFF_AFTER {
            self.clear();
            self.last = Some(now);
            return None;
        }
        // Take the correction out of the anchor, at most a quarter period per beat.
        let slew = (SLEW * dt).min(self.pending.abs()).copysign(self.pending);
        if let Some(anchor) = self.anchor {
            self.anchor = Some(shifted(anchor, slew));
        }
        self.pending -= slew;
        let (target, tau) = if age > FADE_AFTER {
            (0.0, FADE_TAU)
        } else if self.locked {
            (self.confidence, FOLLOW_TAU)
        } else {
            (0.0, FOLLOW_TAU)
        };
        self.gain += (target - self.gain) * (1.0 - (-dt / tau).exp());
        let phase = self.phase(now)?;
        Some((phase, self.gain * (1.0 - others.clamp(0.0, 1.0))))
    }

    /// The beat period in ms.
    pub fn period_ms(&self) -> f32 {
        self.period * 1000.0
    }

    /// How far the daemon believes its pulse, while it says it is locked.
    pub fn locked(&self) -> Option<f32> {
        self.locked.then_some(self.confidence)
    }

    /// The gain of the locked pulse alone (what the onset accents give way for).
    pub fn locked_gain(&self) -> f32 {
        self.gain
    }
}

fn signed_s(a: Instant, b: Instant) -> f32 {
    if a >= b {
        a.duration_since(b).as_secs_f32()
    } else {
        -b.duration_since(a).as_secs_f32()
    }
}

fn shifted(at: Instant, secs: f32) -> Instant {
    let span = std::time::Duration::from_secs_f32(secs.abs());
    if secs >= 0.0 {
        at + span
    } else {
        at.checked_sub(span).unwrap_or(at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    /// A locked 500 ms pulse with beats on 1.0 s + k x 0.5 s, announced every 250 ms.
    type Run = Vec<(u64, Option<(f32, f32)>)>;

    fn run(t0: Instant, until_ms: u64, drift_ms: u64) -> (Tempo, Run) {
        let mut tempo = Tempo::new();
        let mut out = Vec::new();
        let mut ms = 0;
        while ms <= until_ms {
            if ms % 250 == 0 && ms > 0 && ms <= 6_000 {
                let next = (1_000 + drift_ms).max(ms + 1)
                    + (500 - (ms.saturating_sub(1_000 + drift_ms)) % 500) % 500;
                tempo.push(at(t0, ms), at(t0, next), 500, 0.9, true);
            }
            out.push((ms, tempo.step(at(t0, ms), 0.0)));
            ms += 10;
        }
        (tempo, out)
    }

    #[test]
    fn it_swings_on_the_beats_and_its_gain_follows_the_confidence() {
        let t0 = Instant::now();
        let (_, out) = run(t0, 6_000, 0);
        let (phase, gain) = out.iter().find(|(ms, _)| *ms == 5_000).unwrap().1.unwrap();
        assert!((phase - 8.0).abs() < 0.02, "{phase}"); // 1.0 s + 8 beats = 5.0 s
        assert!((gain - 0.9).abs() < 0.03, "{gain}");
    }

    #[test]
    fn an_unlocked_pulse_does_not_swing() {
        let t0 = Instant::now();
        let mut tempo = Tempo::new();
        for ms in (0..3_000).step_by(10) {
            if ms % 250 == 0 {
                tempo.push(at(t0, ms), at(t0, ms + 100), 500, 0.9, false);
            }
            let (_, gain) = tempo.step(at(t0, ms), 0.0).unwrap_or((0.0, 0.0));
            assert!(gain < 0.001, "{gain}");
        }
    }

    #[test]
    fn a_new_message_moves_the_phase_by_at_most_a_quarter_of_a_period_per_beat() {
        let t0 = Instant::now();
        let mut tempo = Tempo::new();
        tempo.push(at(t0, 0), at(t0, 500), 500, 0.9, true);
        tempo.step(at(t0, 0), 0.0);
        // The next message says the beats are 100 ms later than the grid.
        tempo.push(at(t0, 1_000), at(t0, 1_600), 500, 0.9, true);
        let mut previous = tempo.phase(at(t0, 1_000)).unwrap();
        let mut moved = 0.0;
        for ms in (1_010..=2_000).step_by(10) {
            tempo.step(at(t0, ms), 0.0);
            let phase = tempo.phase(at(t0, ms)).unwrap();
            // The grid moves by its own 10 ms (0.02 beat); anything beyond is the correction.
            moved += (previous + 0.02) - phase;
            previous = phase;
        }
        // 100 ms of 500 are taken out in 400 ms at most; over a second all of it is.
        assert!((moved - 0.2).abs() < 0.03, "{moved}");
        // And never faster than a quarter period per beat: 0.25 x 0.5 s = 125 ms per second.
        let t1 = Instant::now();
        let mut tempo = Tempo::new();
        tempo.push(at(t1, 0), at(t1, 500), 500, 0.9, true);
        tempo.step(at(t1, 0), 0.0);
        tempo.push(at(t1, 0), at(t1, 700), 500, 0.9, true); // 200 ms later than the grid
        let before = tempo.phase(at(t1, 100)).unwrap();
        for ms in (10..=100).step_by(10) {
            tempo.step(at(t1, ms), 0.0);
        }
        let after = tempo.phase(at(t1, 100)).unwrap();
        // In 100 ms the grid itself advances 0.2 beat; the correction is at most 0.025 s = 0.05.
        assert!(before - after <= 0.05 + 1e-3, "{before} {after}");
    }

    #[test]
    fn without_messages_it_fades_after_two_seconds_and_is_gone_after_four() {
        let t0 = Instant::now();
        let (_, out) = run(t0, 12_000, 0);
        let gain_at = |ms: u64| out.iter().find(|(m, _)| *m == ms).unwrap().1.map(|g| g.1);
        // The last message came at 6.0 s.
        assert!(gain_at(7_900).unwrap() > 0.8);
        let fading = gain_at(9_000).unwrap();
        assert!(fading < 0.7 && fading > 0.1, "{fading}");
        assert_eq!(gain_at(10_500), None);
    }

    #[test]
    fn the_servers_beats_win_and_a_bad_message_is_ignored() {
        let t0 = Instant::now();
        let mut tempo = Tempo::new();
        tempo.push(at(t0, 0), at(t0, 400), 500, 0.9, true);
        for ms in (0..2_000).step_by(10) {
            tempo.step(at(t0, ms), 0.0);
        }
        assert!(tempo.step(at(t0, 2_000), 1.0).unwrap().1 < 0.001);
        let mut bad = Tempo::new();
        bad.push(at(t0, 0), at(t0, 400), 5, 0.9, true);
        bad.push(at(t0, 0), at(t0, 400), 500, f32::NAN, true);
        assert!(bad.step(at(t0, 10), 0.0).is_none());
    }

    #[test]
    fn a_cleared_pulse_has_no_phase() {
        let t0 = Instant::now();
        let mut tempo = Tempo::new();
        tempo.push(at(t0, 0), at(t0, 400), 500, 0.9, true);
        tempo.clear();
        assert_eq!(tempo.phase(at(t0, 10)), None);
    }

    #[test]
    fn a_new_beat_time_is_corrected_to_the_nearer_beat_of_the_grid() {
        // The grid has a beat every 0.5 s from 0.5 s; 1.9 s is 0.1 s early, 1.6 s 0.1 s late.
        for (beat, pending) in [(1_900, -0.1), (1_600, 0.1)] {
            let t0 = Instant::now();
            let mut tempo = Tempo::new();
            tempo.push(at(t0, 0), at(t0, 500), 500, 0.9, true);
            tempo.push(at(t0, 1_000), at(t0, beat), 500, 0.9, true);
            assert!((tempo.pending - pending).abs() < 1e-4, "{}", tempo.pending);
        }
    }

    #[test]
    fn it_is_gone_only_past_four_seconds_of_silence() {
        let t0 = Instant::now();
        let mut tempo = Tempo::new();
        tempo.push(at(t0, 0), at(t0, 400), 500, 0.9, true);
        assert!(tempo.step(at(t0, 4_000), 0.0).is_some());
        assert_eq!(tempo.step(at(t0, 4_500), 0.0), None);
    }

    #[test]
    fn at_two_seconds_the_gain_still_follows_the_confidence() {
        let t0 = Instant::now();
        let mut tempo = Tempo::new();
        tempo.push(at(t0, 0), at(t0, 400), 600, 0.9, true);
        tempo.step(at(t0, 0), 0.0);
        // No time has passed: nothing moves.
        assert_eq!(tempo.locked_gain(), 0.0);
        tempo.step(at(t0, 2_000), 0.0);
        // One step of the longest frame, 0.25 s, towards 0.9 with a time constant of 0.4 s.
        let want = 0.9 * (1.0 - (-0.625f32).exp());
        assert!((tempo.locked_gain() - want).abs() < 1e-4);
        assert!((tempo.period_ms() - 600.0).abs() < 1e-3);
    }

    #[test]
    fn it_tells_the_confidence_only_while_the_daemon_is_locked() {
        let t0 = Instant::now();
        let mut tempo = Tempo::new();
        assert_eq!(tempo.locked(), None);
        tempo.push(at(t0, 0), at(t0, 400), 500, 0.9, true);
        assert_eq!(tempo.locked(), Some(0.9));
        tempo.push(at(t0, 250), at(t0, 400), 500, 0.6, false);
        assert_eq!(tempo.locked(), None);
        tempo.push(at(t0, 500), at(t0, 900), 500, 0.7, true);
        assert_eq!(tempo.locked(), Some(0.7));
        tempo.clear();
        assert_eq!(tempo.locked(), None);
    }
}
