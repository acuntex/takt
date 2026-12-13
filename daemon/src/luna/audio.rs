//! TV-master audio state and backend-independent control.
//!
//! [`AudioState`] contains the echo/mute policy and takes time as an argument, making its behavior
//! deterministic in tests. [`Audio`] adds a small backend trait; the productive backend is the
//! dedicated Luna worker, while tests use an in-memory fake and never load LS2.
//!
//! Subscription callbacks deliver external TV volume/mute changes regardless of playback state, so
//! the UI shows the TV level from the start. The App decides what to report to Music Assistant:
//! only mute changes, and only while `Playing`.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use serde::Deserialize;

/// What the TV reports for "no level" while the sound goes to an external speaker.
const UNKNOWN_LEVEL: i64 = -1;

/// Parsed LS2 `getVolume` reply, independent of the FFI message lifetime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VolumeReply {
    pub accepted: bool,
    pub volume: Option<u8>,
    /// The reply said "no level" (-1): an external speaker rules the loudness. Not set when the
    /// `volume` key is absent, which is only a partial reply.
    pub level_unknown: bool,
    pub muted: Option<bool>,
    /// The audio scenario the reply names, such as `mastervolume_ext_speaker_arc`.
    pub scenario: Option<String>,
}

#[derive(Deserialize)]
struct WireVolumeReply {
    #[serde(rename = "returnValue", default)]
    accepted: bool,
    volume: Option<i64>,
    #[serde(default, alias = "muteStatus")]
    muted: Option<bool>,
    #[serde(default)]
    scenario: Option<String>,
}

/// Parses both root/master subscription replies without touching LS2.
pub(crate) fn parse_volume_reply(payload: &str) -> Result<VolumeReply> {
    let wire: WireVolumeReply = serde_json::from_str(payload)?;
    let (volume, level_unknown) = match wire.volume {
        Some(UNKNOWN_LEVEL) => (None, true),
        Some(volume) if !(0..=100).contains(&volume) => {
            bail!("TV volume {volume} out of range (0-100)")
        }
        Some(volume) => (Some(volume as u8), false),
        None => (None, false),
    };
    Ok(VolumeReply {
        accepted: wire.accepted,
        volume,
        level_unknown,
        muted: wire.muted,
        scenario: wire.scenario,
    })
}

/// Reads the reply to a `setMuted` call: only `returnValue:true` means the TV took it.
pub fn mute_reply_result(payload: &str) -> Result<(), String> {
    match parse_volume_reply(payload) {
        Ok(reply) if reply.accepted => Ok(()),
        _ => Err(format!("com.webos.audio/setMuted failed: {payload}")),
    }
}

/// Last raw TV snapshot used by the webOS 4 polling fallback to suppress duplicate polls.
/// The initial snapshot is a change; afterwards only a change of level, mute or audio scenario
/// reaches `AudioState`.
#[derive(Debug, Default)]
pub struct VolumeObservation {
    seen: Option<(Option<u8>, bool, Option<String>)>,
}

impl VolumeObservation {
    pub fn changed(&mut self, volume: Option<u8>, muted: bool, scenario: Option<&str>) -> bool {
        let now = (volume, muted, scenario.map(str::to_owned));
        let changed = self.seen.as_ref() != Some(&now);
        self.seen = Some(now);
        changed
    }
}

/// Whether this accepted reply should start the volume polling chain. Exactly one chain may exist:
/// the first accepted reply starts a single repeating `g_timeout_add` source, and that source owns
/// every later poll. This TV acknowledges subscriptions but never pushes changes, so a later
/// one-shot reply must not schedule another source (it would multiply the poll rate). The OSE
/// master fallback uses its native subscription instead.
pub(crate) fn needs_volume_poll(polling_started: bool, master_fallback_attempted: bool) -> bool {
    !master_fallback_attempted && !polling_started
}

/// Own writes are echoes only strictly inside this 500 ms window.
pub const ECHO_WINDOW: Duration = Duration::from_millis(500);

/// Boxed subscription callback, invoked with the level (none while an external speaker rules the
/// loudness), the mute state and the audio scenario on the backend's callback thread.
pub type VolumeCallback = Box<dyn Fn(Option<u8>, bool, Option<String>) + Send + 'static>;

