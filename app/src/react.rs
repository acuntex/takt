//! The reactive values of the playing screen: what the beats, the loudness and the spectrum make
//! of the cover, the glow, the ring and the bands. Pure: it reads dated frames and the clock and
//! returns numbers; the drawing piece decides what to do with them. The attacks and releases are
//! those of the motion guide (7.4).
//!
//! The server announces its frames ahead of time, so the nod can dip before a beat: the caller
//! hands over what is due within [`LEAD`] and the engine dates each effect itself.

use std::time::{Duration, Instant};

use crate::anim::{Curve, Tween};
use crate::viz::{Data, Frame};

/// How far ahead of `now` the caller takes frames from the queue: the nod starts its dip 120 ms
/// before its beat.
pub const LEAD: Duration = Duration::from_millis(120);
/// The spectrum bins the daemon is asked for.
pub const BANDS: usize = 16;

/// The setting: how much the screen reacts. It is the daemon's `beat_reaction`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Intensity {
    Off,
    #[default]
    Subtle,
    Lively,
}

impl<'de> serde::Deserialize<'de> for Intensity {
    /// Anything but a known name is the default, so a newer daemon never breaks the status.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(value.as_str().and_then(Self::parse).unwrap_or_default())
    }
}

impl Intensity {
    /// The wire name, as the daemon stores it.
    pub fn name(self) -> &'static str {
        match self {
            Intensity::Off => "off",
            Intensity::Subtle => "subtle",
            Intensity::Lively => "lively",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        [Intensity::Off, Intensity::Subtle, Intensity::Lively]
            .into_iter()
            .find(|i| i.name() == name)
    }

    fn gain(self) -> f32 {
        match self {
            Intensity::Off => 0.0,
            Intensity::Subtle => 0.5,
            Intensity::Lively => 1.0,
        }
    }
}

/// What the screen shows of the music at one moment. Everything is 0 at rest, apart from `nod`,
/// whose dip before a beat is negative.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reaction {
    /// The cover's nod: about -0.28 just before a beat, 1 just after it, then back to 0.
    pub nod: f32,
    /// The ring of a hit: 1 on a downbeat, 0.7 on another beat, then fading.
    pub ring: f32,
    /// Bass glow, mids, treble and overall loudness.
    pub glow: f32,
    pub mids: f32,
    pub treble: f32,
    pub loudness: f32,
    pub bands: [f32; BANDS],
    /// Where the dominant frequency sits (0 low, 1 high, on a log scale) and how strong it is.
    pub light_pos: f32,
    pub light_level: f32,
    /// How sure the engine is that beats arrive; the lamp shows it.
    pub lamp: f32,
}

impl Reaction {
    /// Nothing reacts: a still frame, or a screen with no music.
    pub const REST: Reaction = Reaction {
        nod: 0.0,
        ring: 0.0,
        glow: 0.0,
        mids: 0.0,
        treble: 0.0,
        loudness: 0.0,
        bands: [0.0; BANDS],
        light_pos: 0.0,
        light_level: 0.0,
        lamp: 0.0,
    };
}

/// A value that follows its target, quicker one way than the other.
#[derive(Clone, Copy)]
struct Follow {
    value: f32,
    attack: f32,
    release: f32,
}

impl Follow {
    const fn new(attack_ms: f32, release_ms: f32) -> Self {
        Self {
            value: 0.0,
            attack: attack_ms / 1000.0,
            release: release_ms / 1000.0,
        }
    }

    fn step(&mut self, target: f32, dt: f32) -> f32 {
        let tau = if target > self.value {
            self.attack
        } else {
            self.release
        };
        self.value += (target - self.value) * (1.0 - (-dt / tau).exp());
        self.value
    }
}

struct Beat {
    at: Instant,
    downbeat: bool,
    fired: bool,
}

