//! The reactive values of the playing screen: what the beats, the loudness and the spectrum make
//! of the cover, the glow, the ring and the bands. Pure: it reads dated frames and the clock and
//! returns numbers; the drawing piece decides what to do with them. The attacks and releases are
//! those of the motion guide (7.4).
//!
//! The server announces its frames ahead of time, so the nod can dip before a beat: the caller
//! hands over what is due within [`LEAD`] and the engine dates each effect itself.

use std::time::{Duration, Instant};

use crate::anim::{Curve, Tween};
use crate::avail::{Availability, Gains, Kind};
use crate::calib;
use crate::viz::{Band, Data, Frame};

/// How far ahead of `now` the caller takes frames from the queue: the nod starts its dip 120 ms
/// before its beat.
pub const LEAD: Duration = Duration::from_millis(120);

/// How much earlier than their date beats are scheduled, in ms: Music Assistant dates them about
/// 120 ms after the audible onset (measured with `scripts/viz`, spec 7.4b). 0 until a second track
/// and a slow-motion check on the TV confirm it; then 105, a little under the measurement so a beat
/// is never early. Re-measure on every Music Assistant upgrade.
pub const BEAT_LEAD_MS: u64 = 0;

/// `at` moved `lead_ms` earlier (the start of time at most).
fn led(at: Instant, lead_ms: u64) -> Instant {
    at.checked_sub(Duration::from_millis(lead_ms)).unwrap_or(at)
}
/// The spectrum bins the daemon is asked for.
pub const BANDS: usize = 16;

