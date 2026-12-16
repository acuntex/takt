//! The sky's answer to the beat: every beat sends a ring from the hand's landing on the plane up
//! into the sky, with a thinned trough behind it, and the dots draw in before a beat that is coming.
//! Before the lock low onsets send weak rings from the figure's axis. Pure: it keeps the living
//! waves and says for one dot at rest how large it is now and whether its ink is lit.

use super::hand::smooth;
use super::layout::{CENTRE, PLANE};
use crate::music::{Facts, Source};
use crate::viz::Band;

/// The largest a dot ever gets: there neighbouring dots touch.
pub const REACH: f32 = 18.0;
/// The front's speed in px a second, and the ring's width behind it.
const SPEED: f32 = 1150.0;
const RING: f32 = 115.0;
/// The trough reaches this many ring widths behind the front.
const TROUGH_END: f32 = 2.3;
/// How deep the trough thins a dot at full strength.
const TROUGH: f32 = 0.6;
/// A wave's life in seconds.
const LIFE: f32 = 1.05;
/// What a dot in the ring grows by, and the extra at full strength, in px.
const GROW: f32 = 3.0;
const GROW_HARD: f32 = 10.0;
/// The ring's ink is this much lighter in Y, while the wave lives more than `LIT_LIFE` and is
/// stronger than `LIT_STRENGTH`.
pub const LIT_Y: f32 = 32.0;
const LIT_LIFE: f32 = 0.15;
const LIT_STRENGTH: f32 = 0.2;
/// Before the lock a low onset sends a wave of this share of its strength, at most one per
/// `ONSET_APART` seconds.
const ONSET_SHARE: f32 = 0.3;
const ONSET_APART: f32 = 0.25;
/// An onset is another one if it is at least this many seconds younger than the last would be.
const SAME_ONSET: f32 = 0.001;
/// The deepest inhale, and the last share of the beat interval it takes.
const INHALE: f32 = 0.16;
const INHALE_FROM: f32 = 0.3;
/// At most this many waves live at once; the oldest goes first.
const WAVES: usize = 8;

/// One wave: its origin on the plane (stage x at rest), its age, strength and the reaction's share,
/// both fixed at its birth.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Wave {
    x: f32,
    age: f32,
    strength: f32,
    share: f32,
}

/// What a wave does to a dot at `distance` from its origin.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Effect {
    grow: f32,
    scale: f32,
    lit: bool,
}

fn at(wave: &Wave, distance: f32) -> Effect {
    let q = (SPEED * wave.age - distance) / RING;
    let life = (1.0 - (wave.age / LIFE).powi(2)).max(0.0);
    let (s, share) = (wave.strength, wave.share);
    let calm = Effect {
        grow: 0.0,
        scale: 1.0,
        lit: false,
    };
    if (0.0..1.0).contains(&q) {
        Effect {
            grow: (GROW + GROW_HARD * s) * life * share,
            scale: 1.0,
            lit: life > LIT_LIFE && s > LIT_STRENGTH && share > 0.0,
        }
    } else if (1.0..TROUGH_END).contains(&q) {
        Effect {
            scale: 1.0 - TROUGH * s * life * share,
            ..calm
        }
    } else {
        calm
    }
}

/// The waves that live and the inhale of this frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Swell {
    waves: Vec<Wave>,
    /// Seconds since the last low onset heard, and since the last one that sent a wave.
    heard: f32,
    sent: f32,
    /// The beat the inhale began after, and the coming beat's strength it began with.
    held: Option<(u64, f32)>,
    inhale: f32,
    /// The reaction's share in this frame.
    share: f32,
}

impl Swell {
    pub fn new() -> Self {
        Self {
            waves: Vec::with_capacity(WAVES),
            heard: f32::INFINITY,
            sent: f32::INFINITY,
            held: None,
            inhale: 0.0,
            share: 0.0,
        }
    }