/// A type that has sent nothing for this long is at rest: its target goes to zero.
const STALE: Duration = Duration::from_millis(300);
/// A frame that comes late counts as at most this long, so a stall does not jump a value.
const MAX_DT: f32 = 0.1;
const RING_APART: Duration = Duration::from_millis(250);
/// A beat that has not been seen for this long no longer counts as "beats arrive".
const BEATLESS: Duration = Duration::from_millis(1500);
/// A beat's nod is over by then.
const NOD_OVER_MS: f32 = 700.0;

pub struct Engine {
    last: Instant,
    pending: Vec<Frame>,
    beats: Vec<Beat>,
    ring: Option<(Instant, f32)>,
    last_beat_seen: Option<Instant>,
    loud_to: f32,
    bins_to: [f32; BANDS],
    light_to: (f32, f32),
    /// When each type was last heard: loudness, spectrum, f_peak.
    heard: [Option<Instant>; 3],
    stale: Duration,
    loudness: Follow,
    bands: [Follow; BANDS],
    glow: Follow,
    mids: Follow,
    treble: Follow,
    confidence: Follow,
    light_pos: Follow,
    light_level: Follow,
    gain: Tween,
    settle: Tween,
    intensity: Intensity,
}

impl Engine {
    pub fn new(intensity: Intensity, now: Instant) -> Self {
        Self {
            last: now,
            pending: Vec::new(),
            beats: Vec::new(),
            ring: None,
            last_beat_seen: None,
            loud_to: 0.0,
            bins_to: [0.0; BANDS],
            light_to: (0.0, 0.0),
            heard: [None; 3],
            stale: STALE,
            loudness: Follow::new(1200.0, 1800.0),
            bands: [Follow::new(60.0, 400.0); BANDS],
            glow: Follow::new(40.0, 300.0),
            mids: Follow::new(400.0, 800.0),
            treble: Follow::new(30.0, 150.0),
            confidence: Follow::new(600.0, 1200.0),
            light_pos: Follow::new(600.0, 600.0),
            light_level: Follow::new(600.0, 600.0),
            gain: Tween::new(intensity.gain(), 1.0, now),
            settle: Tween::new(1.0, 1.0, now),
            intensity,
        }
    }

    pub fn intensity(&self) -> Intensity {
        self.intensity
    }

    /// A change of the setting glides over 600 ms.
    pub fn set_intensity(&mut self, intensity: Intensity, now: Instant) {
        self.intensity = intensity;
        self.gain.set(now, intensity.gain(), 600.0, Curve::InOut);
    }

    /// New frames from the queue (see [`LEAD`]). Beats are dated at once, the rest waits for its
    /// moment.
    pub fn push(&mut self, frames: Vec<Frame>) {
        for frame in frames {
            match frame.data {
                Data::Beat { downbeat } => self.beats.push(Beat {
                    at: frame.at,
                    downbeat,
                    fired: false,
                }),
                _ => self.pending.push(frame),
            }
        }
    }