/// Small transport seam implemented by the Luna worker and by hermetic test fakes.
pub trait AudioBackend: Send + Sync {
    fn set_muted(&self, muted: bool) -> Result<()>;
    fn subscribe(&self, callback: VolumeCallback) -> Result<()>;
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Echo<T> {
    pub(crate) value: T,
    pub(crate) written_at: Duration,
}

impl<T: Copy + PartialEq> Echo<T> {
    pub(crate) fn matches(&self, value: T, now: Duration) -> bool {
        self.value == value && now.saturating_sub(self.written_at) < ECHO_WINDOW
    }
}

fn record_echo<T>(history: &mut Vec<Echo<T>>, value: T, now: Duration) {
    history.retain(|echo| now.saturating_sub(echo.written_at) < ECHO_WINDOW);
    history.push(Echo {
        value,
        written_at: now,
    });
}

fn prune_echoes<T>(history: &mut Vec<Echo<T>>, now: Duration) {
    history.retain(|echo| now.saturating_sub(echo.written_at) < ECHO_WINDOW);
}

/// Initial retry delay after a failed volume subscription setup.
pub const SUBSCRIPTION_RETRY_INITIAL: Duration = Duration::from_secs(1);
/// Upper bound for the volume-subscription setup retry backoff.
pub const SUBSCRIPTION_RETRY_MAX: Duration = Duration::from_secs(30);
/// Number of failed poll submissions between rate-limited poll-failure logs (10 s at 250 ms).
pub const POLL_FAILURE_LOG_INTERVAL: u32 = 40;

/// Bounded exponential backoff for the initial volume subscription: 1 → 2 → 4 … → 30 seconds.
pub fn next_subscription_retry_delay(current: Duration) -> Duration {
    current.saturating_mul(2).min(SUBSCRIPTION_RETRY_MAX)
}

/// Keeps a broken poll chain from flooding the log while still surfacing the first failure.
pub fn should_log_poll_failure(failures: u32) -> bool {
    failures == 1 || (failures > 1 && failures.is_multiple_of(POLL_FAILURE_LOG_INTERVAL))
}

/// Pure TV-audio state machine.
///
/// The daemon writes only the TV mute. Own mute writes are kept in a small history so their
/// subscription or poll snapshots are treated as echoes inside the window. Subscription events
/// update the last known TV state and are delivered even while paused or idle; the App decides
/// what to report to Music Assistant. An external mute/unmute is never swallowed by the level
/// that comes with it.
#[derive(Debug, Default)]
pub struct AudioState {
    /// The last level and scenario seen; `None` until the first reading.
    last_reading: Option<(Option<u8>, Option<String>)>,
    muted: bool,
    mute_echoes: Vec<Echo<bool>>,
}

impl AudioState {
    /// Compatibility no-op: external events are no longer gated here. The App suppresses MA
    /// reporting while not playing.
    pub fn set_playing(&mut self, _playing: bool) {}

    pub fn local_muted(&mut self, muted: bool, now: Duration) {
        self.muted = muted;
        record_echo(&mut self.mute_echoes, muted, now);
    }

    /// Takes back the newest own write, which the TV did not apply: its value must not pass as an
    /// echo, and the TV is still where it was before.
    fn local_mute_failed(&mut self, previous: bool) {
        self.muted = previous;
        self.mute_echoes.pop();
    }

    /// Returns the external event to deliver, or `None` for an echo or an unchanged snapshot.
    /// Delivery is independent of playback state; the App gates MA reporting.
    pub fn external_event(
        &mut self,
        volume: Option<u8>,
        muted: bool,
        scenario: Option<String>,
        now: Duration,
    ) -> Option<ExternalEvent> {
        prune_echoes(&mut self.mute_echoes, now);

        let mute_echo = self.mute_echoes.iter().any(|echo| echo.matches(muted, now));

        // A mute subscription snapshot also carries the current volume. If that snapshot merely
        // acknowledges our mute, an initially unknown level is not a new external volume event.
        // A genuinely different level is still reported.
        let volume_is_mute_snapshot = mute_echo && self.last_reading.is_none();
        let reading = (volume, scenario);
        let external_volume =
            self.last_reading.as_ref() != Some(&reading) && !volume_is_mute_snapshot;
        let external_mute = !mute_echo && muted != self.muted;
        let external = external_volume || external_mute;

        let (volume, scenario) = reading.clone();
        self.last_reading = Some(reading);
        self.muted = muted;

        external.then_some((volume, muted, scenario))
    }
}

/// An external TV audio event: the level (none while an external speaker rules the loudness), the
/// mute state and the audio scenario.
pub type ExternalEvent = (Option<u8>, bool, Option<String>);

/// Backend-independent productive audio API.
///
/// The clock is injectable; production uses a monotonic [`Instant`] and tests use explicit time.
pub struct Audio<B: AudioBackend> {
    backend: B,
    state: Arc<Mutex<AudioState>>,
    clock: Arc<dyn Fn() -> Duration + Send + Sync>,
}

impl<B: AudioBackend> Audio<B> {
    pub fn new(backend: B) -> Self {
        let started = Instant::now();
        Self::with_clock(backend, move || started.elapsed())
    }