    /// On by `dt` seconds. `landing`: a beat landed this frame at stage x (at rest) `.0`, `.1`
    /// seconds ago. `share` is the reaction's share of every amount (0 while quiet).
    pub fn step(
        &mut self,
        dt: f32,
        facts: Option<&Facts>,
        landing: Option<(f32, f32)>,
        share: f32,
    ) {
        for wave in &mut self.waves {
            wave.age += dt;
        }
        self.waves.retain(|wave| wave.age < LIFE);
        self.heard += dt;
        self.sent += dt;
        self.share = share;
        self.inhale = 0.0;
        let Some(facts) = facts else {
            self.held = None;
            return;
        };
        let locked = facts.source != Source::Onsets;
        if let (true, Some((x, age)), Some(beat)) = (locked, landing, facts.beats[0]) {
            self.send(Wave {
                x,
                age,
                strength: beat.strength,
                share,
            });
        }
        if let Some(low) = facts.onsets[Band::Low as usize] {
            let fresh = low.age + SAME_ONSET < self.heard;
            self.heard = low.age;
            if fresh && !locked && self.sent - low.age >= ONSET_APART {
                self.sent = low.age;
                self.send(Wave {
                    x: CENTRE,
                    age: low.age,
                    strength: ONSET_SHARE * low.strength,
                    share,
                });
            }
        }
        self.breathe(facts, locked);
    }

    fn send(&mut self, wave: Wave) {
        if wave.share <= 0.0 {
            return;
        }
        if self.waves.len() == WAVES {
            self.waves.remove(0);
        }
        self.waves.push(wave);
    }

    fn breathe(&mut self, facts: &Facts, locked: bool) {
        let (Some(beat), Some(next)) = (facts.beats[0], facts.next) else {
            self.held = None;
            return;
        };
        let window = INHALE_FROM * (beat.age + next.ahead);
        if !locked || next.ahead >= window {
            self.held = None;
            return;
        }
        let strength = match self.held {
            Some((id, strength)) if id == beat.id => strength,
            _ => next.strength,
        };
        self.held = Some((beat.id, strength));
        self.inhale =
            INHALE * (0.5 + 0.5 * strength) * smooth(1.0 - next.ahead / window) * self.share;
    }

    /// How much smaller every dot is now, 0 to `INHALE`.
    #[cfg(test)]
    pub fn inhale(&self) -> f32 {
        self.inhale
    }

    /// The radius of a dot of `radius` at its place at rest, and how much lighter in Y its ink is:
    /// as much as the lighting wave's share at its birth allows.
    pub fn dot(&self, (x, y): (f32, f32), radius: f32) -> (f32, f32) {
        let mut r = radius * (1.0 - self.inhale);
        let mut lift: f32 = 0.0;
        for wave in &self.waves {
            let effect = at(wave, (x - wave.x).hypot(y - PLANE));
            r = r * effect.scale + effect.grow;
            if effect.lit {
                lift = lift.max(LIT_Y * wave.share);
            }
        }
        (r.min(REACH), lift)
    }