    /// Advances to `now`. `playing` is false when nothing plays: every value then lets go with
    /// its own release. `moving` is true while the cover is moved by the layout (a track change,
    /// the dock, a panel): the nod gives way to it and comes back after.
    pub fn step(&mut self, now: Instant, playing: bool, moving: bool) -> Reaction {
        let dt = now
            .saturating_duration_since(self.last)
            .as_secs_f32()
            .min(MAX_DT);
        self.last = now;
        if !playing {
            self.rest(now);
        }
        self.apply_due(now);
        self.let_stale_go(now);
        self.fire_beats(now);
        self.beats
            .retain(|beat| ms_since(now, beat.at) < NOD_OVER_MS);

        let seen = self
            .last_beat_seen
            .is_some_and(|seen| now.saturating_duration_since(seen) < BEATLESS);
        let lively = self.intensity == Intensity::Lively;
        let tau = if lively { 250.0 } else { 600.0 } / 1000.0;
        self.light_pos.attack = tau;
        self.light_pos.release = tau;
        self.light_level.attack = tau;
        self.light_level.release = tau;

        let third = |range: std::ops::Range<usize>, bins: &[f32; BANDS]| {
            let part = &bins[range];
            part.iter().sum::<f32>() / part.len() as f32
        };
        let glow = self.glow.step(third(0..4, &self.bins_to), dt);
        let mids = self.mids.step(third(4..11, &self.bins_to), dt);
        let treble = self.treble.step(third(11..BANDS, &self.bins_to), dt);
        let mut bands = [0.0; BANDS];
        for (band, (follow, to)) in bands
            .iter_mut()
            .zip(self.bands.iter_mut().zip(self.bins_to))
        {
            *band = follow.step(to, dt);
        }
        let loudness = self.loudness.step(self.loud_to, dt);
        let light_pos = self.light_pos.step(self.light_to.0, dt);
        let light_level = self.light_level.step(self.light_to.1, dt);
        let lamp = self.confidence.step(if seen { 1.0 } else { 0.0 }, dt);

        self.settle.set(
            now,
            if moving { 0.0 } else { 1.0 },
            if moving { 150.0 } else { 400.0 },
            Curve::InOut,
        );
        let gain = self.gain.value(now);
        let nod: f32 = self
            .beats
            .iter()
            .map(|beat| nod_at(signed_ms(now, beat.at)))
            .sum::<f32>()
            .clamp(-0.28, 1.0);
        let ring = self.ring.map_or(0.0, |(since, peak)| {
            let t = ms_since(now, since) / 1000.0;
            peak * (t / 0.030).min(1.0) * (-t / 0.330).exp()
        });
        Reaction {
            nod: nod * gain * self.settle.value(now),
            ring: ring * gain,
            glow: glow * gain,
            mids: mids * gain,
            treble: treble * gain,
            loudness: loudness * gain,
            bands: bands.map(|band| band * gain),
            light_pos,
            light_level: light_level * gain,
            lamp: lamp * gain,
        }
    }

    /// Nothing plays: the targets go to zero (the followers release), beats that have not begun
    /// are void.
    fn rest(&mut self, now: Instant) {
        self.pending.clear();
        self.beats.retain(|beat| beat.at <= now);
        self.loud_to = 0.0;
        self.bins_to = [0.0; BANDS];
        self.light_to.1 = 0.0;
        self.last_beat_seen = None;
    }

    fn apply_due(&mut self, now: Instant) {
        self.pending.sort_by_key(|frame| frame.at);
        let due = self.pending.partition_point(|frame| frame.at <= now);
        for frame in self.pending.drain(..due) {
            match frame.data {
                Data::Loudness(level) => {
                    self.loud_to = f32::from(level) / 65535.0;
                    self.heard[0] = Some(frame.at);
                }
                Data::Spectrum(bins) => {
                    self.heard[1] = Some(frame.at);
                    for (i, to) in self.bins_to.iter_mut().enumerate() {
                        *to = bins
                            .get(i * bins.len() / BANDS)
                            .map_or(0.0, |&bin| f32::from(bin) / 65535.0);
                    }
                }
                Data::FPeak { hz, amp } => {
                    self.heard[2] = Some(frame.at);
                    if hz > 0 {
                        self.light_to.0 = log_position(hz);
                    }
                    self.light_to.1 = if hz > 0 {
                        f32::from(amp) / 65535.0
                    } else {
                        0.0
                    };
                }
                // Onsets are not used yet; the beats carry the hits.
                Data::Peak(_) | Data::Beat { .. } => {}
            }
        }
    }

    /// A type that has gone quiet while the music plays comes to rest on its own release.
    fn let_stale_go(&mut self, now: Instant) {
        let quiet = |heard: Option<Instant>| {
            heard.is_none_or(|at| now.saturating_duration_since(at) > self.stale)
        };
        if quiet(self.heard[0]) {
            self.loud_to = 0.0;
        }
        if quiet(self.heard[1]) {
            self.bins_to = [0.0; BANDS];
        }
        if quiet(self.heard[2]) {
            self.light_to.1 = 0.0;
        }
    }