    pub fn with_clock(backend: B, clock: impl Fn() -> Duration + Send + Sync + 'static) -> Self {
        Self {
            backend,
            state: Arc::new(Mutex::new(AudioState::default())),
            clock: Arc::new(clock),
        }
    }

    /// Compatibility no-op retained for the `TvControl` seam. External events are always delivered
    /// by [`Audio`]; the App gates MA reporting on playback state.
    pub fn set_playing(&self, playing: bool) {
        self.state
            .lock()
            .expect("audio state lock poisoned")
            .set_playing(playing);
    }

    /// Subscribes to TV volume/mute snapshots. External changes reach `callback` in every playback
    /// state so the App can keep the shown TV level current; the App gates MA reporting.
    pub fn subscribe(
        &self,
        callback: impl Fn(Option<u8>, bool, Option<String>) + Send + 'static,
    ) -> Result<()> {
        let state = Arc::clone(&self.state);
        let clock = Arc::clone(&self.clock);
        self.backend
            .subscribe(Box::new(move |volume, muted, scenario| {
                let event = {
                    let mut state = state.lock().expect("audio state lock poisoned");
                    state.external_event(volume, muted, scenario, clock())
                };
                if let Some((volume, muted, scenario)) = event {
                    callback(volume, muted, scenario);
                }
            }))
    }

    /// Writes TV mute. The TV keeps its own volume level across mute and unmute.
    ///
    /// The echo is recorded before the write, because the TV may report it while the write is
    /// still waiting for its reply. A failed write is taken back.
    pub fn set_muted(&self, muted: bool) -> Result<()> {
        let previous = {
            let mut state = self.state.lock().expect("audio state lock poisoned");
            let previous = state.muted;
            state.local_muted(muted, (self.clock)());
            previous
        };
        self.backend.set_muted(muted).inspect_err(|_| {
            self.state
                .lock()
                .expect("audio state lock poisoned")
                .local_mute_failed(previous);
        })
    }
}

#[cfg(test)]
mod echo_tests {
    use super::*;

    fn at(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn recording_an_echo_drops_the_ones_whose_window_is_over() {
        let mut history = Vec::new();
        record_echo(&mut history, true, at(0));
        record_echo(&mut history, false, at(100));
        assert_eq!(history.len(), 2, "both are inside the window");
        record_echo(&mut history, true, at(499));
        assert_eq!(history.len(), 3, "the first is 499 ms old: still inside");
        record_echo(&mut history, false, at(500));
        assert_eq!(
            history.len(),
            3,
            "the first is 500 ms old: over; the rest stay"
        );
        assert_eq!(history[0].written_at, at(100));
    }

    #[test]
    fn pruning_keeps_an_echo_until_its_window_is_strictly_over() {
        let mut history = vec![Echo {
            value: 1u8,
            written_at: at(0),
        }];
        prune_echoes(&mut history, at(499));
        assert_eq!(history.len(), 1);
        prune_echoes(&mut history, at(500));
        assert!(history.is_empty());
    }

    #[test]
    fn a_volume_outside_0_to_100_is_an_error_not_a_wrapped_byte() {
        for volume in [-2, 101, 256, 300] {
            let payload = format!(r#"{{"returnValue":true,"volume":{volume}}}"#);
            assert!(parse_volume_reply(&payload).is_err(), "{volume}");
        }
        for volume in [0u8, 100] {
            let payload = format!(r#"{{"returnValue":true,"volume":{volume}}}"#);
            assert_eq!(
                parse_volume_reply(&payload).expect("in range").volume,
                Some(volume)
            );
        }
    }
}