    /// No wave and no inhale: the sky is as at rest.
    pub fn calm(&self) -> bool {
        self.waves.is_empty() && self.inhale == 0.0
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::music::{Beat, FPeak, Hit, Next};
    use crate::react::BANDS;

    pub(crate) fn facts(source: Source) -> Facts {
        Facts {
            source,
            confidence: 1.0,
            downbeats: false,
            beats: [None; 3],
            next: None,
            onsets: [None; 3],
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

    /// Locked facts with a beat `id` sounded `age` ago and the next one `ahead`.
    pub(crate) fn beat(id: u64, age: f32, strength: f32, next: Option<(f32, f32)>) -> Facts {
        Facts {
            beats: [
                Some(Beat {
                    id,
                    age,
                    strength,
                    downbeat: false,
                }),
                None,
                None,
            ],
            next: next.map(|(ahead, strength)| Next {
                ahead,
                strength,
                downbeat: false,
            }),
            ..facts(Source::Pulse)
        }
    }

    fn low(source: Source, age: f32, strength: f32) -> Facts {
        let mut f = facts(source);
        f.onsets[Band::Low as usize] = Some(Hit { age, strength });
        f
    }

    fn wave(age: f32, strength: f32) -> Wave {
        Wave {
            x: 0.0,
            age,
            strength,
            share: 1.0,
        }
    }

    /// A swell with one full wave from `x` sent `age` seconds ago.
    fn one(x: f32, age: f32, strength: f32) -> Swell {
        let mut swell = Swell::new();
        swell.step(
            0.0,
            Some(&beat(1, 0.0, strength, None)),
            Some((x, 0.0)),
            1.0,
        );
        swell.step(age, Some(&beat(1, age, strength, None)), None, 1.0);
        swell
    }

    /// A dot at rest `d` px right of `x` on the plane.
    fn on_plane(x: f32, d: f32) -> (f32, f32) {
        (x + d, PLANE)
    }

    #[test]
    fn the_ring_has_a_hard_leading_edge() {
        let w = wave(0.4, 1.0);
        let front = SPEED * 0.4;
        let inside = at(&w, front - 1.0);
        assert!(inside.grow > 0.0 && inside.scale == 1.0, "{inside:?}");
        let ahead = at(&w, front + 1.0);
        assert_eq!((ahead.grow, ahead.scale, ahead.lit), (0.0, 1.0, false));
    }

    #[test]
    fn the_ring_and_the_trough_have_their_widths() {
        let (age, s) = (0.5, 0.8);
        let w = wave(age, s);
        let front = SPEED * age;
        let life = 1.0 - (age / LIFE).powi(2);
        let ring = at(&w, front - RING + 1.0);
        assert!((ring.grow - (GROW + GROW_HARD * s) * life).abs() < 1e-4);
        for behind in [RING + 1.0, RING * TROUGH_END - 1.0] {
            let trough = at(&w, front - behind);
            assert_eq!(trough.grow, 0.0);
            assert!((trough.scale - (1.0 - TROUGH * s * life)).abs() < 1e-4);
        }
        let past = at(&w, front - RING * TROUGH_END - 1.0);
        assert_eq!((past.grow, past.scale), (0.0, 1.0));
    }

    #[test]
    fn a_smaller_share_makes_a_shallower_trough() {
        let (age, s) = (0.5, 0.8);
        let half = Wave {
            share: 0.5,
            ..wave(age, s)
        };
        let life = 1.0 - (age / LIFE).powi(2);
        let trough = at(&half, SPEED * age - RING - 1.0);
        assert!((trough.scale - (1.0 - TROUGH * s * life * 0.5)).abs() < 1e-4);
    }

    #[test]
    fn a_wave_fades_over_its_life() {
        let grow = |age: f32| at(&wave(age, 1.0), SPEED * age - 1.0).grow;
        assert!(grow(0.1) > grow(0.5) && grow(0.5) > grow(0.9) && grow(0.9) > 0.0);
        assert_eq!(grow(LIFE), 0.0);
    }

    #[test]
    fn only_a_strong_living_wave_lights() {
        let lit = |age: f32, s: f32| at(&wave(age, s), SPEED * age - 1.0).lit;
        assert!(lit(0.2, LIT_STRENGTH + 0.01));
        assert!(!lit(0.2, LIT_STRENGTH));
        // life = 1 - (age / LIFE)^2 crosses LIT_LIFE here.
        let edge = LIFE * (1.0 - LIT_LIFE).sqrt();
        assert!(lit(edge - 0.01, 1.0) && !lit(edge + 0.01, 1.0));
    }

    #[test]
    fn every_landing_sends_one_wave_from_its_ictus() {
        let (x, age) = (700.0, 0.3);
        let swell = one(x, age, 1.0);
        let front = SPEED * age;
        for side in [-1.0, 1.0] {
            let (r, lift) = swell.dot(on_plane(x, side * (front - 10.0)), 4.0);
            assert!(r > 4.0 && lift == LIT_Y, "{side}");
        }
        // Up into the sky too, by the same distance.
        let (r, _) = swell.dot((x, PLANE - front + 10.0), 4.0);
        assert!(r > 4.0);
        assert_eq!(swell.dot(on_plane(x, front + 10.0), 4.0), (4.0, 0.0));
        // A wave already flying when its landing is told starts at that age.
        let mut late = Swell::new();
        late.step(0.0, Some(&beat(1, 0.1, 1.0, None)), Some((x, 0.1)), 1.0);
        let d = SPEED * 0.1 - 10.0;
        assert!(late.dot(on_plane(x, d), 4.0).0 > 4.0);
    }

    #[test]
    fn before_the_lock_low_onsets_send_weak_waves_from_the_axis() {
        let mut swell = Swell::new();
        swell.step(0.0, Some(&low(Source::Onsets, 0.0, 1.0)), None, 1.0);
        assert_eq!(swell.waves.len(), 1);
        let wave = swell.waves[0];
        assert_eq!((wave.x, wave.strength), (CENTRE, ONSET_SHARE));
        // The same onset in the next frame is no new one.
        swell.step(0.3, Some(&low(Source::Onsets, 0.3, 1.0)), None, 1.0);
        assert_eq!(swell.waves.len(), 1);
        // A softer onset sends a weaker wave.
        let mut soft = Swell::new();
        soft.step(0.0, Some(&low(Source::Onsets, 0.0, 0.5)), None, 1.0);
        assert_eq!(soft.waves[0].strength, ONSET_SHARE * 0.5);
    }

    #[test]
    fn onsets_closer_than_apart_send_one_wave() {
        let mut swell = Swell::new();
        swell.step(0.0, Some(&low(Source::Onsets, 0.0, 1.0)), None, 1.0);
        swell.step(0.2, Some(&low(Source::Onsets, 0.0, 1.0)), None, 1.0);
        assert_eq!(swell.waves.len(), 1, "200 ms later");
        swell.step(0.1, Some(&low(Source::Onsets, 0.06, 1.0)), None, 1.0);
        assert_eq!(
            swell.waves.len(),
            1,
            "240 ms after the first, heard 60 ms late"
        );
        swell.step(0.06, Some(&low(Source::Onsets, 0.0, 1.0)), None, 1.0);
        assert_eq!(swell.waves.len(), 2, "360 ms after the first");
    }

    #[test]
    fn after_the_lock_onsets_send_none_and_before_it_landings_none() {
        let mut locked = Swell::new();
        let mut f = beat(1, 0.0, 1.0, None);
        f.onsets[Band::Low as usize] = Some(Hit {
            age: 0.0,
            strength: 1.0,
        });
        locked.step(0.0, Some(&f), None, 1.0);
        assert!(locked.waves.is_empty());
        let mut open = Swell::new();
        let mut f = facts(Source::Onsets);
        f.beats = beat(1, 0.0, 1.0, None).beats;
        open.step(0.0, Some(&f), Some((500.0, 0.0)), 1.0);
        assert!(open.waves.is_empty());
        // An onset heard while locked is no new one when the lock is lost.
        locked.step(0.3, Some(&low(Source::Onsets, 0.3, 1.0)), None, 1.0);
        assert!(locked.waves.is_empty());
    }

    #[test]
    fn nothing_moves_with_share_zero() {
        let mut swell = Swell::new();
        let f = beat(1, 0.2, 1.0, Some((0.05, 1.0)));
        swell.step(0.0, Some(&f), Some((500.0, 0.0)), 0.0);
        swell.step(0.0, Some(&low(Source::Onsets, 0.0, 1.0)), None, 0.0);
        assert!(swell.calm());
        assert_eq!(swell.dot(on_plane(500.0, 0.0), 5.0), (5.0, 0.0));
    }

    #[test]
    fn subtle_is_half_of_every_amount() {
        let (x, age) = (500.0, 0.3);
        let half = {
            let mut swell = Swell::new();
            swell.step(0.0, Some(&beat(1, 0.0, 1.0, None)), Some((x, 0.0)), 0.5);
            swell.step(age, Some(&beat(1, age, 1.0, None)), None, 0.5);
            swell
        };
        let full = one(x, age, 1.0);
        let d = SPEED * age - 10.0;
        let grown = |s: &Swell| s.dot(on_plane(x, d), 4.0).0 - 4.0;
        assert!((grown(&half) - grown(&full) / 2.0).abs() < 1e-4);
        assert_eq!(half.dot(on_plane(x, d), 4.0).1, LIT_Y / 2.0);
        assert_eq!(full.dot(on_plane(x, d), 4.0).1, LIT_Y);
    }

    #[test]
    fn a_wave_keeps_its_light_when_the_share_drops() {
        // A quiet passage or a pause while the ring is in the sky: it ends as it began.
        let (x, age) = (500.0, 0.3);
        let mut swell = one(x, age, 1.0);
        swell.step(0.0, None, None, 0.0);
        let d = SPEED * age - 10.0;
        let (r, lift) = swell.dot(on_plane(x, d), 4.0);
        assert!(r > 4.0);
        assert_eq!(lift, LIT_Y);
    }

    #[test]
    fn old_waves_go_and_the_count_is_capped() {
        let mut swell = one(500.0, 0.0, 1.0);
        swell.step(LIFE, Some(&beat(1, LIFE, 1.0, None)), None, 1.0);
        assert!(swell.calm());
        let mut swell = Swell::new();
        for i in 0..WAVES + 3 {
            let f = beat(i as u64, 0.0, 1.0, None);
            swell.step(0.01, Some(&f), Some((i as f32, 0.0)), 1.0);
        }
        assert_eq!(swell.waves.len(), WAVES);
        assert_eq!(swell.waves[0].x, 3.0, "the oldest went first");
    }

    #[test]
    fn two_rings_on_one_dot_stop_at_reach() {
        let mut swell = Swell::new();
        for x in [500.0, 520.0] {
            swell.step(0.0, Some(&beat(1, 0.0, 1.0, None)), Some((x, 0.0)), 1.0);
        }
        swell.step(0.1, Some(&beat(1, 0.1, 1.0, None)), None, 1.0);
        assert_eq!(
            swell.dot(on_plane(510.0, SPEED * 0.1 - 20.0), 12.0).0,
            REACH
        );
    }

    #[test]
    fn the_inhale_begins_at_seventy_percent_and_ends_on_the_beat() {
        let interval = 0.5;
        let inhale = |ahead: f32| {
            let mut swell = Swell::new();
            let f = beat(1, interval - ahead, 0.4, Some((ahead, 1.0)));
            swell.step(0.0, Some(&f), None, 1.0);
            swell.inhale()
        };
        assert_eq!(inhale(INHALE_FROM * interval + 0.001), 0.0);
        assert!(inhale(INHALE_FROM * interval - 0.01) > 0.0);
        assert!(inhale(0.1) < inhale(0.05));
        assert!((inhale(0.0) - INHALE).abs() < 1e-5);
        // A weak coming beat draws in less; nothing known about it is 0.5.
        let mut swell = Swell::new();
        swell.step(
            0.0,
            Some(&beat(1, interval, 0.4, Some((0.0, 0.0)))),
            None,
            1.0,
        );
        assert!((swell.inhale() - INHALE * 0.5).abs() < 1e-5);
        // Subtle draws in half as far.
        let mut subtle = Swell::new();
        subtle.step(
            0.0,
            Some(&beat(1, interval, 0.4, Some((0.0, 1.0)))),
            None,
            0.5,
        );
        assert!((subtle.inhale() - INHALE * 0.5).abs() < 1e-5);
        // Every dot is smaller by it.
        let (r, _) = swell.dot((100.0, 100.0), 10.0);
        assert!((r - 10.0 * (1.0 - swell.inhale())).abs() < 1e-5);
    }

    #[test]
    fn the_inhale_keeps_the_strength_it_began_with() {
        let mut swell = Swell::new();
        swell.step(0.0, Some(&beat(1, 0.4, 0.4, Some((0.1, 0.0)))), None, 1.0);
        let weak = swell.inhale();
        swell.step(
            0.05,
            Some(&beat(1, 0.45, 0.4, Some((0.05, 1.0)))),
            None,
            1.0,
        );
        let expected = INHALE * 0.5 * smooth(1.0 - 0.05 / (INHALE_FROM * 0.5));
        assert!(
            (swell.inhale() - expected).abs() < 1e-5,
            "{weak} {}",
            swell.inhale()
        );
        // The next beat begins again with its own.
        swell.step(0.5, Some(&beat(2, 0.45, 0.4, Some((0.05, 1.0)))), None, 1.0);
        let expected = INHALE * smooth(1.0 - 0.05 / (INHALE_FROM * 0.5));
        assert!((swell.inhale() - expected).abs() < 1e-5);
    }

    #[test]
    fn no_inhale_without_a_lock_or_a_coming_beat() {
        let mut swell = Swell::new();
        swell.step(0.0, Some(&beat(1, 0.45, 1.0, None)), None, 1.0);
        assert_eq!(swell.inhale(), 0.0);
        let mut f = beat(1, 0.45, 1.0, Some((0.05, 1.0)));
        f.source = Source::Onsets;
        swell.step(0.0, Some(&f), None, 1.0);
        assert_eq!(swell.inhale(), 0.0);
        swell.step(0.0, Some(&beat(1, 0.45, 1.0, Some((0.05, 1.0)))), None, 1.0);
        assert!(swell.inhale() > 0.0);
        swell.step(0.0, None, None, 1.0);
        assert_eq!(swell.inhale(), 0.0, "no facts: paused");
    }

    #[test]
    fn without_facts_the_waves_age_out() {
        let mut swell = one(500.0, 0.2, 1.0);
        swell.step(0.5, None, None, 1.0);
        assert!(!swell.calm());
        swell.step(0.5, None, None, 1.0);
        assert!(swell.calm());
    }

    #[test]
    fn the_same_facts_give_the_same_swell() {
        let run = || {
            let mut swell = Swell::new();
            for i in 0..40 {
                let t = i as f32 * 0.02;
                let f = beat(i / 10, t % 0.2, 0.7, Some((0.2 - t % 0.2, 0.9)));
                let landing = (i % 10 == 0).then_some((400.0 + i as f32, 0.0));
                swell.step(0.02, Some(&f), landing, 1.0);
            }
            swell
        };
        assert_eq!(run(), run());
    }
}