    /// A beat that has come is a hit, unless the last one was under 250 ms ago.
    fn fire_beats(&mut self, now: Instant) {
        self.beats.sort_by_key(|beat| beat.at);
        for beat in self.beats.iter_mut().filter(|b| !b.fired && b.at <= now) {
            beat.fired = true;
            self.last_beat_seen = Some(beat.at);
            let apart = self
                .ring
                .is_none_or(|(since, _)| beat.at.saturating_duration_since(since) >= RING_APART);
            if apart {
                self.ring = Some((beat.at, if beat.downbeat { 1.0 } else { 0.7 }));
            }
        }
    }
}

fn ms_since(now: Instant, then: Instant) -> f32 {
    now.saturating_duration_since(then).as_secs_f32() * 1000.0
}

/// Positive after `then`, negative before it.
fn signed_ms(now: Instant, then: Instant) -> f32 {
    if now >= then {
        ms_since(now, then)
    } else {
        -ms_since(then, now)
    }
}

/// 30 Hz is 0, 16 kHz is 1.
fn log_position(hz: u16) -> f32 {
    let (low, high) = (30f32.ln(), 16_000f32.ln());
    ((f32::from(hz).max(30.0).ln() - low) / (high - low)).clamp(0.0, 1.0)
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// One beat's nod `ms` after it (negative before): dips to -0.28 at 50 ms before, is 1 at 35 ms
/// after, and is gone in about 250 ms.
fn nod_at(ms: f32) -> f32 {
    if ms < -120.0 {
        0.0
    } else if ms < -50.0 {
        -0.28 * smooth((ms + 120.0) / 70.0)
    } else if ms < 35.0 {
        -0.28 + 1.28 * smooth((ms + 50.0) / 85.0)
    } else {
        (-(ms - 35.0) / 80.0).exp()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    fn beat(t0: Instant, ms: u64, downbeat: bool) -> Frame {
        Frame {
            at: at(t0, ms),
            data: Data::Beat { downbeat },
        }
    }

    fn frame(t0: Instant, ms: u64, data: Data) -> Frame {
        Frame {
            at: at(t0, ms),
            data,
        }
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.02
    }

    #[test]
    fn an_engine_reports_the_intensity_it_has_been_given() {
        let t0 = Instant::now();
        for level in [Intensity::Off, Intensity::Subtle, Intensity::Lively] {
            assert_eq!(Engine::new(level, t0).intensity(), level);
        }
        let mut engine = Engine::new(Intensity::Subtle, t0);
        engine.set_intensity(Intensity::Lively, at(t0, 10));
        assert_eq!(engine.intensity(), Intensity::Lively);
    }

    /// Tests feed one frame per value and expect it to stay, so they hold values for good.
    fn held(mut engine: Engine) -> Engine {
        engine.stale = Duration::from_secs(3600);
        engine
    }

    fn lively(t0: Instant) -> Engine {
        held(Engine::new(Intensity::Lively, t0))
    }

    #[test]
    fn the_nod_dips_before_the_beat_pops_after_it_and_lets_go() {
        assert_eq!(nod_at(-200.0), 0.0);
        let lead = LEAD.as_secs_f32() * 1000.0;
        assert_eq!(nod_at(-lead - 1.0), 0.0, "nothing starts before the lead");
        assert!(nod_at(-lead + 5.0) < 0.0, "the dip is inside it");
        assert!(near(nod_at(-120.0), 0.0));
        assert!(near(nod_at(-50.0), -0.28));
        assert!(near(nod_at(35.0), 1.0));
        assert!(nod_at(-85.0) < 0.0 && nod_at(-85.0) > -0.28);
        assert!(nod_at(0.0) > 0.0 && nod_at(0.0) < 1.0);
        assert!(
            nod_at(285.0) < 0.1,
            "about 250 ms after the peak it is gone"
        );
        assert!(nod_at(100.0) > nod_at(200.0));
    }

    #[test]
    fn a_beat_announced_ahead_makes_the_cover_dip_before_it_comes() {
        let t0 = Instant::now();
        let mut engine = lively(t0);
        engine.push(vec![beat(t0, 500, false)]);
        assert!(
            near(engine.step(at(t0, 100), true, false).nod, 0.0),
            "too early"
        );
        assert!(engine.step(at(t0, 440), true, false).nod < -0.2, "the dip");
        assert!(
            near(engine.step(at(t0, 535), true, false).nod, 1.0),
            "the pop"
        );
        assert!(
            engine.step(at(t0, 1_300), true, false).nod.abs() < 0.01,
            "gone"
        );
    }

    #[test]
    fn a_hit_rings_at_once_on_a_downbeat_and_hits_stay_250_ms_apart() {
        let t0 = Instant::now();
        let mut engine = lively(t0);
        engine.push(vec![
            beat(t0, 100, true),
            beat(t0, 200, false),
            beat(t0, 400, false),
        ]);
        let fade = |ms: f32| (-ms / 330.0).exp();
        let early = engine.step(at(t0, 130), true, false).ring;
        assert!(
            near(early, fade(30.0)),
            "a downbeat is 1 at its start: {early}"
        );
        let later = engine.step(at(t0, 430), true, false).ring;
        assert!(
            near(later, 0.7 * fade(30.0)),
            "100 ms after was too close, 300 ms was not: {later}"
        );
        let tail = engine.step(at(t0, 760), true, false).ring;
        let mut quick = lively(t0);
        quick.push(vec![beat(t0, 100, true), beat(t0, 200, false)]);
        assert!(
            near(quick.step(at(t0, 115), true, false).ring, 0.5 * fade(15.0)),
            "30 ms attack"
        );
        assert!(
            near(quick.step(at(t0, 230), true, false).ring, fade(130.0)),
            "the 200 ms beat is too close and does not ring"
        );
        assert!(near(tail, 0.7 * fade(360.0)), "{tail}");
    }

    #[test]
    fn a_value_follows_with_its_own_attack_and_release() {
        let t0 = Instant::now();
        let mut engine = lively(t0);
        engine.push(vec![frame(t0, 0, Data::Loudness(65535))]);
        let mut level = 0.0;
        for step in 1..=12 {
            level = engine.step(at(t0, step * 100), true, false).loudness;
        }
        assert!(
            near(level, 1.0 - (-1.0f32).exp()),
            "after one attack constant: {level}"
        );
        engine.push(vec![frame(t0, 1_200, Data::Loudness(0))]);
        for step in 13..=30 {
            level = engine.step(at(t0, step * 100), true, false).loudness;
        }
        assert!(level > 0.2 && level < 0.4, "release 1.8 s: {level}");
    }

    #[test]
    fn a_frame_that_is_not_due_is_not_applied() {
        let t0 = Instant::now();
        let mut engine = lively(t0);
        engine.push(vec![frame(t0, 500, Data::Loudness(65535))]);
        assert_eq!(engine.step(at(t0, 400), true, false).loudness, 0.0);
        let mut level = 0.0;
        for step in 5..=17 {
            level = engine.step(at(t0, step * 100), true, false).loudness;
        }
        assert!(level > 0.3, "{level}");
    }

    #[test]
    fn the_spectrum_feeds_bands_glow_mids_and_treble() {
        let t0 = Instant::now();
        let mut engine = lively(t0);
        let mut bins = vec![0u16; BANDS];
        bins[0] = 65535;
        bins[1] = 65535;
        bins[2] = 65535;
        bins[3] = 65535;
        engine.push(vec![frame(t0, 0, Data::Spectrum(bins))]);
        let mut reaction = engine.step(t0, true, false);
        for step in 1..=20 {
            reaction = engine.step(at(t0, step * 50), true, false);
        }
        assert!(
            reaction.glow > 0.9 && reaction.glow < 1.01,
            "bass: {}",
            reaction.glow
        );
        assert!(reaction.mids < 0.01 && reaction.treble < 0.01);
        assert!(reaction.bands[0] > 0.9 && reaction.bands[0] < 1.01 && reaction.bands[5] < 0.01);
        // A coarser spectrum is spread over the bands.
        engine.push(vec![frame(t0, 1_000, Data::Spectrum(vec![65535; 4]))]);
        for step in 21..=60 {
            reaction = engine.step(at(t0, step * 50), true, false);
        }
        assert!(reaction.bands.iter().all(|&band| band > 0.9));
    }

    #[test]
    fn the_light_sits_on_the_log_scale_and_a_silent_peak_dims_it() {
        assert_eq!(log_position(30), 0.0);
        assert_eq!(log_position(16_000), 1.0);
        assert!(
            near(log_position(693), 0.5),
            "about the middle: {}",
            log_position(693)
        );
        let t0 = Instant::now();
        let mut engine = lively(t0);
        engine.push(vec![frame(
            t0,
            0,
            Data::FPeak {
                hz: 693,
                amp: 65535,
            },
        )]);
        let mut reaction = engine.step(t0, true, false);
        for step in 1..=20 {
            reaction = engine.step(at(t0, step * 100), true, false);
        }
        assert!(near(reaction.light_pos, 0.5) && reaction.light_level > 0.95);
        engine.push(vec![frame(t0, 2_000, Data::FPeak { hz: 0, amp: 0 })]);
        for step in 21..=40 {
            reaction = engine.step(at(t0, step * 100), true, false);
        }
        assert!(reaction.light_level < 0.05);
        assert!(near(reaction.light_pos, 0.5), "the position stays");
    }

    #[test]
    fn lively_follows_the_light_faster_than_subtle() {
        let t0 = Instant::now();
        let after_250 = |intensity| {
            let mut engine = held(Engine::new(intensity, t0));
            engine.push(vec![frame(
                t0,
                0,
                Data::FPeak {
                    hz: 16_000,
                    amp: 65535,
                },
            )]);
            let mut pos = 0.0;
            for step in 0..=10 {
                pos = engine.step(at(t0, step * 25), true, false).light_pos;
            }
            pos
        };
        assert!(near(after_250(Intensity::Lively), 1.0 - (-1.0f32).exp()));
        assert!(near(
            after_250(Intensity::Subtle),
            1.0 - (-0.25f32 / 0.6).exp()
        ));
    }

    #[test]
    fn the_lamp_rises_with_beats_and_falls_when_they_stop() {
        let t0 = Instant::now();
        let mut engine = lively(t0);
        let beats: Vec<Frame> = (0..10).map(|i| beat(t0, i * 500, false)).collect();
        engine.push(beats);
        let mut lamp = 0.0;
        for step in 1..=50 {
            lamp = engine.step(at(t0, step * 100), true, false).lamp;
        }
        assert!(lamp > 0.5, "beats arrive: {lamp}");
        let during = lamp;
        for step in 51..=100 {
            lamp = engine.step(at(t0, step * 100), true, false).lamp;
        }
        assert!(lamp < during * 0.2, "no beat for 5 s: {lamp}");
    }

    #[test]
    fn off_is_silent_and_subtle_is_half_and_a_change_glides_over_600_ms() {
        let t0 = Instant::now();
        let run = |intensity| {
            let mut engine = held(Engine::new(intensity, t0));
            engine.push(vec![
                beat(t0, 500, true),
                frame(t0, 0, Data::Loudness(65535)),
            ]);
            engine.step(at(t0, 535), true, false)
        };
        let off = run(Intensity::Off);
        assert_eq!(
            (off.nod, off.ring, off.loudness, off.lamp),
            (0.0, 0.0, 0.0, 0.0)
        );
        assert!(near(run(Intensity::Subtle).nod, 0.5));
        assert!(near(run(Intensity::Lively).nod, 1.0));

        // A beat's pop is 1 at 35 ms after it, so the nod then shows the gain itself.
        let gain_at = |ms: u64| {
            let mut engine = held(Engine::new(Intensity::Off, t0));
            engine.set_intensity(Intensity::Lively, t0);
            engine.push(vec![beat(t0, ms - 35, false)]);
            engine.step(at(t0, ms), true, false).nod
        };
        assert!(near(gain_at(300), 0.5), "InOut midpoint: {}", gain_at(300));
        assert!(near(gain_at(635), 1.0), "done after 600 ms");
        assert!(gain_at(100) < 0.2);
    }

    #[test]
    fn a_layout_move_takes_the_nod_away_in_150_ms_and_gives_it_back_in_400() {
        let t0 = Instant::now();
        let mut engine = lively(t0);
        let beats: Vec<Frame> = (0..40).map(|i| beat(t0, i * 500, false)).collect();
        engine.push(beats);
        assert!(near(engine.step(at(t0, 35), true, false).nod, 1.0));
        assert!(
            near(engine.step(at(t0, 535), true, true).nod, 1.0),
            "the move starts now"
        );
        let moving = engine.step(at(t0, 1_035), true, true).nod;
        assert!(moving.abs() < 0.01, "gone after 150 ms: {moving}");
        let resumed = engine.step(at(t0, 1_535), true, false).nod;
        assert!(resumed.abs() < 0.01, "the move ends now: {resumed}");
        let back = engine.step(at(t0, 2_035), true, false).nod;
        assert!(near(back, 1.0), "400 ms later in full: {back}");
    }

    #[test]
    fn when_nothing_plays_every_value_lets_go_with_its_own_release() {
        let t0 = Instant::now();
        let mut engine = lively(t0);
        engine.push(vec![
            frame(t0, 0, Data::Loudness(65535)),
            beat(t0, 5_000, false),
        ]);
        let mut loud = 0.0;
        for step in 1..=40 {
            loud = engine.step(at(t0, step * 100), true, false).loudness;
        }
        assert!(loud > 0.9);
        let just_after = engine.step(at(t0, 4_100), false, false).loudness;
        assert!(
            just_after > loud * 0.9 && just_after < loud,
            "not zeroed: {just_after}"
        );
        let mut rest = just_after;
        for step in 42..=100 {
            rest = engine.step(at(t0, step * 100), false, false).loudness;
        }
        assert!(rest < 0.05, "at rest in about 2 s: {rest}");
        assert_eq!(
            engine.step(at(t0, 5_100), false, false).nod,
            0.0,
            "the beat that never began is void"
        );
    }

    #[test]
    fn subtle_halves_every_output_that_the_setting_scales() {
        let t0 = Instant::now();
        let run = |intensity| {
            let mut engine = held(Engine::new(intensity, t0));
            let mut bins = vec![0u16; BANDS];
            bins.iter_mut().for_each(|bin| *bin = 40_000);
            engine.push(vec![
                frame(t0, 0, Data::Loudness(50_000)),
                frame(t0, 0, Data::Spectrum(bins)),
                frame(
                    t0,
                    0,
                    Data::FPeak {
                        hz: 440,
                        amp: 30_000,
                    },
                ),
                beat(t0, 400, true),
            ]);
            let mut reaction = engine.step(t0, true, false);
            for step in 1..=10 {
                reaction = engine.step(at(t0, step * 100), true, false);
            }
            reaction
        };
        let (full, half) = (run(Intensity::Lively), run(Intensity::Subtle));
        let pairs = [
            (full.ring, half.ring),
            (full.glow, half.glow),
            (full.mids, half.mids),
            (full.treble, half.treble),
            (full.loudness, half.loudness),
            (full.bands[7], half.bands[7]),
            (full.lamp, half.lamp),
        ];
        for (full, half) in pairs {
            assert!(full > 0.05, "something to halve: {full}");
            assert!((half - full * 0.5).abs() < 1e-4, "{half} of {full}");
        }
        assert!(half.light_level > 0.0 && half.light_level < full.light_level);
    }

    #[test]
    fn a_beat_counts_as_seen_for_1500_ms_and_is_forgotten_by_700_ms() {
        let t0 = Instant::now();
        let lamp_after = |last_ms: u64| {
            let mut engine = lively(t0);
            engine.push(vec![beat(t0, 0, false)]);
            let before = engine.step(at(t0, 1_000), true, false).lamp;
            (before, engine.step(at(t0, last_ms), true, false).lamp)
        };
        let (before, rising) = lamp_after(1_499);
        assert!(rising > before, "just inside: still counts");
        let (before, falling) = lamp_after(1_500);
        assert!(falling < before, "from 1500 ms it does not");
        let mut engine = lively(t0);
        engine.push(vec![beat(t0, 0, false)]);
        assert_eq!(
            engine.step(at(t0, 700), true, false).nod,
            0.0,
            "dropped at 700 ms"
        );
    }

    #[test]
    fn a_beat_in_progress_finishes_when_the_music_stops_and_a_silent_peak_has_no_light() {
        let t0 = Instant::now();
        let mut engine = lively(t0);
        engine.push(vec![beat(t0, 1_000, false)]);
        engine.step(at(t0, 1_005), true, false);
        assert!(
            near(engine.step(at(t0, 1_035), false, false).nod, 1.0),
            "the pop is still on its way"
        );
        let mut engine = lively(t0);
        engine.push(vec![frame(t0, 0, Data::FPeak { hz: 0, amp: 65535 })]);
        let mut level = 0.0;
        for step in 1..=20 {
            level = engine.step(at(t0, step * 100), true, false).light_level;
        }
        assert_eq!(level, 0.0, "no dominant frequency, no light");
    }

    #[test]
    fn smooth_is_the_smoothstep() {
        assert_eq!(smooth(0.0), 0.0);
        assert_eq!(smooth(1.0), 1.0);
        assert!(near(smooth(0.5), 0.5));
        assert!(near(smooth(0.25), 0.15625));
        assert_eq!((smooth(-3.0), smooth(4.0)), (0.0, 1.0));
    }
}

#[cfg(test)]
mod stale_tests {
    use super::*;

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    /// A stream that stops sending (a track end, a cleared queue) comes to rest by itself.
    #[test]
    fn a_type_that_goes_quiet_lets_go_after_300_ms() {
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0);
        let frames = |ms: u64| Frame {
            at: at(t0, ms),
            data: Data::Loudness(65535),
        };
        engine.push((0..=10).map(|i| frames(i * 50)).collect());
        let mut level = 0.0;
        for step in 1..=10 {
            level = engine.step(at(t0, step * 50), true, false).loudness;
        }
        assert!(level > 0.2, "while frames come: {level}");
        // The frame at 0 still counts at 300 ms and not at 301 ms.
        let mut inside = Engine::new(Intensity::Lively, t0);
        inside.push(vec![frames(0)]);
        let a = inside.step(at(t0, 250), true, false).loudness;
        let b = inside.step(at(t0, 300), true, false).loudness;
        assert!(b > a, "at 300 ms the frame still counts: {a} then {b}");
        let mut outside = Engine::new(Intensity::Lively, t0);
        outside.push(vec![frames(0)]);
        let a = outside.step(at(t0, 250), true, false).loudness;
        let b = outside.step(at(t0, 301), true, false).loudness;
        assert!(b < a, "from 301 ms it is quiet: {a} then {b}");
    }

    #[test]
    fn a_late_step_moves_a_value_by_at_most_100_ms_of_its_time_constant() {
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0);
        engine.stale = Duration::from_secs(3600);
        engine.push(vec![Frame {
            at: t0,
            data: Data::Loudness(65535),
        }]);
        let level = engine.step(at(t0, 5_000), true, false).loudness;
        assert!(
            (level - (1.0 - (-0.1f32 / 1.2).exp())).abs() < 1e-4,
            "{level}"
        );
    }
}