/// The setting: how much the screen reacts. It is the daemon's `beat_reaction`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Intensity {
    Off,
    Subtle,
    #[default]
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

    /// How far the cover tilts at most, in degrees.
    fn sway_deg(self) -> f32 {
        match self {
            Intensity::Off => 0.0,
            Intensity::Subtle => 0.35,
            Intensity::Lively => 0.75,
        }
    }

    /// The share of every amount.
    pub fn gain(self) -> f32 {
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
    /// The cover's tilt in degrees, positive clockwise: it rocks on the beats, side to side.
    pub sway: f32,
    /// The quiet passage gate (0 in a quiet passage, 1 in a loud one), whether the mode is
    /// Lively, and how far the setting is on (0 off, 1 from Subtle's gain on; it glides).
    pub gate: f32,
    pub lively: bool,
    pub on: f32,
    /// The last ring: how long ago it started (ms) and its strength before the intensity (1 on
    /// a downbeat, 0.7 on another beat); 0 when there is none.
    pub ring_ms: f32,
    /// The status figure's dot: its phase on the path (0 to 4, beat 1 at 0; it walks a segment per
    /// beat) and how much it pops (1 at rest, up to 1.45 in Lively and 1.30 in Subtle).
    pub conduct: f32,
    pub pop: f32,
    pub ring_peak: f32,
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
        sway: 0.0,
        gate: 0.0,
        lively: false,
        on: 0.0,
        ring_ms: 0.0,
        ring_peak: 0.0,
        conduct: 0.0,
        pop: 1.0,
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

/// The quiet passage gate: loudness below 0.12 gives 0, above 0.55 gives 1, a smoothstep between.
pub fn gate(loudness: f32) -> f32 {
    let t = ((loudness - 0.12) / (0.55 - 0.12)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A type that has sent nothing for this long is at rest: its target goes to zero.
const STALE: Duration = Duration::from_millis(300);
/// A frame that comes late counts as at most this long, so a stall does not jump a value.
const MAX_DT: f32 = 0.1;
const RING_APART: Duration = Duration::from_millis(250);
/// A beat that has not been seen for this long no longer counts as "beats arrive".
const BEATLESS: Duration = Duration::from_millis(1500);

/// The beat effects glide down this long when the beats left or were cleared.
const BEAT_RELEASE_MS: f32 = 600.0;
/// The gap the sway assumes before it has seen two beats, and the longest one it believes.
const SWING_GAP: Duration = Duration::from_millis(500);
const SWING_GAP_MAX: Duration = Duration::from_millis(1500);
/// A beat's nod is over by then.
const NOD_OVER_MS: f32 = 700.0;

pub struct Engine {
    last: Instant,
    pending: Vec<Frame>,
    beats: Vec<Beat>,
    /// Beats received since the last clear, for the trace log only.
    beats_seen: u32,
    /// Where the dot's walk and the cover's tilt were shown last: they may not move faster than
    /// [`WALK_SPEED`] and [`TILT_SPEED`], whatever the sources do (a clear, a handover).
    shown: Option<(f32, f32, Instant)>,
    ring: Option<(Instant, f32)>,
    /// The daemon's onsets that are not yet due, the ones that fired lately (time, strength) for
    /// the nod, how much they look like a pulse, and the last of each kind of effect.
    onsets: Vec<(Instant, f32, Band)>,
    fired_onsets: Vec<(Instant, f32)>,
    pulse: crate::onsets::Confidence,
    onset_ring: Option<(Instant, f32)>,
    onset_pop: Option<(Instant, f32)>,
    kick: Option<(Instant, f32)>,
    last_beat_seen: Option<Instant>,
    /// The beats counted so far and the gap between the last two: the sway swings once per beat.
    swing: (u32, Duration, Option<Instant>),
    /// The daemon's pulse, for the sway while the server's beats are not there.
    tempo: crate::tempo::Tempo,
    loud_to: f32,
    /// The last loudness that was heard (not zeroed by staleness): what judges a beat.
    last_level: Option<f32>,
    /// The stream's loudness range, the quiet state and the band gains (spec 7.4b): they follow
    /// the stream, so a track change does not touch them; a reconnect does.
    range: calib::Loudness,
    quiet: calib::Quiet,
    band_gains: calib::Bands,
    /// When the last loudness and the last spectrum frame were due, for their durations.
    frame_at: [Option<Instant>; 2],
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
    gates: Option<Availability>,
    /// The beat effects' strength: the gates' ramp, smoothed so that a clear in the middle of a
    /// pop lets the nod go softly instead of cutting it.
    beat_ramp: Tween,
}

/// The fastest the dot walks on its loop (segments per second; a beat at 120 BPM is two) and the
/// fastest the cover tilts (degrees per second; the beats' own swing peaks near 10).
const WALK_SPEED: f32 = 12.0;
const TILT_SPEED: f32 = 20.0;

/// From `from` to `to` on the four-segment loop, the short way round: -2 up to 2.
fn short_way(from: f32, to: f32) -> f32 {
    let ahead = (to - from).rem_euclid(4.0);
    if ahead >= 2.0 {
        ahead - 4.0
    } else {
        ahead
    }
}

/// The dot's walk `dt` seconds on its way to `target` on the loop, the short way round.
fn glide_walk(walk: f32, target: f32, dt: f32) -> f32 {
    let d = short_way(walk, target);
    (walk + d.clamp(-WALK_SPEED * dt, WALK_SPEED * dt)).rem_euclid(4.0)
}

/// The cover's tilt `dt` seconds on its way to `target`.
fn glide_tilt(tilt: f32, target: f32, dt: f32) -> f32 {
    tilt + (target - tilt).clamp(-TILT_SPEED * dt, TILT_SPEED * dt)
}

/// Where the dot is between two walks on the four-segment loop, `g` of the way from `from` to
/// `to`, taking the short way round: a plain mix would run the dot across the whole path when
/// one of them has wrapped from 4 to 0.
fn blend_walk(from: f32, to: f32, g: f32) -> f32 {
    (from + g * short_way(from, to)).rem_euclid(4.0)
}

/// The trace of the beats' arrival names the first, the fourth (the ramp starts there) and every
/// 32nd since the last clear.
fn traced(beat: u32) -> bool {
    matches!(beat, 1 | 4) || beat.is_multiple_of(32)
}

/// What is left of the onsets' accents while the daemon's pulse is locked (by `locked_gain`) and
/// the server's beats are not there (`beat_ramp` below 1).
fn giving_way(locked_gain: f32, beat_ramp: f32) -> f32 {
    1.0 - 0.5 * locked_gain * (1.0 - beat_ramp)
}

impl Engine {
    pub fn new(intensity: Intensity, now: Instant) -> Self {
        Self {
            last: now,
            pending: Vec::new(),
            beats: Vec::new(),
            beats_seen: 0,
            shown: None,
            ring: None,
            onsets: Vec::new(),
            fired_onsets: Vec::new(),
            pulse: crate::onsets::Confidence::new(),
            onset_ring: None,
            onset_pop: None,
            kick: None,
            last_beat_seen: None,
            swing: (0, SWING_GAP, None),
            tempo: crate::tempo::Tempo::new(),
            loud_to: 0.0,
            last_level: None,
            range: calib::Loudness::new(),
            quiet: calib::Quiet::default(),
            band_gains: calib::Bands::new(),
            frame_at: [None; 2],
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
            gates: None,
            beat_ramp: Tween::new(1.0, 1.0, now),
        }
    }

    /// Lets the effects of each data type enter and leave by its availability (motion guide
    /// 7.4a), as the screen does. Without it every type counts as there, which is what the tests
    /// of the followers want.
    pub fn with_availability(mut self, now: Instant) -> Self {
        self.gates = Some(Availability::new(now));
        self.beat_ramp = Tween::new(0.0, 1.0, now);
        self
    }

    /// A track change or a clear from the server: what was pending is void and every effect lets
    /// go with its own release, never at once.
    pub fn clear(&mut self, now: Instant) {
        crate::log_line(&format!("clear after {} beats", self.beats_seen));
        self.beats_seen = 0;
        self.rest(now);
        if let Some(gates) = &mut self.gates {
            gates.clear(now);
        }
    }

    /// Whether the quiet rule holds now, and the gain of a spectrum band (the replay measures them).
    #[cfg(test)]
    pub fn is_quiet(&self) -> bool {
        self.silent()
    }

    #[cfg(test)]
    pub fn band_gain(&self, band: usize) -> f32 {
        self.band_gains.gain(band)
    }

    /// A (re)connect to the daemon: the stream's calibration starts again.
    pub fn reset_calibration(&mut self) {
        self.range.reset();
        self.quiet.reset();
        self.band_gains.reset();
        self.frame_at = [None; 2];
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
                Data::Beat { downbeat } => {
                    self.beats_seen += 1;
                    if traced(self.beats_seen) {
                        crate::log_line(&format!(
                            "beat {} since the clear, due in {:.0} ms",
                            self.beats_seen,
                            signed_ms(frame.at, Instant::now())
                        ));
                    }
                    self.beats.push(Beat {
                        at: led(frame.at, BEAT_LEAD_MS),
                        downbeat,
                        fired: false,
                    });
                }
                // The daemon's onsets: only the strong ones count, dated as sent (no lead: they
                // have no dip to anticipate).
                Data::Onset { strength, band } => {
                    if strength >= crate::onsets::MIN_STRENGTH {
                        self.onsets.push((frame.at, strength, band));
                    }
                }
                Data::Pulse {
                    beat,
                    period_ms,
                    confidence,
                    locked,
                } => self
                    .tempo
                    .push(frame.at, beat, period_ms, confidence, locked),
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
            if let Some(gates) = &mut self.gates {
                gates.clear(now);
            }
        }
        self.apply_due(now);
        match self.last_level {
            Some(x) => {
                self.quiet.step(x, self.range.bounds(), dt);
            }
            None => self.quiet.reset(),
        }
        self.let_stale_go(now);
        self.fire_beats(now);
        self.fire_onsets(now);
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
        let gains = self
            .gates
            .as_mut()
            .map_or(Gains::ALL, |gates| gates.step(now));
        // Loudness alone moves the glow a little (80 % of it); the real bass takes over as the
        // spectrum comes in.
        // The build over four beats lands with each beat; only the way down is glided.
        if gains.beat_ramp < self.beat_ramp.value(now) {
            self.beat_ramp
                .set(now, gains.beat_ramp, BEAT_RELEASE_MS, Curve::InOut);
        } else {
            self.beat_ramp = Tween::new(gains.beat_ramp, 1.0, now);
        }
        let beat_ramp = self.beat_ramp.value(now);
        let loudness = loudness * gains.loudness;
        let glow = glow * gains.spectrum + loudness * 0.8 * (1.0 - gains.spectrum);
        let (mids, treble) = (mids * gains.spectrum, treble * gains.spectrum);
        let bands = bands.map(|band| band * gains.spectrum);
        let light_level = light_level * gains.f_peak;
        let silent = self.silent();
        // What is left over when the beats are there, times how much the onsets look like a pulse.
        let o_gain = crate::onsets::gain(beat_ramp, self.pulse.step(now));
        let o_set = onset_setting(gain);
        // The daemon's pulse carries the swing where the server's beats do not; it keeps the
        // sway to the beats once those are there. While it is locked, the accents give way.
        let pulse = self.tempo.step(now, beat_ramp);
        let pulse_sway = pulse.map_or(0.0, |(phase, g)| {
            -self.intensity.sway_deg() * g * (std::f32::consts::PI * phase).cos()
        });
        // The pulse's beats drive the figure and the halo too, where the server's do not: the
        // dot's walk on the path, the ms since the last beat and the gain.
        let pulse_beat = pulse.filter(|(_, g)| *g >= 0.01).map(|(phase, g)| {
            let since_ms = phase.rem_euclid(1.0) * self.tempo.period_ms();
            (phase.rem_euclid(4.0), since_ms, g)
        });
        let o_set = o_set * giving_way(self.tempo.locked_gain(), beat_ramp);
        let onset_nod: f32 = self
            .fired_onsets
            .iter()
            .map(|&(at, strength)| onset_nod_at(signed_ms(now, at)) * strength)
            .sum();
        let kick = self.kick.map_or(0.0, |(at, strength)| {
            0.15 * strength * (-ms_since(now, at) / 300.0).exp()
        });
        let nod: f32 = self
            .beats
            .iter()
            // A beat announced into silence does not dip the cover before it is dropped.
            .filter(|beat| !silent || beat.fired)
            .map(|beat| nod_at(signed_ms(now, beat.at)))
            .sum::<f32>()
            .clamp(-0.28, 1.0);
        let ring = self.ring.map_or(0.0, |(since, peak)| {
            let t = ms_since(now, since) / 1000.0;
            peak * (t / 0.030).min(1.0) * (-t / 0.330).exp()
        });
        let on = (gain * 4.0).min(1.0);
        let server_walk = self.conduct(now) * lamp;
        let mut reaction = Reaction {
            nod: (nod * beat_ramp * gain + onset_nod * o_gain * o_set).clamp(-0.28, 1.0)
                * self.settle.value(now),
            ring: ring * beat_ramp * gain,
            // Onsets move the glow only while there is no spectrum to do it.
            glow: (glow + kick * o_gain * o_set * (1.0 - gains.spectrum)) * gain,
            mids: mids * gain,
            treble: treble * gain,
            loudness: loudness * gain,
            bands: bands.map(|band| band * gain),
            light_pos,
            light_level: light_level * gain,
            lamp: lamp * gain,
            sway: (self.sway(now) * beat_ramp + pulse_sway) * self.settle.value(now),
            gate: gate(loudness),
            lively,
            on,
            ring_ms: self.last_ring(beat_ramp, o_gain * o_set, pulse_beat).0,
            // A crossfade from the server's beats to the pulse's, so the dot does not hop.
            conduct: match pulse_beat {
                Some((walk, _, g)) => blend_walk(server_walk, walk, g) * on,
                None => server_walk * on,
            },
            pop: 1.0
                + (self.pop(now) - 1.0) * lamp * on
                + (self.onset_pop(now) - 1.0) * o_gain * on
                + pulse_beat.map_or(0.0, |(_, since, g)| {
                    (crate::figure::pop(since, if lively { 1.45 } else { 1.30 }) - 1.0) * g * on
                }),
            ring_peak: self.last_ring(beat_ramp, o_gain * o_set, pulse_beat).1,
        };
        // The dot and the tilt glide to what the sources say: a clear, the handover from the
        // pulse to the server's beats or the first beat may move the target by a whole segment
        // or a degree within one frame, which the eye sees as a jump.
        let (walk, tilt) = match self.shown {
            Some((walk, tilt, then)) => {
                let dt = now.saturating_duration_since(then).as_secs_f32();
                (
                    glide_walk(walk, reaction.conduct, dt),
                    glide_tilt(tilt, reaction.sway, dt),
                )
            }
            None => (reaction.conduct, reaction.sway),
        };
        self.shown = Some((walk, tilt, now));
        reaction.conduct = walk;
        reaction.sway = tilt;
        reaction
    }

    /// How long ago the newest ring began (ms) and its strength: a beat's, scaled by the beat
    /// ramp, or an onset's, scaled by the onset gain; 0 and 0 when there is none.
    fn last_ring(&self, beat_ramp: f32, o_gain: f32, pulse: Option<(f32, f32, f32)>) -> (f32, f32) {
        let beat = self.ring.map(|(at, peak)| (at, peak * beat_ramp));
        // The onsets' ring counts only where they count for more than the beats do.
        let onset = self
            .onset_ring
            .filter(|_| o_gain > beat_ramp)
            .map(|(at, peak)| (at, peak * o_gain));
        let newest = match (beat, onset) {
            (Some(b), Some(o)) => Some(if o.0 > b.0 { o } else { b }),
            (b, o) => b.or(o),
        };
        let found = newest.map(|(at, peak)| (ms_since(self.last, at), peak));
        // The pulse's ring: a beat's strength (0.7) times its gain, as young as its last beat.
        match (found, pulse) {
            // The server's or the onsets' ring is kept while it is younger or stronger.
            (Some(f), Some((_, since, g))) if f.0 <= since || f.1 >= 0.7 * g => Some(f),
            (_, Some((_, since, g))) => Some((since, 0.7 * g)),
            (f, None) => f,
        }
        .unwrap_or((0.0, 0.0))
    }

    /// The dot's pop since the last onset: in place, 1.15 (1.25 in Lively) times the strength.
    fn onset_pop(&self, now: Instant) -> f32 {
        let Some((at, strength)) = self.onset_pop else {
            return 1.0;
        };
        let peak = if self.intensity == Intensity::Lively {
            0.25
        } else {
            0.15
        };
        crate::figure::pop(ms_since(now, at), 1.0 + peak * strength)
    }

    /// The status figure's phase before the confidence: one segment per beat counted (it wraps
    /// after four), and the share of the way to the next beat, which it waits at once it is there.
    fn conduct(&self, now: Instant) -> f32 {
        let (count, gap, Some(last)) = self.swing else {
            return 0.0;
        };
        let share = (ms_since(now, last) / (gap.as_secs_f32() * 1000.0)).min(1.0);
        ((count - 1) % 4) as f32 + share
    }

    /// The dot's pop since the last beat, before the confidence.
    fn pop(&self, now: Instant) -> f32 {
        let (_, _, Some(last)) = self.swing else {
            return 1.0;
        };
        let peak = if self.intensity == Intensity::Lively {
            1.45
        } else {
            1.30
        };
        crate::figure::pop(ms_since(now, last), peak)
    }

    /// The cover's tilt in degrees before the availability ramp and the settle: -cos(pi x
    /// (beats + the share of the way to the next one)), times the mode's amplitude. It is at an
    /// extreme on every beat, the other side on the next, and level between them.
    fn sway(&self, now: Instant) -> f32 {
        let (count, gap, Some(last)) = self.swing else {
            return 0.0;
        };
        let share = (ms_since(now, last) / (gap.as_secs_f32() * 1000.0)).min(1.0);
        let swung = (count - 1) as f32 + share;
        -self.intensity.sway_deg() * (std::f32::consts::PI * swung).cos()
    }

    /// Nothing plays: the targets go to zero (the followers release), beats that have not begun
    /// are void.
    fn rest(&mut self, now: Instant) {
        self.pending.clear();
        self.beats.retain(|beat| beat.at <= now);
        self.onsets.clear();
        self.fired_onsets.clear();
        self.pulse.clear();
        self.onset_ring = None;
        self.onset_pop = None;
        self.kick = None;
        self.loud_to = 0.0;
        self.bins_to = [0.0; BANDS];
        self.light_to.1 = 0.0;
        self.last_beat_seen = None;
        self.last_level = None;
        self.tempo.clear();
        self.quiet.reset();
    }

    fn apply_due(&mut self, now: Instant) {
        self.pending.sort_by_key(|frame| frame.at);
        let due = self.pending.partition_point(|frame| frame.at <= now);
        for frame in self.pending.drain(..due) {
            match frame.data {
                Data::Loudness(level) => {
                    let x = f32::from(level) / 65535.0;
                    let dt = Self::frame_dt(&mut self.frame_at[0], frame.at);
                    self.loud_to = self.range.step(x, dt);
                    self.last_level = Some(x);
                    self.heard[0] = Some(frame.at);
                    if let Some(gates) = &mut self.gates {
                        gates.heard(Kind::Loudness, frame.at);
                    }
                }
                Data::Spectrum(bins) => {
                    self.heard[1] = Some(frame.at);
                    if let Some(gates) = &mut self.gates {
                        gates.heard(Kind::Spectrum, frame.at);
                    }
                    let mut raw = [0.0; BANDS];
                    for (i, to) in raw.iter_mut().enumerate() {
                        *to = bins
                            .get(i * bins.len() / BANDS)
                            .map_or(0.0, |&bin| f32::from(bin) / 65535.0);
                    }
                    let dt = Self::frame_dt(&mut self.frame_at[1], frame.at);
                    self.band_gains.step(&raw, dt);
                    self.bins_to = self.band_gains.apply(&raw).map(|v| v.min(1.0));
                }
                Data::FPeak { hz, amp } => {
                    self.heard[2] = Some(frame.at);
                    if let Some(gates) = &mut self.gates {
                        gates.heard(Kind::FPeak, frame.at);
                    }
                    if hz > 0 {
                        self.light_to.0 = log_position(hz);
                    }
                    self.light_to.1 = if hz > 0 {
                        f32::from(amp) / 65535.0
                    } else {
                        0.0
                    };
                }
                // The server's peaks are not used; the beats carry the hits. The daemon's own
                // onsets are used from a later layer.
                Data::Peak(_) | Data::Beat { .. } | Data::Onset { .. } | Data::Pulse { .. } => {}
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

    /// How long the frame due at `at` lasted: the time since the one before it, at most 0.2 s,
    /// and 0 for the first.
    fn frame_dt(last: &mut Option<Instant>, at: Instant) -> f32 {
        let dt = last.map_or(0.0, |was| {
            at.saturating_duration_since(was).as_secs_f32().min(0.2)
        });
        *last = Some(at);
        dt
    }

    /// The music is quiet (clearly below the stream's own range, or silent): beats dated now are
    /// not music.
    fn silent(&self) -> bool {
        self.quiet.is_quiet()
    }

    /// An onset that has come is a hit, unless it is more than 100 ms late, or the music is
    /// quiet. A strong low one also rings (never closer than the ring of a beat or an onset
    /// before), and kicks the glow.
    fn fire_onsets(&mut self, now: Instant) {
        self.onsets.sort_by_key(|o| o.0);
        let due = self.onsets.partition_point(|o| o.0 <= now);
        let silent = self.silent();
        let due: Vec<_> = self.onsets.drain(..due).collect();
        for (at, strength, band) in due {
            if silent || ms_since(now, at) > ONSET_LATE_MS {
                continue;
            }
            self.pulse.note(at);
            self.fired_onsets.push((at, strength));
            self.onset_pop = Some((at, strength));
            if band == Band::Low {
                self.kick = Some((at, strength));
                let last_ring = [self.ring.map(|r| r.0), self.onset_ring.map(|r| r.0)]
                    .into_iter()
                    .flatten()
                    .max();
                let apart =
                    last_ring.is_none_or(|since| at.saturating_duration_since(since) >= RING_APART);
                if strength >= RING_MIN_STRENGTH && apart {
                    self.onset_ring = Some((at, strength));
                }
            }
        }
        self.fired_onsets
            .retain(|&(at, _)| ms_since(now, at) < NOD_OVER_MS);
    }

    /// A beat that has come is a hit, unless the last one was under 250 ms ago, or unless the
    /// music is silent: a server may date beats into an outro or a fade, and the screen must not
    /// keep nodding after the last audible one. Without loudness in the stream there is nothing
    /// to judge by and every beat counts.
    fn fire_beats(&mut self, now: Instant) {
        if self.silent() {
            self.beats.retain(|beat| beat.fired || beat.at > now);
        }
        self.beats.sort_by_key(|beat| beat.at);
        for beat in self.beats.iter_mut().filter(|b| !b.fired && b.at <= now) {
            beat.fired = true;
            self.last_beat_seen = Some(beat.at);
            if let Some(gates) = &mut self.gates {
                gates.beat(beat.at);
            }
            let apart = self
                .ring
                .is_none_or(|(since, _)| beat.at.saturating_duration_since(since) >= RING_APART);
            if apart {
                if let Some(last) = self.swing.2 {
                    let gap = beat.at.saturating_duration_since(last);
                    if (RING_APART..=SWING_GAP_MAX).contains(&gap) {
                        self.swing.1 = gap;
                    }
                }
                self.swing = (self.swing.0 + 1, self.swing.1, Some(beat.at));
                self.ring = Some((beat.at, if beat.downbeat { 1.0 } else { 0.7 }));
            }
        }
    }
}

/// An onset that is more than this late when it falls due is dropped.
const ONSET_LATE_MS: f32 = 100.0;
/// A ring answers only a low-band onset this strong.
const RING_MIN_STRENGTH: f32 = 0.6;

/// The nod of an onset `ms` after its time: no dip (it is not predictable); it rises to 1 at
/// 35 ms and is gone in about 250 ms.
fn onset_nod_at(ms: f32) -> f32 {
    if ms <= 0.0 {
        0.0
    } else if ms < 35.0 {
        smooth(ms / 35.0)
    } else {
        (-(ms - 35.0) / 80.0).exp()
    }
}

/// What an onset effect gets of what a beat's would, for the setting's tween value `gain` (0 off,
/// 0.5 Subtle, 1 Lively): off 0, Subtle 0.5, Lively 0.7.
fn onset_setting(gain: f32) -> f32 {
    if gain <= 0.5 {
        gain
    } else {
        0.5 + 0.4 * (gain - 0.5)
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

    fn gate_near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn the_gate_is_shut_in_a_quiet_passage_and_open_in_a_loud_one() {
        assert_eq!(gate(0.0), 0.0);
        assert_eq!(gate(0.12), 0.0);
        assert!(gate_near(gate(0.335), 0.5));
        assert_eq!(gate(0.55), 1.0);
        assert_eq!(gate(2.0), 1.0);
    }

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

    #[test]
    fn the_setting_the_loudness_gate_and_the_mode_are_reported_for_the_stage() {
        let t0 = Instant::now();
        let run = |intensity| {
            let mut engine = held(Engine::new(intensity, t0));
            play(&mut engine, t0, (0, 4_000), true)
        };
        let (off, subtle, lively) = (
            run(Intensity::Off),
            run(Intensity::Subtle),
            run(Intensity::Lively),
        );
        assert_eq!((off.on, subtle.on, lively.on), (0.0, 1.0, 1.0));
        assert!(!off.lively && !subtle.lively && lively.lively);
        assert!(lively.gate > 0.9, "a loud passage opens the gate");
        let mut quiet = held(Engine::new(Intensity::Lively, t0));
        quiet.push(vec![frame(t0, 0, Data::Loudness(2_000))]);
        assert_eq!(quiet.step(at(t0, 3_000), true, false).gate, 0.0);
        // Switching the setting glides: part of the way, `on` is between 0 and 1.
        let mut engine = held(Engine::new(Intensity::Off, t0));
        engine.set_intensity(Intensity::Lively, at(t0, 0));
        let mid = engine.step(at(t0, 90), true, false).on;
        assert!(mid > 0.0 && mid < 1.0, "{mid}");
    }

    /// Tests feed one frame per value and expect it to stay, so they hold values for good.
    fn held(mut engine: Engine) -> Engine {
        engine.stale = Duration::from_secs(3600);
        engine
    }

    fn lively(t0: Instant) -> Engine {
        held(Engine::new(Intensity::Lively, t0))
    }

    /// Runs `engine` from `from_ms` to `to_ms` in 30 ms frames, feeding `loudness` (and, when
    /// `with_spectrum`, a spectrum) at each; returns the last reaction.
    fn play(
        engine: &mut Engine,
        t0: Instant,
        (from_ms, to_ms): (u64, u64),
        with_spectrum: bool,
    ) -> Reaction {
        let mut last = Reaction::REST;
        let mut ms = from_ms;
        while ms <= to_ms {
            let mut frames = vec![frame(t0, ms, Data::Loudness(50_000))];
            if with_spectrum {
                frames.push(frame(t0, ms, Data::Spectrum(vec![50_000; 16])));
            }
            engine.push(frames);
            last = engine.step(at(t0, ms), true, false);
            ms += 30;
        }
        last
    }

    /// Feeds `loud` (u16) and, when given, `bins` every 30 ms from `from_ms` to `to_ms`.
    fn feed(
        engine: &mut Engine,
        t0: Instant,
        (from_ms, to_ms): (u64, u64),
        loud: u16,
        bins: Option<&[u16]>,
    ) -> Reaction {
        let mut last = Reaction::REST;
        let mut ms = from_ms;
        while ms <= to_ms {
            let mut frames = vec![frame(t0, ms, Data::Loudness(loud))];
            if let Some(bins) = bins {
                frames.push(frame(t0, ms, Data::Spectrum(bins.to_vec())));
            }
            engine.push(frames);
            last = engine.step(at(t0, ms), true, false);
            ms += 30;
        }
        last
    }

    #[test]
    fn a_beat_is_moved_earlier_by_the_lead() {
        let t0 = Instant::now() + Duration::from_secs(10);
        assert_eq!(led(t0, 105), t0 - Duration::from_millis(105));
        assert_eq!(led(t0, 0), t0);
        // It does not run off the start of the clock.
        let now = Instant::now();
        assert!(led(now, u64::MAX / 4_000_000) <= now);
    }

    #[test]
    fn the_lead_ships_off_until_it_is_confirmed() {
        assert_eq!(BEAT_LEAD_MS, 0);
    }

    #[test]
    fn loudness_is_placed_in_the_streams_range() {
        let t0 = Instant::now();
        // The start range is 0.46 to 0.80: 0.63 sits in the middle, 0.46 at the bottom.
        let mut mid = lively(t0);
        let r = feed(&mut mid, t0, (0, 8_000), (0.63 * 65535.0) as u16, None);
        assert!(near(r.loudness, 0.5), "{}", r.loudness);
        let mut low = lively(t0);
        let r = feed(&mut low, t0, (0, 8_000), (0.46 * 65535.0) as u16, None);
        assert!(r.loudness < 0.05, "{}", r.loudness);
    }

    #[test]
    fn the_range_survives_a_track_change_and_goes_with_a_reconnect() {
        let t0 = Instant::now();
        let mut engine = lively(t0);
        // A loud stream for two minutes pulls the top of the range up.
        feed(&mut engine, t0, (0, 120_000), (0.95 * 65535.0) as u16, None);
        engine.clear(at(t0, 120_030));
        let r = feed(
            &mut engine,
            t0,
            (121_000, 129_000),
            (0.80 * 65535.0) as u16,
            None,
        );
        assert!(
            r.loudness < 0.9,
            "the range stayed: 0.80 is not the top any more: {}",
            r.loudness
        );
        engine.reset_calibration();
        let r = feed(
            &mut engine,
            t0,
            (130_000, 138_000),
            (0.80 * 65535.0) as u16,
            None,
        );
        assert!(r.loudness > 0.95, "back at the start range: {}", r.loudness);
    }

    #[test]
    fn a_quiet_passage_below_the_range_stops_the_beats_after_a_second() {
        let t0 = Instant::now();
        let mut engine = lively(t0);
        feed(&mut engine, t0, (0, 2_000), (0.63 * 65535.0) as u16, None);
        // 0.25 is under 0.46 - 0.25 * 0.34 = 0.375 (and stays under it while the range follows): the music has fallen away, with no zero frame.
        engine.push(vec![beat(t0, 2_600, false), beat(t0, 3_400, false)]);
        feed(
            &mut engine,
            t0,
            (2_010, 3_000),
            (0.25 * 65535.0) as u16,
            None,
        );
        let r = feed(
            &mut engine,
            t0,
            (3_010, 3_600),
            (0.25 * 65535.0) as u16,
            None,
        );
        assert!(
            r.ring < 0.1,
            "a beat dated into a fade makes no ring: {}",
            r.ring
        );
        assert!(r.nod.abs() < 0.05, "nor a nod: {}", r.nod);
    }

    #[test]
    fn beats_in_a_loud_passage_still_hit() {
        let t0 = Instant::now();
        let mut engine = lively(t0);
        feed(&mut engine, t0, (0, 2_000), (0.63 * 65535.0) as u16, None);
        engine.push(vec![beat(t0, 2_500, true)]);
        let mut peak = 0.0f32;
        let mut ms = 2_010;
        while ms <= 2_700 {
            engine.push(vec![frame(t0, ms, Data::Loudness((0.63 * 65535.0) as u16))]);
            peak = peak.max(engine.step(at(t0, ms), true, false).ring);
            ms += 30;
        }
        assert!(peak > 0.5, "{peak}");
    }

    #[test]
    fn a_bass_heavy_spectrum_is_brought_down_over_minutes() {
        let t0 = Instant::now();
        // A spectrum 1.3 x the 2.10 shape: after ten minutes the bass band reads about its target.
        let shape = |scale: f32| -> Vec<u16> {
            (0..BANDS)
                .map(|b| {
                    let target = match b {
                        0..=2 => 0.44,
                        3..=9 => 0.44 - (b as f32 - 2.0) / 8.0 * 0.22,
                        10..=12 => 0.22,
                        _ => 0.17,
                    };
                    (target * scale * 65535.0) as u16
                })
                .collect()
        };
        let mut engine = lively(t0);
        let r = feed(&mut engine, t0, (0, 2_000), 40_000, Some(&shape(1.3)));
        assert!(
            r.bands[0] > 0.5,
            "at first the bass reads as sent: {}",
            r.bands[0]
        );
        let r = feed(&mut engine, t0, (2_030, 600_000), 40_000, Some(&shape(1.3)));
        assert!((r.bands[0] - 0.44).abs() < 0.04, "{}", r.bands[0]);
    }

    #[test]
    fn on_a_first_play_loudness_comes_in_alone_and_the_rest_stays_at_rest() {
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0).with_availability(t0);
        let early = play(&mut engine, t0, (0, 900), false);
        assert_eq!(early.loudness, 0.0, "not there before a second");
        let later = play(&mut engine, t0, (930, 4_000), false);
        assert!(
            later.loudness > 0.3,
            "loudness drives the screen: {}",
            later.loudness
        );
        assert_eq!(later.bands, [0.0; BANDS], "no spectrum, no faked bands");
        assert!(
            later.glow > 0.0 && later.glow < later.loudness,
            "the glow follows loudness a little: {}",
            later.glow
        );
        assert_eq!(later.light_level, 0.0);
        assert_eq!(later.nod, 0.0, "no beats, no nod");
        assert_eq!(later.ring, 0.0);
    }

    #[test]
    fn the_spectrum_adds_the_bands_once_it_has_been_there_a_second() {
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0).with_availability(t0);
        let r = play(&mut engine, t0, (0, 5_000), true);
        assert!(r.bands.iter().all(|&b| b > 0.3), "{:?}", r.bands);
        assert!(r.glow > 0.3);
    }

    #[test]
    fn the_spectrum_effects_are_off_before_it_is_there_and_the_glow_is_the_real_one_after() {
        let t0 = Instant::now();
        let mut gated = Engine::new(Intensity::Lively, t0).with_availability(t0);
        let early = play(&mut gated, t0, (0, 900), true);
        assert_eq!((early.mids, early.treble), (0.0, 0.0));
        let late = play(&mut gated, t0, (930, 5_000), true);
        let mut plain = Engine::new(Intensity::Lively, t0);
        let reference = play(&mut plain, t0, (0, 5_000), true);
        assert!(
            near(late.glow, reference.glow),
            "{} vs {}",
            late.glow,
            reference.glow
        );
        assert!(late.mids > 0.0 && near(late.mids, reference.mids));
        assert!(late.treble > 0.0 && near(late.treble, reference.treble));
    }

    #[test]
    fn with_the_spectrum_there_the_glow_is_its_own_not_a_share_of_loudness() {
        let t0 = Instant::now();
        let run = |loudness: u16| {
            let mut engine = Engine::new(Intensity::Lively, t0).with_availability(t0);
            let mut last = Reaction::REST;
            for ms in (0..=5_000).step_by(30) {
                engine.push(vec![
                    frame(t0, ms, Data::Loudness(loudness)),
                    frame(t0, ms, Data::Spectrum(vec![9_000; 16])),
                ]);
                last = engine.step(at(t0, ms), true, false);
            }
            last
        };
        let (with, without) = (run(12_000), run(0));
        assert!(without.glow > 0.0 && without.glow < 0.9, "{}", without.glow);
        assert!(
            near(with.glow, without.glow),
            "{} vs {}",
            with.glow,
            without.glow
        );
    }

    #[test]
    fn beats_arriving_mid_song_start_on_the_next_beat_and_the_nod_builds_over_four() {
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0).with_availability(t0);
        play(&mut engine, t0, (0, 4_000), false);
        // Beats every 500 ms from 4.0 s; the schedule is announced ahead like the server does.
        let beats: Vec<Frame> = (0..9).map(|k| beat(t0, 4_000 + 500 * k, false)).collect();
        engine.push(beats);
        // The nod's peak sits 35 ms after each beat.
        let mut peaks = Vec::new();
        let mut rings = Vec::new();
        for k in 0..9u64 {
            let r = engine.step(at(t0, 4_000 + 500 * k + 35), true, false);
            peaks.push(r.nod);
            rings.push(r.ring_peak);
        }
        // The ring's strength builds with the nod: 0.7 of a plain beat times the ramp.
        assert!(rings[3] < 0.01, "an entering beat: {}", rings[3]);
        assert!(
            rings[4] > 0.05 && rings[4] < 0.3,
            "the first counted beat: {}",
            rings[4]
        );
        assert!(rings[8] > rings[4] && rings[8] <= 0.7 + 1e-4);
        for (k, nod) in peaks.iter().take(4).enumerate() {
            assert!(nod.abs() < 0.01, "beat {k} (entering) shows nothing: {nod}");
        }
        assert!(
            peaks[4] > 0.15 && peaks[4] < 0.35,
            "first counted beat: {}",
            peaks[4]
        );
        assert!(peaks[8] > 0.9, "after four counted beats: {}", peaks[8]);
        assert!(peaks[5] > peaks[4] && peaks[6] > peaks[5]);
    }

    /// The status figure's phase and pop at each of `times_ms` (beats every 500 ms from 4.0 s).
    fn conduct_at(intensity: Intensity, times_ms: &[u64]) -> Vec<(f32, f32)> {
        let t0 = Instant::now();
        let mut engine = Engine::new(intensity, t0).with_availability(t0);
        play(&mut engine, t0, (0, 4_000), false);
        engine.push((0..40).map(|k| beat(t0, 4_000 + 500 * k, false)).collect());
        let mut ms = 4_000;
        let mut out = Vec::new();
        for &want in times_ms {
            let mut seen = (0.0, 1.0);
            while ms <= want {
                let r = engine.step(at(t0, ms), true, false);
                seen = (r.conduct, r.pop);
                ms += 5;
            }
            out.push(seen);
        }
        out
    }

    #[test]
    fn the_status_figure_walks_one_segment_per_beat_and_wraps_after_four() {
        // Beat k sits at 4.0 s + 500 k ms and is the (k + 1)th count: the 8th count (7.5 s) is on
        // segment 3, the 9th (8.0 s) wraps to segment 0.
        let c = conduct_at(
            Intensity::Lively,
            &[7_500, 7_750, 8_000, 8_250, 8_500, 9_000],
        );
        let phases: Vec<f32> = c.iter().map(|c| c.0).collect();
        for (got, want) in phases.iter().zip([3.0, 3.5, 4.0, 0.5, 1.0, 2.0]) {
            // 4.0 and 0.0 are the same point: compare around the wrap.
            let apart = (got - want).rem_euclid(4.0);
            assert!(!(0.05..=3.95).contains(&apart), "{phases:?}");
        }
    }

    #[test]
    fn the_status_figure_dot_pops_on_each_beat_more_in_lively_than_subtle() {
        let lively = conduct_at(Intensity::Lively, &[8_035, 8_400]);
        let subtle = conduct_at(Intensity::Subtle, &[8_035]);
        assert!(
            (lively[0].1 - 1.45).abs() < 0.03,
            "peak after 35 ms: {lively:?}"
        );
        assert!(
            lively[1].1 < 1.15,
            "decayed before the next beat: {lively:?}"
        );
        assert!((subtle[0].1 - 1.30).abs() < 0.03, "{subtle:?}");
    }

    #[test]
    fn the_status_figure_waits_for_a_missing_beat_then_glides_back_to_beat_one() {
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0).with_availability(t0);
        play(&mut engine, t0, (0, 4_000), false);
        // 12 beats, 4.0 s to 9.5 s: the 12th count is on segment 3.
        engine.push((0..12).map(|k| beat(t0, 4_000 + 500 * k, false)).collect());
        let mut seen = Vec::new();
        for ms in (4_000..=16_000).step_by(5) {
            let r = engine.step(at(t0, ms), true, false);
            seen.push((ms, r.conduct, r.pop));
        }
        let at_ms = |want: u64| seen.iter().find(|s| s.0 == want).copied().unwrap();
        let (_, waiting, _) = at_ms(10_300);
        assert!(
            (waiting - 4.0).abs() < 0.15 && waiting <= 4.0 + 1e-4,
            "it waits at the next beat point, never past it: {waiting}"
        );
        let (_, gone, pop) = at_ms(16_000);
        assert!(gone < 0.2 * waiting, "glided back to beat 1: {gone}");
        assert!((pop - 1.0).abs() < 0.01, "no pop without beats: {pop}");
    }

    #[test]
    fn the_status_figure_rests_on_beat_one_without_beats_and_with_intensity_off() {
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0).with_availability(t0);
        play(&mut engine, t0, (0, 4_000), false);
        let r = engine.step(at(t0, 4_010), true, false);
        assert_eq!((r.conduct, r.pop), (0.0, 1.0), "no beats yet");
        let off = conduct_at(Intensity::Off, &[8_035]);
        assert_eq!(off[0], (0.0, 1.0), "off: no conducting");
    }

    /// Beats every 500 ms from 4.0 s on a lively engine that has been playing; the sway at each
    /// of `times_ms`.
    fn sway_at(intensity: Intensity, times_ms: &[u64]) -> Vec<f32> {
        let t0 = Instant::now();
        let mut engine = Engine::new(intensity, t0).with_availability(t0);
        play(&mut engine, t0, (0, 4_000), false);
        engine.push((0..40).map(|k| beat(t0, 4_000 + 500 * k, false)).collect());
        let mut ms = 4_000;
        let mut out = Vec::new();
        for &want in times_ms {
            let mut sway = 0.0;
            while ms <= want {
                sway = engine.step(at(t0, ms), true, false).sway;
                ms += 5;
            }
            out.push(sway);
        }
        out
    }

    /// A locked 500 ms pulse (beats on 4.0 s + k x 0.5 s) announced every 250 ms from 4.0 s on an
    /// engine that has been playing and gets no beats from the server; the sway at `times_ms`.
    fn pulse_sway_at(intensity: Intensity, locked: bool, times_ms: &[u64]) -> Vec<f32> {
        let t0 = Instant::now();
        let mut engine = Engine::new(intensity, t0).with_availability(t0);
        play(&mut engine, t0, (0, 4_000), false);
        let mut out = Vec::new();
        let mut ms = 4_000;
        for &want in times_ms {
            let mut sway = 0.0;
            while ms <= want {
                if ms % 250 == 0 {
                    let beat = at(t0, 4_000 + (ms - 4_000).div_ceil(500) * 500 + 500);
                    engine.push(vec![frame(
                        t0,
                        ms,
                        Data::Pulse {
                            beat,
                            period_ms: 500,
                            confidence: 0.9,
                            locked,
                        },
                    )]);
                }
                sway = engine.step(at(t0, ms), true, false).sway;
                ms += 5;
            }
            out.push(sway);
        }
        out
    }

    /// The reactions of an engine that gets the locked pulse of `pulse_sway_at` and no beats, at
    /// `times_ms`.
    fn pulse_reactions(times_ms: &[u64]) -> Vec<Reaction> {
        pulse_reactions_at(Intensity::Lively, times_ms)
    }

    fn pulse_reactions_at(intensity: Intensity, times_ms: &[u64]) -> Vec<Reaction> {
        let t0 = Instant::now();
        let mut engine = Engine::new(intensity, t0).with_availability(t0);
        play(&mut engine, t0, (0, 4_000), false);
        let mut out = Vec::new();
        let mut ms = 4_000;
        for &want in times_ms {
            let mut reaction = None;
            while ms <= want {
                if ms % 250 == 0 {
                    let beat = at(t0, 4_000 + (ms - 4_000).div_ceil(500) * 500 + 500);
                    engine.push(vec![frame(
                        t0,
                        ms,
                        Data::Pulse {
                            beat,
                            period_ms: 500,
                            confidence: 0.9,
                            locked: true,
                        },
                    )]);
                }
                reaction = Some(engine.step(at(t0, ms), true, false));
                ms += 5;
            }
            out.push(reaction.unwrap());
        }
        out
    }

    #[test]
    fn a_locked_pulse_also_rings_the_halo_walks_the_dot_and_pops_it_on_each_beat() {
        // Beats of the pulse at 8.0 s, 8.5 s, 9.0 s ...: just after one the ring is young and the
        // dot pops, in the middle between two it has gone on.
        let r = pulse_reactions(&[8_020, 8_250, 8_520, 9_020]);
        assert!(
            r[0].ring_peak > 0.4 && r[0].ring_ms < 60.0,
            "{:?}",
            (r[0].ring_peak, r[0].ring_ms)
        );
        assert!(
            r[2].ring_ms < 60.0,
            "a new ring on the next beat: {}",
            r[2].ring_ms
        );
        assert!(
            r[0].pop > 1.1 && r[1].pop < r[0].pop,
            "{} {}",
            r[0].pop,
            r[1].pop
        );
        // The dot walks on within a beat (and a segment per beat; the path wraps after four).
        assert!(
            r[1].conduct > r[0].conduct,
            "{} {}",
            r[0].conduct,
            r[1].conduct
        );
    }

    #[test]
    fn the_dot_and_the_tilt_glide_to_a_target_that_jumps_and_never_overshoot_it() {
        // A target two segments away is approached by at most a frame's share of the speed, the
        // short way round the loop (3.5 to 0.5 is one segment forward, not three back).
        let step = glide_walk(2.0, 0.0, 1.0 / 60.0);
        assert!((1.79..2.0).contains(&step), "{step}");
        let wrap = glide_walk(3.9, 0.1, 1.0 / 60.0);
        assert!(
            !(0.1..=3.9).contains(&wrap),
            "forward across the wrap: {wrap}"
        );
        let mut walk = 2.0;
        for _ in 0..30 {
            walk = glide_walk(walk, 0.0, 1.0 / 60.0);
        }
        assert!(
            walk.abs() < 1e-4 || (4.0 - walk).abs() < 1e-4,
            "arrives: {walk}"
        );
        let tilt = glide_tilt(0.0, 1.5, 1.0 / 60.0);
        assert!((tilt - TILT_SPEED / 60.0).abs() < 1e-5, "{tilt}");
        // Each direction has its own bound: forward on the loop, and the tilt back down.
        let forward = glide_walk(0.0, 1.5, 1.0 / 60.0);
        assert!((forward - WALK_SPEED / 60.0).abs() < 1e-5, "{forward}");
        let backward = glide_walk(1.5, 0.0, 1.0 / 60.0);
        assert!(
            (backward - (1.5 - WALK_SPEED / 60.0)).abs() < 1e-5,
            "{backward}"
        );
        let down = glide_tilt(0.0, -1.5, 1.0 / 60.0);
        assert!((down + TILT_SPEED / 60.0).abs() < 1e-5, "{down}");
        // Backwards across the wrap of the loop: 0.1 to 3.5 is 0.6 back, one step of it.
        let across = glide_walk(0.1, 3.5, 1.0 / 60.0);
        assert!(
            (across - (4.0 + 0.1 - WALK_SPEED / 60.0)).abs() < 1e-5,
            "{across}"
        );
        assert_eq!(
            glide_tilt(1.4, 1.5, 1.0),
            1.5,
            "a long gap lands on the target"
        );
    }

    #[test]
    fn the_crossfade_of_the_dots_walk_goes_the_short_way_round_the_loop() {
        // Half way between 3.9 and 0.1 on the four-segment loop is 0.0, not 2.0.
        let mid = blend_walk(3.9, 0.1, 0.5);
        assert!(!(0.05..=3.95).contains(&mid), "{mid}");
        // The ends are the ends, and a walk that wraps never steps by more than its own step.
        assert_eq!(blend_walk(1.25, 2.5, 0.0), 1.25);
        assert!((blend_walk(1.25, 2.5, 1.0) - 2.5).abs() < 1e-5);
        let mut last = blend_walk(0.0, 3.0, 0.5);
        for k in 1..=40 {
            let walk = (3.0 + k as f32 * 0.05).rem_euclid(4.0);
            let now = blend_walk(0.0, walk, 0.5);
            let step = (now - last).abs().min(4.0 - (now - last).abs());
            assert!(step < 0.1, "{k}: stepped {step}");
            last = now;
        }
    }

    #[test]
    fn a_weak_pulse_ring_does_not_cut_a_stronger_servers_ring_short() {
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0);
        engine.ring = Some((t0 - Duration::from_millis(300), 0.9));
        engine.last = t0;
        // The pulse's beat came 100 ms ago with a gain of 0.1: younger, but far weaker.
        let (ms, peak) = engine.last_ring(1.0, 0.0, Some((0.0, 100.0, 0.1)));
        assert!(
            (ms - 300.0).abs() < 1.0 && (peak - 0.9).abs() < 1e-3,
            "{ms} {peak}"
        );
        // Without a server ring the pulse's is shown.
        engine.ring = None;
        let (ms, peak) = engine.last_ring(1.0, 0.0, Some((0.0, 100.0, 0.1)));
        assert!(
            (ms - 100.0).abs() < 1.0 && (peak - 0.07).abs() < 1e-3,
            "{ms} {peak}"
        );
    }

    #[test]
    fn a_locked_pulse_rocks_the_cover_without_the_servers_beats_and_an_unlocked_one_does_not() {
        let locked = pulse_sway_at(Intensity::Lively, true, &[8_000, 8_250, 8_500]);
        // Twice per beat pair: an extreme on a beat, the other side on the next, level between.
        assert!(
            locked[0].abs() > 0.5 && locked[0].abs() < 0.76,
            "{locked:?}"
        );
        assert!(locked[1].abs() < 0.15, "{locked:?}");
        assert!(locked[0] * locked[2] < 0.0, "{locked:?}");
        let unlocked = pulse_sway_at(Intensity::Lively, false, &[8_000, 8_250, 8_500]);
        assert!(unlocked.iter().all(|s| s.abs() < 0.01), "{unlocked:?}");
        let off = pulse_sway_at(Intensity::Off, true, &[8_000]);
        assert_eq!(off, vec![0.0]);
    }

    #[test]
    fn the_cover_rocks_from_one_side_to_the_other_between_beats_once_the_beats_are_there() {
        // The ramp reaches 1.0 on the 8th beat (at 7.5 s). From then on every beat is an
        // extreme and the middle between two beats is level.
        let s = sway_at(Intensity::Lively, &[8_000, 8_250, 8_500, 8_750, 9_000]);
        assert!(
            (s[0].abs() - 0.75).abs() < 0.02,
            "an extreme on the beat: {}",
            s[0]
        );
        assert!(s[1].abs() < 0.04, "level midway: {}", s[1]);
        assert!(s[0] * s[2] < 0.0, "the next beat is the other side: {s:?}");
        assert!((s[2].abs() - 0.75).abs() < 0.02);
        assert!(
            s[2] * s[4] < 0.0 && s[0] * s[4] > 0.0,
            "and back again: {s:?}"
        );
    }

    #[test]
    fn the_sway_has_a_fixed_side_per_beat_and_the_share_moves_it_toward_the_next_one() {
        // Beats every 500 ms from 4.0 s; at 8.0 s the ninth is counted (8 beats since the first), the
        // ramp is full. The side is part of the look: the cover leans left on this beat.
        let s = sway_at(Intensity::Lively, &[8_000, 8_125, 8_500, 8_625]);
        let near = |got: f32, want: f32| (got - want).abs() < 0.01;
        assert!(near(s[0], -0.75), "on the beat: {s:?}");
        // A quarter of the way to the next beat: 0.75 cos(pi / 4), still on the same side.
        assert!(near(s[1], -0.530_33), "a quarter on: {s:?}");
        assert!(near(s[2], 0.75), "the next beat, the other side: {s:?}");
        assert!(near(s[3], 0.530_33), "{s:?}");
    }

    #[test]
    fn the_sway_is_half_as_wide_in_subtle_and_none_when_off() {
        let lively = sway_at(Intensity::Lively, &[8_000])[0].abs();
        let subtle = sway_at(Intensity::Subtle, &[8_000])[0].abs();
        let off = sway_at(Intensity::Off, &[8_000])[0];
        assert!((subtle - 0.35).abs() < 0.02, "{subtle}");
        assert!((lively - 0.75).abs() < 0.02, "{lively}");
        assert_eq!(off, 0.0);
    }

    #[test]
    fn there_is_no_sway_before_the_beats_have_come_in_and_it_builds_over_four_beats() {
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0).with_availability(t0);
        play(&mut engine, t0, (0, 4_000), false);
        assert_eq!(
            engine.step(at(t0, 4_010), true, false).sway,
            0.0,
            "no beats: no sway"
        );
        let s = sway_at(Intensity::Lively, &[5_500, 6_040, 6_540]);
        // The 4th beat (5.5 s) is the one that enters: nothing yet; the 5th and on build 0.25 up.
        assert!(s[0].abs() < 0.02, "{s:?}");
        assert!(s[1].abs() > 0.1 && s[1].abs() < 0.25, "{s:?}");
        assert!(s[2].abs() > s[1].abs(), "{s:?}");
    }

    #[test]
    fn a_clear_lets_the_sway_go_softly_and_the_settle_takes_it_to_zero() {
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0).with_availability(t0);
        play(&mut engine, t0, (0, 4_000), false);
        engine.push((0..40).map(|k| beat(t0, 4_000 + 500 * k, false)).collect());
        let mut ms = 4_000;
        while ms < 7_000 {
            engine.step(at(t0, ms), true, false);
            ms += 5;
        }
        let before = engine.step(at(t0, 7_000), true, false).sway;
        engine.clear(at(t0, 7_000));
        let after = engine.step(at(t0, 7_016), true, false).sway;
        assert!(
            after.abs() > 0.6 * before.abs(),
            "no snap: {after} of {before}"
        );
        // A panel in front (moving = true) settles the cover.
        let mut moving = 0.0;
        for k in 0..200 {
            moving = engine.step(at(t0, 7_016 + 10 * k), true, true).sway;
        }
        assert!(moving.abs() < 0.02, "{moving}");
    }

    #[test]
    fn a_clear_in_the_middle_of_a_pop_lets_the_nod_go_softly() {
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0).with_availability(t0);
        play(&mut engine, t0, (0, 4_000), false);
        let beats: Vec<Frame> = (0..12).map(|k| beat(t0, 4_000 + 500 * k, false)).collect();
        engine.push(beats);
        // Walk to the 35 ms after the tenth beat: a full pop.
        let mut ms = 4_000;
        let mut pop = 0.0;
        while ms <= 4_000 + 500 * 9 + 35 {
            pop = engine.step(at(t0, ms), true, false).nod;
            ms += 5;
        }
        assert!(pop > 0.9, "{pop}");
        engine.clear(at(t0, ms));
        let after = engine.step(at(t0, ms + 16), true, false).nod;
        assert!(after > 0.6 * pop, "the nod does not snap: {after} of {pop}");
    }

    #[test]
    fn a_clear_lets_the_effects_go_softly() {
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0).with_availability(t0);
        let before = play(&mut engine, t0, (0, 5_000), true);
        engine.clear(at(t0, 5_000));
        let soon = engine.step(at(t0, 5_100), true, false);
        assert!(soon.bands[0] > 0.5 * before.bands[0], "no jump");
        let later = engine.step(at(t0, 8_000), true, false);
        assert!(later.bands[0] < 0.1 && later.loudness < 0.1);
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
    fn beats_dated_into_silence_after_the_music_do_not_move_the_screen() {
        let t0 = Instant::now();
        let mut engine = lively(t0);
        engine.push(vec![
            frame(t0, 0, Data::Loudness(30_000)),
            frame(t0, 1_000, Data::Loudness(500)),
            beat(t0, 400, true),
            // The music has fallen silent: the tracker still dated two beats.
            beat(t0, 2_400, false),
            beat(t0, 2_900, false),
        ]);
        assert!(
            engine.step(at(t0, 430), true, false).ring > 0.5,
            "audible beat"
        );
        // The quiet state needs a second to settle (from 1_000 on) and a step counts 100 ms at most;
        // the two beats come after it.
        for ms in [
            1_300, 1_400, 1_500, 1_600, 1_700, 1_800, 1_900, 2_000, 2_100, 2_200, 2_300, 2_430,
            2_490, 2_560, 2_930, 2_990, 3_100,
        ] {
            let r = engine.step(at(t0, ms), true, false);
            assert!(r.ring < 0.1, "{ms}: ring {}", r.ring);
            assert!(r.nod.abs() < 0.05, "{ms}: nod {}", r.nod);
            // One counted beat: the figure may walk to the end of its first segment, no further.
            assert!(r.conduct <= 1.001, "{ms}: figure stepped {}", r.conduct);
        }
    }

    #[test]
    fn beats_still_fire_when_no_loudness_is_streamed() {
        let t0 = Instant::now();
        let mut engine = lively(t0);
        engine.push(vec![beat(t0, 400, true), beat(t0, 900, false)]);
        assert!(engine.step(at(t0, 930), true, false).ring > 0.5);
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
        let later = engine.step(at(t0, 430), true, false);
        assert!(
            near(later.ring, 0.7 * fade(30.0)),
            "100 ms after was too close, 300 ms was not: {}",
            later.ring
        );
        assert!(near(later.ring_ms, 30.0), "its age: {}", later.ring_ms);
        assert!(
            near(later.ring_peak, 0.7),
            "its strength: {}",
            later.ring_peak
        );
        assert_eq!(
            Engine::new(Intensity::Lively, t0)
                .step(at(t0, 10), true, false)
                .ring_peak,
            0.0,
            "no ring before a beat"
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

    fn onset(t0: Instant, ms: u64, strength: f32, band: Band) -> Frame {
        frame(t0, ms, Data::Onset { strength, band })
    }

    /// A regular train of onsets every 400 ms from 4.0 s (30 of them), announced ahead; steps the
    /// engine through them and returns each step's reaction with its time in ms.
    fn onset_run(
        intensity: Intensity,
        strength: f32,
        band: Band,
    ) -> (Engine, Instant, Vec<(u64, Reaction)>) {
        let t0 = Instant::now();
        let mut engine = Engine::new(intensity, t0).with_availability(t0);
        play(&mut engine, t0, (0, 4_000), false);
        engine.push(
            (0..30)
                .map(|k| onset(t0, 4_000 + 400 * k, strength, band))
                .collect(),
        );
        let mut out = Vec::new();
        let mut ms = 4_010;
        while ms <= 4_000 + 400 * 30 {
            engine.push(vec![frame(t0, ms, Data::Loudness(50_000))]);
            out.push((ms, engine.step(at(t0, ms), true, false)));
            ms += 10;
        }
        (engine, t0, out)
    }

    #[test]
    fn onsets_pop_the_nod_without_a_dip_once_they_look_like_a_pulse() {
        let (_, _, run) = onset_run(Intensity::Lively, 0.8, Band::Low);
        assert!(
            run.iter().all(|(_, r)| r.nod >= -1e-4),
            "an onset has no dip"
        );
        // Ten seconds in, at 35 ms after an onset the nod is up.
        let late = run
            .iter()
            .find(|(ms, _)| *ms == 4_000 + 400 * 20 + 40)
            .unwrap()
            .1;
        assert!(late.nod > 0.3, "{}", late.nod);
        // Between two onsets it has gone again.
        let between = run
            .iter()
            .find(|(ms, _)| *ms == 4_000 + 400 * 20 + 330)
            .unwrap()
            .1;
        assert!(between.nod < 0.05, "{}", between.nod);
    }

    #[test]
    fn onsets_do_not_sway_the_cover_or_walk_the_figure_but_pop_its_dot_in_place() {
        let (_, _, run) = onset_run(Intensity::Lively, 0.8, Band::Low);
        assert!(run.iter().all(|(_, r)| r.sway == 0.0 && r.conduct == 0.0));
        let late = run
            .iter()
            .find(|(ms, _)| *ms == 4_000 + 400 * 20 + 40)
            .unwrap()
            .1;
        assert!(late.pop > 1.05 && late.pop <= 1.25 + 1e-4, "{}", late.pop);
    }

    #[test]
    fn only_a_strong_low_onset_rings() {
        let strong_low = onset_run(Intensity::Lively, 0.8, Band::Low).2;
        assert!(strong_low.iter().any(|(_, r)| r.ring_peak > 0.3));
        let weak_low = onset_run(Intensity::Lively, 0.5, Band::Low).2;
        assert!(
            weak_low.iter().all(|(_, r)| r.ring_peak == 0.0),
            "0.6 is the bar"
        );
        for band in [Band::Mid, Band::High] {
            let run = onset_run(Intensity::Lively, 0.9, band).2;
            assert!(run.iter().all(|(_, r)| r.ring_peak == 0.0), "{band:?}");
        }
    }

    #[test]
    fn onsets_under_0_3_and_the_off_setting_do_nothing() {
        let weak = onset_run(Intensity::Lively, 0.25, Band::Low).2;
        assert!(weak.iter().all(|(_, r)| r.nod == 0.0 && r.pop == 1.0));
        let off = onset_run(Intensity::Off, 0.9, Band::Low).2;
        // The ring is drawn times `on`, which is 0 when off, like a beat's.
        assert!(off
            .iter()
            .all(|(_, r)| r.nod == 0.0 && r.on == 0.0 && r.pop == 1.0));
    }

    #[test]
    fn an_onset_more_than_100_ms_late_is_dropped() {
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0).with_availability(t0);
        play(&mut engine, t0, (0, 4_000), false);
        // Dated 4.0 s, first seen at 4.2 s: too late to be a hit.
        engine.push(vec![onset(t0, 4_000, 0.9, Band::Low)]);
        engine.push(vec![frame(t0, 4_200, Data::Loudness(50_000))]);
        let r = engine.step(at(t0, 4_200), true, false);
        assert_eq!((r.nod, r.ring_peak), (0.0, 0.0));
    }

    #[test]
    fn the_beats_win_completely_and_onsets_add_nothing_beside_them() {
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0).with_availability(t0);
        play(&mut engine, t0, (0, 4_000), false);
        // Twelve beats every 500 ms bring the beat gate fully in.
        engine.push((0..12).map(|k| beat(t0, 4_000 + 500 * k, false)).collect());
        let mut ms = 4_010;
        while ms < 9_800 {
            engine.push(vec![frame(t0, ms, Data::Loudness(50_000))]);
            engine.step(at(t0, ms), true, false);
            ms += 10;
        }
        // An onset between two beats, at 9.75 s... the beats are still going: nothing from it.
        engine.push(vec![onset(t0, 9_820, 1.0, Band::Low)]);
        let mut worst = 0.0f32;
        while ms < 9_900 {
            engine.push(vec![frame(t0, ms, Data::Loudness(50_000))]);
            let r = engine.step(at(t0, ms), true, false);
            worst = worst.max(r.nod);
            ms += 10;
        }
        assert!(worst < 0.1, "the beats own the screen: {worst}");
    }

    #[test]
    fn an_onset_ring_never_hides_the_ring_of_a_beat() {
        // Beats every 500 ms fully in, and a strong low onset 300 ms after each one (a kick).
        let run = |with_onsets: bool| {
            let t0 = Instant::now();
            let mut engine = Engine::new(Intensity::Lively, t0).with_availability(t0);
            play(&mut engine, t0, (0, 4_000), false);
            engine.push((0..30).map(|k| beat(t0, 4_000 + 500 * k, false)).collect());
            if with_onsets {
                engine.push(
                    (0..30)
                        .map(|k| onset(t0, 4_300 + 500 * k, 0.9, Band::Low))
                        .collect(),
                );
            }
            let mut peaks = Vec::new();
            let mut ms = 4_010;
            while ms < 12_000 {
                engine.push(vec![frame(t0, ms, Data::Loudness(50_000))]);
                let r = engine.step(at(t0, ms), true, false);
                if ms >= 9_000 {
                    peaks.push((r.ring_ms, r.ring_peak));
                }
                ms += 10;
            }
            peaks
        };
        assert_eq!(run(true), run(false), "the beats own the ring");
    }

    #[test]
    fn an_onsets_nod_rises_in_35_ms_and_is_gone_in_a_quarter_second() {
        assert_eq!(onset_nod_at(-10.0), 0.0);
        assert_eq!(onset_nod_at(0.0), 0.0);
        assert!(
            (onset_nod_at(17.5) - 0.5).abs() < 1e-5,
            "{}",
            onset_nod_at(17.5)
        );
        assert!((onset_nod_at(8.75) - 0.15625).abs() < 1e-5);
        assert!((onset_nod_at(35.0) - 1.0).abs() < 1e-5);
        assert!((onset_nod_at(115.0) - (-1.0f32).exp()).abs() < 1e-5);
        assert!(onset_nod_at(300.0) < 0.05);
    }

    #[test]
    fn the_settings_share_of_an_onset_effect_is_0_then_half_then_seven_tenths() {
        assert_eq!(onset_setting(0.0), 0.0);
        assert!((onset_setting(0.25) - 0.25).abs() < 1e-6);
        assert!((onset_setting(0.5) - 0.5).abs() < 1e-6);
        assert!((onset_setting(0.75) - 0.6).abs() < 1e-6);
        assert!((onset_setting(1.0) - 0.7).abs() < 1e-6);
    }

    #[test]
    fn the_dots_pop_reaches_1_15_and_in_lively_1_25_times_the_strength() {
        let t0 = Instant::now();
        let pop = |intensity, strength| {
            let mut engine = Engine::new(intensity, t0);
            engine.onset_pop = Some((t0, strength));
            engine.onset_pop(at(t0, 35))
        };
        assert!((pop(Intensity::Subtle, 1.0) - 1.15).abs() < 1e-4);
        assert!((pop(Intensity::Lively, 1.0) - 1.25).abs() < 1e-4);
        assert!((pop(Intensity::Lively, 0.5) - 1.125).abs() < 1e-4);
        assert_eq!(Engine::new(Intensity::Lively, t0).onset_pop(t0), 1.0);
    }

    #[test]
    fn the_newest_ring_wins_and_an_onsets_is_scaled_by_its_gain() {
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0);
        engine.last = at(t0, 1_000);
        assert_eq!(engine.last_ring(1.0, 1.0, None), (0.0, 0.0), "none at all");
        engine.onset_ring = Some((at(t0, 400), 0.8));
        let (ms, peak) = engine.last_ring(0.0, 0.5, None);
        assert!(
            (ms - 600.0).abs() < 1e-2 && (peak - 0.4).abs() < 1e-5,
            "{ms} {peak}"
        );
        // Where the beats count for more, the onset's ring is not drawn.
        engine.ring = Some((at(t0, 100), 1.0));
        let (ms, peak) = engine.last_ring(1.0, 0.5, None);
        assert!(
            (ms - 900.0).abs() < 1e-2 && (peak - 1.0).abs() < 1e-5,
            "{ms} {peak}"
        );
        // Both count: the newer is shown, a beat's at its ramp, an onset's at its gain.
        let (ms, peak) = engine.last_ring(0.2, 0.5, None);
        assert!(
            (ms - 600.0).abs() < 1e-2 && (peak - 0.4).abs() < 1e-5,
            "{ms} {peak}"
        );
        engine.ring = Some((at(t0, 700), 1.0));
        let (ms, peak) = engine.last_ring(0.2, 0.5, None);
        assert!(
            (ms - 300.0).abs() < 1e-2 && (peak - 0.2).abs() < 1e-5,
            "{ms} {peak}"
        );
        // At the same moment the beat's ring is the one that stays.
        engine.ring = Some((at(t0, 400), 1.0));
        let (_, peak) = engine.last_ring(0.2, 0.5, None);
        assert!((peak - 0.2).abs() < 1e-5, "{peak}");
    }

    /// A low onset 100 ms before `now` on an engine that heard `with` already.
    fn fire_one(engine: &mut Engine, t0: Instant, ms: u64, strength: f32, band: Band) {
        engine.push(vec![onset(t0, ms, strength, band)]);
        engine.fire_onsets(at(t0, ms + 10));
    }

    #[test]
    fn an_onset_is_dropped_when_late_or_in_silence_and_a_ring_keeps_its_distance() {
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0);
        // 150 ms late: dropped.
        engine.push(vec![onset(t0, 1_000, 0.9, Band::Low)]);
        engine.fire_onsets(at(t0, 1_150));
        assert!(engine.fired_onsets.is_empty() && engine.onset_ring.is_none());
        // On time: fired and ringing.
        fire_one(&mut engine, t0, 2_000, 0.9, Band::Low);
        assert_eq!(engine.fired_onsets.len(), 1);
        assert_eq!(engine.onset_ring.map(|r| r.0), Some(at(t0, 2_000)));
        // 100 ms later: fired, but no new ring.
        fire_one(&mut engine, t0, 2_100, 0.9, Band::Low);
        assert_eq!(engine.fired_onsets.len(), 2);
        assert_eq!(engine.onset_ring.map(|r| r.0), Some(at(t0, 2_000)));
        // 400 ms after the first: a new ring.
        fire_one(&mut engine, t0, 2_400, 0.9, Band::Low);
        assert_eq!(engine.onset_ring.map(|r| r.0), Some(at(t0, 2_400)));
        // A beat's ring keeps the onset's away too.
        engine.ring = Some((at(t0, 2_500), 1.0));
        fire_one(&mut engine, t0, 2_600, 0.9, Band::Low);
        assert_eq!(engine.onset_ring.map(|r| r.0), Some(at(t0, 2_400)));
        // In silence nothing fires, however fresh.
        let mut quiet = Engine::new(Intensity::Lively, t0);
        quiet.quiet.step(0.0, (0.5, 0.75), 2.0);
        assert!(quiet.silent());
        fire_one(&mut quiet, t0, 3_000, 0.9, Band::Low);
        assert!(quiet.fired_onsets.is_empty() && quiet.onset_ring.is_none());
    }

    #[test]
    fn the_nod_and_the_ring_of_an_onset_follow_its_strength_and_the_setting() {
        let peak = |intensity, strength| {
            let run = onset_run(intensity, strength, Band::Low).2;
            let late: Vec<_> = run.iter().filter(|(ms, _)| *ms > 10_000).collect();
            (
                late.iter().fold(0.0f32, |m, (_, r)| m.max(r.nod)),
                late.iter().fold(0.0f32, |m, (_, r)| m.max(r.ring_peak)),
            )
        };
        let (nod_full, ring_full) = peak(Intensity::Lively, 1.0);
        let (nod_half, _) = peak(Intensity::Lively, 0.5);
        let (nod_subtle, ring_subtle) = peak(Intensity::Subtle, 1.0);
        assert!((nod_full - 0.7).abs() < 0.05, "{nod_full}");
        assert!((nod_half - 0.35).abs() < 0.04, "{nod_half}");
        assert!((nod_subtle - 0.5).abs() < 0.05, "{nod_subtle}");
        assert!(
            (ring_full / ring_subtle - 1.4).abs() < 0.1,
            "{ring_full} {ring_subtle}"
        );
        // Off: the ring is not even timed.
        let off = onset_run(Intensity::Off, 1.0, Band::Low).2;
        assert!(off
            .iter()
            .all(|(_, r)| r.ring_ms == 0.0 && r.ring_peak == 0.0));
    }

    #[test]
    fn the_glow_kick_follows_the_strength_and_waits_for_the_pulse() {
        let (_, _, run) = onset_run(Intensity::Lively, 0.9, Band::Low);
        // The first onset comes before anything counts as a pulse: the glow hardly moves.
        let early = run.iter().find(|(ms, _)| *ms == 4_020).unwrap().1.glow;
        let before = run.iter().find(|(ms, _)| *ms == 4_010).unwrap().1.glow;
        assert!((early - before).abs() < 0.02, "{early} {before}");
        // Late, a kick of 0.15 x 0.9 x 0.7 decays over 300 ms.
        let kick = |k: u64| {
            run.iter()
                .find(|(ms, _)| *ms == 4_000 + 400 * 20 + k)
                .unwrap()
                .1
                .glow
        };
        let delta = kick(20) - kick(380);
        let want = 0.15 * 0.9 * 0.7 * ((-20.0f32 / 300.0).exp() - (-380.0f32 / 300.0).exp());
        assert!((delta - want).abs() < 0.2 * want, "{delta} vs {want}");
    }

    #[test]
    fn a_clear_voids_the_onsets_announced_ahead() {
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0).with_availability(t0);
        play(&mut engine, t0, (0, 4_000), false);
        engine.push(
            (0..10)
                .map(|k| onset(t0, 4_500 + 300 * k, 0.9, Band::Low))
                .collect(),
        );
        engine.clear(at(t0, 4_010));
        let mut worst = 0.0f32;
        let mut ms = 4_040;
        while ms < 8_000 {
            engine.push(vec![frame(t0, ms, Data::Loudness(50_000))]);
            let r = engine.step(at(t0, ms), true, false);
            worst = worst.max(r.nod).max(r.ring_peak);
            ms += 10;
        }
        assert_eq!(worst, 0.0);
    }

    #[test]
    fn a_low_onset_kicks_the_glow_only_while_the_spectrum_is_missing() {
        let (_, _, without) = onset_run(Intensity::Lively, 0.9, Band::Low);
        let kicked = without
            .iter()
            .find(|(ms, _)| *ms == 4_000 + 400 * 20 + 20)
            .unwrap()
            .1;
        let rest = without
            .iter()
            .find(|(ms, _)| *ms == 4_000 + 400 * 20 + 380)
            .unwrap()
            .1;
        assert!(
            kicked.glow > rest.glow + 0.03,
            "{} vs {}",
            kicked.glow,
            rest.glow
        );
        // With a spectrum streaming, the same onsets add nothing to the glow.
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0).with_availability(t0);
        play(&mut engine, t0, (0, 6_000), true);
        engine.push(
            (0..30)
                .map(|k| onset(t0, 6_000 + 400 * k, 0.9, Band::Low))
                .collect(),
        );
        let mut a = 0.0f32;
        let mut b = 0.0f32;
        let mut ms = 6_010;
        while ms < 6_000 + 400 * 20 + 400 {
            engine.push(vec![
                frame(t0, ms, Data::Loudness(50_000)),
                frame(t0, ms, Data::Spectrum(vec![50_000; 16])),
            ]);
            let r = engine.step(at(t0, ms), true, false);
            if ms == 6_000 + 400 * 20 + 20 {
                a = r.glow;
            }
            if ms == 6_000 + 400 * 20 + 380 {
                b = r.glow;
            }
            ms += 10;
        }
        assert!((a - b).abs() < 0.02, "{a} vs {b}");
    }

    #[test]
    fn every_beat_is_counted_and_the_first_the_fourth_and_every_32nd_are_traced() {
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0);
        engine.push(vec![
            beat(t0, 0, false),
            beat(t0, 500, false),
            beat(t0, 1_000, false),
        ]);
        assert_eq!(engine.beats_seen, 3);
        let named: Vec<u32> = (1..=65).filter(|&n| traced(n)).collect();
        assert_eq!(named, [1, 4, 32, 64]);
    }

    #[test]
    fn a_locked_pulse_takes_up_to_half_of_the_accents_where_the_servers_beats_are_missing() {
        assert_eq!(giving_way(0.8, 0.0), 0.6);
        assert!((giving_way(0.8, 0.5) - 0.8).abs() < 1e-6);
        assert_eq!(giving_way(0.0, 0.0), 1.0);
    }

    /// The hardest nod of onsets twice a second between 6 and 8 s, with a pulse that is locked or
    /// not and no beats from the server.
    fn onset_nod_with_pulse(locked: bool) -> f32 {
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0).with_availability(t0);
        play(&mut engine, t0, (0, 4_000), false);
        let mut hardest = 0.0f32;
        for ms in (4_005..=8_000).step_by(5) {
            let mut frames = Vec::new();
            if ms % 250 == 0 {
                frames.push(frame(t0, ms, Data::Loudness(50_000)));
                frames.push(frame(
                    t0,
                    ms,
                    Data::Pulse {
                        beat: at(t0, ms + 500),
                        period_ms: 500,
                        confidence: 0.9,
                        locked,
                    },
                ));
            }
            if ms % 500 == 0 {
                frames.push(onset(t0, ms, 1.0, Band::Low));
            }
            engine.push(frames);
            let nod = engine.step(at(t0, ms), true, false).nod;
            if ms > 6_000 {
                hardest = hardest.max(nod);
            }
        }
        hardest
    }

    #[test]
    fn the_onsets_nod_gives_way_while_the_pulse_is_locked() {
        let (free, held) = (onset_nod_with_pulse(false), onset_nod_with_pulse(true));
        assert!(free > 0.1, "{free}");
        let share = held / free;
        assert!((0.5..0.65).contains(&share), "{held} {free}");
    }

    #[test]
    fn the_pulse_rocks_to_the_right_side_of_each_beat() {
        // The grid starts on 4.5 s: 8.0 s is its beat 7, 8.5 s its beat 8.
        let sway = pulse_sway_at(Intensity::Lively, true, &[8_000, 8_500]);
        assert!(sway[0] > 0.5 && sway[1] < -0.5, "{sway:?}");
    }

    #[test]
    fn the_pulses_pop_is_its_beats_pop_times_its_gain() {
        let r = pulse_reactions(&[8_020])[0];
        // The pulse's ring carries its beat's age and 0.7 of its gain.
        let gain = r.ring_peak / 0.7;
        let want = 1.0 + (crate::figure::pop(r.ring_ms, 1.45) - 1.0) * gain;
        assert!(
            gain < 0.97 && (r.pop - want).abs() < 2e-3,
            "{} {want}",
            r.pop
        );
    }

    #[test]
    fn with_the_effects_off_the_pulse_neither_pops_nor_walks_the_dot() {
        for r in pulse_reactions_at(Intensity::Off, &[8_020, 8_270]) {
            assert_eq!((r.pop, r.conduct), (1.0, 0.0));
        }
    }

    #[test]
    fn the_crossfade_a_quarter_of_the_way_back_goes_back() {
        assert!((blend_walk(0.5, 3.5, 0.25) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn the_pulses_ring_wins_over_an_older_and_weaker_one_only() {
        let t0 = Instant::now();
        let mut engine = Engine::new(Intensity::Lively, t0);
        engine.last = t0;
        let mut shown = |age_ms: u64, peak: f32, gain: f32| {
            engine.ring = Some((t0 - Duration::from_millis(age_ms), peak));
            engine.last_ring(1.0, 0.0, Some((0.0, 100.0, gain)))
        };
        // Older and weaker: the pulse's.
        let (ms, peak) = shown(300, 0.2, 0.9);
        assert!((ms - 100.0).abs() < 1.0 && (peak - 0.63).abs() < 1e-3);
        // Younger, though weaker: kept.
        let (ms, peak) = shown(50, 0.2, 0.9);
        assert!((ms - 50.0).abs() < 1.0 && (peak - 0.2).abs() < 1e-3);
        // Older, but stronger than 0.7 of the pulse's gain: kept.
        let (ms, peak) = shown(300, 0.5, 0.1);
        assert!((ms - 300.0).abs() < 1.0 && (peak - 0.5).abs() < 1e-3);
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

    fn held_beat(at: Instant, fired: bool) -> Beat {
        Beat {
            at,
            downbeat: false,
            fired,
        }
    }

    #[test]
    fn in_silence_only_the_fired_beats_and_the_ones_still_to_come_are_kept() {
        let t0 = Instant::now();
        let now = at(t0, 5_000);
        let mut engine = Engine::new(Intensity::Lively, t0);
        engine.quiet.step(0.0, (0.5, 0.75), 2.0);
        assert!(engine.silent());
        engine.beats = vec![
            held_beat(at(t0, 4_900), false), // due, not yet fired: dropped
            held_beat(now, false),           // due exactly now: dropped
            held_beat(at(t0, 4_800), true),  // already fired: kept
            held_beat(at(t0, 6_000), false), // still to come: kept
        ];
        engine.fire_beats(now);
        let mut kept: Vec<_> = engine.beats.iter().map(|b| (b.at, b.fired)).collect();
        kept.sort();
        assert_eq!(kept, vec![(at(t0, 4_800), true), (at(t0, 6_000), false)]);
    }
}
