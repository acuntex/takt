//! Production daemon loop and pure playback event mapping.
//!
//! [`App::handle_event`] performs no network, process, or TV I/O. Apart from low-volume
//! stream-lifecycle log lines on stderr, it only updates the shared application state and returns
//! observable [`Action`]s, allowing the playback tests to run without external services.
//! [`App::run`] drives a `syncspin_client` connection and executes those actions with the real
//! `GstSink` and [`TvControl`] implementations.
//!
//! Audio itself never passes through the daemon loop: the client crate hands each encoded frame
//! straight to [`GstSink`](crate::sink::gst::GstSink), which owns the `gst-launch` decoder and
//! writes the stream's FLAC header before the first frame. The loop only reacts to the events the
//! client publishes: playback state, metadata, volume/mute requests, the stream lifecycle
//! (`start`/`end`/`clear`) and disconnects.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Result};
use syncspin_client::{
    next_backoff, ArtworkChannel, ArtworkImage, ArtworkSource, AudioMode, Client, ClientConfig,
    ColorScheme, ControlHandle, DeviceInfo, Event, EventStream, Identity, ImageFormat,
    StreamEndReason,
};
use tokio::sync::mpsc;

use crate::config::Config;
use crate::discovery::ServerFinder;
use crate::foreground::{arm_grace, GraceUntil};
use crate::sink::gst::{GstSink, GstSinkHandle, SharedOutputDelay};
use crate::state::{AppState, PlaybackState, SharedAppState, ThemeColors};
use crate::visual::SharedAudioVisual;
use crate::viz::SharedViz;

/// Upper bound for the client's reconnect delay: the sequence is 1, 2, 4 … 16, 30 seconds.
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// How long the UI keeps reporting `connecting` after a drop before it shows `error`.
///
/// The client retries on its own, so a short drop is not worth an error label; a player that
/// has been unreachable for longer than the reconnect ceiling is.
const DISCONNECT_ERROR_TIMEOUT: Duration = Duration::from_secs(30);

/// Startup lead this host needs from the server.
///
/// The client keeps the reported lead at least the sink's pre-port delay (700 ms) but does not add
/// the two, so this number has to cover both: spawning `gst-launch` and `pacat` and priming the
/// decoder (measured at 100-300 ms on the TV) plus the time the frame spends before the port.
/// A server that honours it waits this long before the first frame is due.
const REQUIRED_LEAD_TIME_MS: u32 = 900;

/// The buffer the client reports as `min_buffer_ms`, pinned.
///
/// A live source (Spotify Connect, radio) is sent only this far ahead, and the client drops a frame
/// that arrives less than the sink's pre-port delay before its play time, so it has to exceed
/// [`crate::sink::gst::PRE_PORT_DELAY_MS`] with room for jitter. 200 ms over it; the same as the lead above.
const MIN_BUFFER_MS: u32 = 900;

/// Edge length of each artwork channel (album and artist), in pixels.
///
/// The UI draws the album image in a 620 px square card, so the 640 px source covers the card
/// with headroom. The 1500 px ghost is a blurred copy of the same image, so a larger source
/// buys nothing visible.
const ARTWORK_CHANNEL_PX: u32 = 640;

/// Largest artwork image the client keeps, in bytes.
///
/// The UI only needs the 640 px JPEG above; 1 MiB is roomy for it and bounds how much an image
/// can cost the client's memory on the TV.
const MAX_ARTWORK_BYTES: usize = 1_048_576;

/// The artwork channels this client asks for: the album image (channel 0) and the artist image
/// (channel 1), both at the card size.
fn artwork_channels() -> Vec<Option<ArtworkChannel>> {
    [ArtworkSource::Album, ArtworkSource::Artist]
        .into_iter()
        .map(|source| {
            Some(ArtworkChannel {
                source,
                format: ImageFormat::Jpeg,
                width: ARTWORK_CHANNEL_PX,
                height: ARTWORK_CHANNEL_PX,
            })
        })
        .collect()
}

/// The level Music Assistant is always told.
///
/// Loudness is the TV's job (the remote moves the TV volume, which Takt does not touch), so the
/// player stays at full scale for Music Assistant and a volume command changes nothing.
pub const MA_VOLUME: u8 = 100;

/// One reading of the TV's volume: the level (none while an external speaker rules the loudness),
/// the mute state and the audio scenario.
pub type VolumeReading = (Option<u8>, bool, Option<String>);

/// TV-master audio control seam.
///
/// Tests use fakes; `main` provides the productive Luna/LS2 bridge over the backend-independent
/// `Audio` state machine.
pub trait TvControl: Send {
    fn set_muted(&self, muted: bool) -> Result<()>;
    /// Puts Takt's own audio output at full scale, so only the TV volume rules the loudness.
    fn reset_output_volume(&self) -> Result<()>;

    /// Records the playback transition for controls that care about it. This no longer gates
    /// external-volume delivery: Luna always reports TV changes, and [`App`] decides whether to
    /// forward them to Music Assistant. Non-Luna controls need no playback state.
    fn set_playing(&self, _playing: bool) -> Result<()> {
        Ok(())
    }

    /// Brings the bundled UI to the foreground unless it already is.
    ///
    /// Called at most once per playback start (a stream start that moves the player out of a
    /// non-`Playing` state), never for a track change or a reconnect that was already playing,
    /// and never retried. Implementations must not steal focus when `com.github.acuntex.takt` is already
    /// the foreground app. A failure is logged by the action runner and never stops playback, so
    /// the default is a no-op for tests and non-Luna controls.
    fn ensure_ui_foreground(&self) -> Result<()> {
        Ok(())
    }
}

/// One externally observable effect of a client event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Restart both sink children and re-prime the decoder with the current FLAC header.
    RestartSink,
    /// The client's flush barrier. Dispatch is a no-op: the client flushed before the event
    /// reached the daemon, and this pipeline discards its buffer by stopping (see
    /// [`App::execute_actions`]).
    FlushSink,
    /// Stop/reap both sink children and discard the pipeline. This is what makes a stream end
    /// silent: the player's buffered audio dies with the process.
    StopSink,
    /// `previous` is what stays in force if the TV does not take the command.
    SetMuted { muted: bool, previous: bool },
    /// Put Takt's own audio output at full scale (see [`TvControl::reset_output_volume`]).
    ResetOutputVolume,
    /// Tell Music Assistant [`MA_VOLUME`] and this mute state through the client's control handle.
    ReportPlayerState(bool),
    /// Playback transition, included in the action log for observability. The shared state is
    /// updated synchronously by `handle_event`, so action dispatch does not apply it again.
    UpdateState(PlaybackState),
    /// Playback started from a non-playing state: bring the bundled UI to the foreground if it is
    /// not already visible. Dispatch logs a failure and continues; it never stops playback and is
    /// never retried.
    EnsureUiForeground,
    /// The client lost the connection and retries after this delay. Informational: the client
    /// owns the reconnect, the daemon only logs the delay.
    Reconnect { delay: Duration },
    /// Store a server-chosen post-port delay and tell the session the sink adopted it, so the
    /// next `client/state` carries the value that is really in force.
    StoreOutputDelay(u16),
}

/// The format a stream announced, as the stream start line names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamFormat {
    /// Codec identifier as on the wire (`flac`, `pcm`, `opus`, ...).
    pub codec: String,
    /// Sample rate in hertz.
    pub rate: u32,
    /// Bits per sample.
    pub bits: u8,
    /// Interleaved channels.
    pub channels: u8,
}

/// One client event as the playback mapping acts on it.
///
/// This is the daemon's view of [`Event`]: it carries only what the mapping needs, so the
/// stream format is reduced to what the log line names and future client events map to
/// [`PlaybackEvent::Other`]. Tests can build these values directly, which a
/// `syncspin_client::AudioFormat` (non-exhaustive, constructed only by the client) would not
/// allow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaybackEvent {
    /// The Noise handshake finished and the session is ready.
    Connected {
        /// The server's static public key, for the log line.
        server_id: String,
        /// Whether the connection is encrypted; always true for this client.
        encrypted: bool,
    },
    /// A new stream was announced; the sink is already open and primed.
    StreamStart {
        /// What the stream announced, for the log line.
        format: StreamFormat,
    },
    /// The player stream ended.
    StreamEnd {
        /// Why it ended.
        reason: StreamEndReason,
    },
    /// The server asked to drop buffered audio without ending the stream (a seek).
    StreamClear {
        /// Server timestamp audio should resume from, when one was named.
        from_timestamp: Option<i64>,
    },
    /// Frames arrived too late to be played in time and were dropped.
    LateAudio {
        /// Worst lateness in the reporting window.
        late_by: std::time::Duration,
        /// Frames dropped in that window.
        dropped: u64,
    },
    /// Now-playing metadata changed.
    Track {
        /// Track title, empty when absent.
        title: String,
        /// Track artist, empty when absent.
        artist: String,
        /// Album title, empty when absent.
        album: String,
        /// Artwork URL, empty when absent.
        artwork_url: String,
        /// Position within the track in milliseconds.
        progress_ms: Option<u64>,
        /// Track length in milliseconds.
        duration_ms: Option<u64>,
        /// Playback speed per mille; `1000` is normal speed.
        playback_speed: u32,
    },
    /// The server cleared the now-playing metadata while playback continues.
    ///
    /// The metadata role owns these seven fields; artwork and color keep their own lifecycles.
    TrackCleared,
    /// An artwork channel shows a new image, or no image any more.
    Artwork {
        /// Channel number, 0-3. The daemon keeps only channel 0.
        channel: u8,
        /// The image, or `None` for a cleared channel.
        image: Option<ArtworkImage>,
    },
    /// The server's colors took effect.
    Color(ThemeColors),
    /// The color state was dropped because the color role was removed.
    ColorCleared,
    /// The server's controller view changed; not authoritative for the TV volume.
    ControllerState,
    /// The server corrected the delay after the audio port.
    OutputDelay {
        /// Value the server asked for, unchanged from the wire.
        requested: u32,
        /// Value this host can apply, already limited to the protocol range.
        applied: u32,
    },
    /// The server asked for a volume or mute change. The requested level is not carried: the
    /// daemon never applies one.
    Volume {
        /// Requested mute state, absent for a volume command.
        muted: Option<bool>,
    },
    /// The connection attempt ended; the client retries after `retry_in`.
    Disconnected {
        /// Why the attempt ended, for the log line. Never contains key material.
        reason: String,
        /// Delay the client waits before its next attempt.
        retry_in: Duration,
    },
    /// An event this daemon revision does not act on.
    Other,
}

impl From<Event> for PlaybackEvent {
    fn from(event: Event) -> Self {
        match event {
            Event::Connected {
                server_id,
                encrypted,
            } => Self::Connected {
                server_id,
                encrypted,
            },
            Event::StreamStart { format } => Self::StreamStart {
                format: StreamFormat {
                    codec: format.codec.to_string(),
                    rate: format.sample_rate,
                    bits: format.bit_depth,
                    channels: format.channels,
                },
            },
            Event::StreamEnd { reason } => Self::StreamEnd { reason },
            Event::StreamClear { from_timestamp } => Self::StreamClear { from_timestamp },
            Event::LateAudio { late_by, dropped } => Self::LateAudio { late_by, dropped },
            Event::Track {
                title,
                artist,
                album,
                artwork_url,
                progress,
                ..
            } => Self::Track {
                title,
                artist,
                album,
                artwork_url,
                progress_ms: progress.position_ms,
                duration_ms: progress.duration_ms,
                playback_speed: progress.speed_permille,
            },
            Event::State(_) => Self::ControllerState,
            Event::TrackCleared => Self::TrackCleared,
            Event::Artwork { channel, image } => Self::Artwork { channel, image },
            Event::Color(scheme) => Self::Color(theme_colors(scheme)),
            Event::ColorCleared => Self::ColorCleared,
            Event::Volume { muted, .. } => Self::Volume { muted },
            Event::OutputDelay { requested, applied } => Self::OutputDelay { requested, applied },
            Event::Disconnected { reason, retry_in } => Self::Disconnected { reason, retry_in },
            _ => Self::Other,
        }
    }
}

/// Owns the client connection, TV-control seam, sink handle and shared application state.
pub struct App {
    config: Config,
    state: SharedAppState,
    tv: Box<dyn TvControl>,
    /// Control channel of the stopped/running sink; `None` in hermetic fixtures.
    sink: Option<GstSinkHandle>,
    /// Playback controls of the live client connection; `None` while disconnected.
    control: Option<ControlHandle>,
    command_receiver: Option<mpsc::UnboundedReceiver<String>>,
    volume_receiver: Option<mpsc::UnboundedReceiver<VolumeReading>>,
    /// Shared PCM levels for the reactive UI; `None` in hermetic fixtures.
    visual: Option<SharedAudioVisual>,
    /// Dated beats and loudness from the server for `/events`; `None` in hermetic fixtures.
    viz: Option<SharedViz>,
    /// Live post-port delay shared with the sink and the HTTP API. Zero in hermetic fixtures.
    output_delay: SharedOutputDelay,
    /// While an auto-open is raising the UI, the watchdog must not treat the foreign app that is
    /// still in front as a departure.
    grace: Option<GraceUntil>,
    /// When the current run of failed connection attempts started. Cleared on every connection,
    /// so the UI shows `connecting` for [`DISCONNECT_ERROR_TIMEOUT`] before it shows `error`.
    disconnected_since: Option<Instant>,
    /// May replace an unreachable configured address with an advertised one; `None` keeps the
    /// config alone, as the hermetic fixtures do.
    finder: Option<Arc<dyn ServerFinder>>,
}

impl App {
    pub fn new(config: Config, tv: Box<dyn TvControl>) -> Self {
        let state = Arc::new(RwLock::new(AppState::new(&config)));
        Self {
            config,
            state,
            tv,
            sink: None,
            control: None,
            command_receiver: None,
            volume_receiver: None,
            visual: None,
            viz: None,
            output_delay: Arc::new(AtomicU64::new(0)),
            grace: None,
            disconnected_since: None,
            finder: None,
        }
    }

    /// Installs the finder that may replace an unreachable configured address with an advertised
    /// one.
    pub fn with_server_finder(mut self, finder: Arc<dyn ServerFinder>) -> Self {
        self.finder = Some(finder);
        self
    }

    /// Adds external TV volume/mute events reported to MA only while playback is `Playing`.
    pub fn with_volume_events(mut self, receiver: mpsc::UnboundedReceiver<VolumeReading>) -> Self {
        self.volume_receiver = Some(receiver);
        self
    }

    /// Seeds the authoritative TV volume/mute from the initial Luna snapshot.
    ///
    /// This runs before the client connects, so the first `client/state` advertises the real TV
    /// level instead of the safe placeholder 0.
    pub fn with_tv_volume(self, volume: Option<u8>, muted: bool, scenario: Option<String>) -> Self {
        // The initial Luna snapshot is the TV's observed state: it is recorded, and nothing in
        // the daemon overrides it later.
        let mut state = self.state.write().expect("app state lock poisoned");
        state.volume = volume;
        state.volume_scenario = scenario;
        state.muted = muted;
        drop(state);
        self
    }

    /// Adds controller commands from the HTTP layer without changing the `run` interface.
    pub fn with_command_receiver(mut self, receiver: mpsc::UnboundedReceiver<String>) -> Self {
        self.command_receiver = Some(receiver);
        self
    }

    /// Shares the auto-open grace window with the watchdog.
    pub fn with_grace(mut self, grace: GraceUntil) -> Self {
        self.grace = Some(grace);
        self
    }

    /// Shares analyzed PCM levels with the HTTP/UI layer. Fixtures leave this unset.
    pub fn with_visual(mut self, visual: SharedAudioVisual) -> Self {
        self.visual = Some(visual);
        self
    }

    /// Shares the server's dated beats and loudness with the HTTP layer.
    pub fn with_viz(mut self, viz: SharedViz) -> Self {
        self.viz = Some(viz);
        self
    }

    /// Shares the live post-port delay with the sink the client will drive. Fixtures leave this
    /// at zero.
    pub fn with_output_delay(mut self, output_delay: SharedOutputDelay) -> Self {
        self.output_delay = output_delay;
        self
    }

    /// Cloneable shared-state handle for the HTTP/SSE layer and fixture tests.
    pub fn shared_state(&self) -> SharedAppState {
        Arc::clone(&self.state)
    }

    /// Records a successful connection: playback is idle until the next `stream/start`. The
    /// `Config` (and therefore the client identity) is never changed.
    pub fn connection_established(&mut self) {
        self.disconnected_since = None;
        self.set_playback_state(PlaybackState::Idle);
    }

    /// Maps one client event to state changes and external actions without performing I/O.
    pub fn handle_event(&mut self, event: PlaybackEvent) -> Vec<Action> {
        match event {
            PlaybackEvent::Connected {
                server_id,
                encrypted,
            } => {
                eprintln!("[takt] connected server={server_id} encrypted={encrypted}");
                self.connection_established();
                Vec::new()
            }
            PlaybackEvent::StreamStart { format } => {
                // Whatever the seek was waiting for has arrived.
                self.set_seeking(false);
                // The client already opened the sink, which restarted both children and wrote the
                // stream's codec header before the first frame; only the TV and MA view remain.
                self.log_stream_event("start", &format.describe());
                // Only a transition out of a non-playing state is a playback start worth
                // auto-opening for. A stream start while already playing is a track change or a
                // reconnect that kept the state, and must neither steal focus nor re-open the UI.
                let was_playing = self.playback_state() == PlaybackState::Playing;
                self.set_playback_state(PlaybackState::Playing);
                let mut actions = vec![Action::UpdateState(PlaybackState::Playing)];
                // The TV shows whatever the viewer last opened; a real playback start brings the
                // UI back. `auto_open: false` keeps the viewer's app untouched.
                if !was_playing && self.config.auto_open {
                    actions.push(Action::EnsureUiForeground);
                }
                // A level an earlier run or another program left on the output would add to the
                // TV volume. The report re-affirms the TV's real mute state to MA.
                actions.push(Action::ResetOutputVolume);
                let muted = self.state.read().expect("app state lock poisoned").muted;
                actions.push(Action::ReportPlayerState(muted));
                actions
            }
            PlaybackEvent::StreamEnd { reason } => {
                self.log_stream_event(&format!("end reason={}", end_reason_name(reason)), "");
                // Pause stops the sink. Killing the player child discards everything it still
                // buffers — its stdin pipe and PulseAudio's queue — which is this pipeline's
                // equivalent of `snd_pcm_drop`; the client's next `stream/start` opens fresh
                // children. Mute is user intent, never a pause mechanism.
                self.set_playback_state(PlaybackState::Paused);
                vec![
                    Action::FlushSink,
                    Action::StopSink,
                    Action::UpdateState(PlaybackState::Paused),
                ]
            }
            PlaybackEvent::StreamClear { from_timestamp } => {
                self.log_stream_event(
                    &format!(
                        "clear from={}",
                        from_timestamp.map_or_else(|| "-".to_owned(), |value| value.to_string())
                    ),
                    "",
                );
                // Seek: restarting both children discards decoder, bridge, and player buffers,
                // and re-primes the fresh decoder with the cached header before any later frame.
                vec![Action::RestartSink]
            }
            PlaybackEvent::Track {
                title,
                artist,
                album,
                artwork_url,
                progress_ms,
                duration_ms,
                playback_speed,
            } => {
                let mut state = self.state.write().expect("app state lock poisoned");
                let url = none_if_empty(artwork_url);
                eprintln!(
                    "[takt] {}",
                    metadata_line(
                        state.metadata_revision.wrapping_add(1),
                        state.title.as_deref() != none_if_empty(title.clone()).as_deref(),
                        state.artwork_url.as_deref(),
                        url.as_deref()
                    )
                );
                let new_url = url.is_some() && state.artwork_url != url;
                state.title = none_if_empty(title);
                state.artist = none_if_empty(artist);
                state.album = none_if_empty(album);
                state.artwork_url = url;
                if new_url {
                    // The cover that came before this metadata is its cover; without one the
                    // metadata waits for the next image.
                    state.artwork_bound_revision = state.artwork_pending;
                    state.artwork_awaited = state.artwork_pending == 0;
                    state.artwork_awaited_by_clear = false;
                    state.artwork_pending = 0;
                } else if state.artwork_url.is_none() {
                    state.artwork_bound_revision = 0;
                    state.artwork_awaited = false;
                }
                state.progress_ms = progress_ms;
                state.duration_ms = duration_ms;
                // MA's metadata role reports the speed in per mille; the UI interpolates with it.
                state.playback_speed = Some(playback_speed);
                // Bump on every metadata event, even when the numeric position is unchanged, so
                // the UI can distinguish a seek to the same position (e.g. 0) from a periodic
                // snapshot.
                state.metadata_revision = state.metadata_revision.wrapping_add(1);
                Vec::new()
            }
            PlaybackEvent::TrackCleared => {
                // The metadata role dropped its state. Playback, the stream and the other roles
                // are untouched; only the revision tells the UI to re-base its now-playing view.
                let mut state = self.state.write().expect("app state lock poisoned");
                state.title = None;
                state.artist = None;
                state.album = None;
                state.artwork_url = None;
                state.progress_ms = None;
                state.duration_ms = None;
                state.playback_speed = None;
                state.metadata_revision = state.metadata_revision.wrapping_add(1);
                Vec::new()
            }
            PlaybackEvent::Artwork { channel, image } => {
                // Channel 0 is the album, channel 1 the artist; another channel is not ours.
                let mut state = self.state.write().expect("app state lock poisoned");
                eprintln!("[takt] {}", artwork_line(channel, image.as_ref()));
                // A clear is a change too: the UI must drop the image it is showing.
                match channel {
                    0 => {
                        let has_image = image.is_some();
                        state.artwork = image.map(Arc::new);
                        state.artwork_revision = state.artwork_revision.wrapping_add(1);
                        if !has_image {
                            // A clear is no cover: nothing is bound to it, and what was bound
                            // to the image it drops waits for the next one.
                            state.artwork_pending = 0;
                            state.artwork_bound_revision = 0;
                            state.artwork_awaited = state.artwork_url.is_some();
                            state.artwork_awaited_by_clear = state.artwork_awaited;
                        } else if state.artwork_awaited {
                            state.artwork_bound_revision = state.artwork_revision;
                            // After a clear the metadata that follows may be the next title's:
                            // it binds this image too. An image a metadata waited for is its own.
                            if state.artwork_awaited_by_clear {
                                state.artwork_pending = state.artwork_revision;
                            }
                            state.artwork_awaited_by_clear = false;
                            state.artwork_awaited = false;
                        } else {
                            state.artwork_pending = state.artwork_revision;
                        }
                    }
                    1 => {
                        state.artist_artwork = image.map(Arc::new);
                        state.artist_artwork_revision =
                            state.artist_artwork_revision.wrapping_add(1);
                    }
                    _ => {}
                }
                Vec::new()
            }
            PlaybackEvent::Color(colors) => {
                self.state.write().expect("app state lock poisoned").color = Some(colors);
                Vec::new()
            }
            PlaybackEvent::ColorCleared => {
                self.state.write().expect("app state lock poisoned").color = None;
                Vec::new()
            }
            // MA's controller view is not authoritative for the TV's actual volume; Luna is.
            PlaybackEvent::ControllerState => Vec::new(),
            // A server that knows the receiver's chain can correct the delay after our port. The
            // sink stays the authority: the value is applied live and stored, then the session
            // reads the sink back and reports what it adopted. A repeated command with the value
            // already in force is how a reconnect re-establishes the server's choice, so it is
            // accepted and stored again, but it does not log a change.
            PlaybackEvent::OutputDelay { requested, applied } => {
                let applied = Config::clamp_output_delay_ms(u64::from(applied));
                let previous = self
                    .output_delay
                    .swap(u64::from(applied), Ordering::Relaxed);
                self.state
                    .write()
                    .expect("app state lock poisoned")
                    .output_delay_ms = applied;
                if previous != u64::from(applied) {
                    println!("[takt] output delay {applied} ms (server requested {requested} ms)");
                }
                vec![Action::StoreOutputDelay(applied)]
            }
            PlaybackEvent::Volume { muted } => match muted {
                // An explicit mute command defines the user's intent for all later stream starts;
                // it moves the TV and is recorded, and nothing in the daemon overrides it.
                Some(muted) => {
                    let previous = self.state.read().expect("app state lock poisoned").muted;
                    self.set_muted_state(muted);
                    vec![Action::SetMuted { muted, previous }]
                }
                // The client already recorded the requested level, so MA has to be told again
                // that the player stays where it was.
                None => {
                    let muted = self.state.read().expect("app state lock poisoned").muted;
                    vec![Action::ReportPlayerState(muted)]
                }
            },
            PlaybackEvent::Disconnected { reason, retry_in } => {
                eprintln!(
                    "[takt] disconnected: {reason} (retry in {}s)",
                    retry_in.as_secs()
                );
                // A seek cannot outlive the connection that carried it.
                self.set_seeking(false);
                // The client retries on its own, so an error label would flash on every brief
                // drop; the state stays `connecting` until a retry run has lasted long enough
                // to be called a failure.
                let now = Instant::now();
                let since = *self.disconnected_since.get_or_insert(now);
                let playback = if disconnect_is_error(since, now) {
                    PlaybackState::Error
                } else {
                    PlaybackState::Connecting
                };
                self.set_playback_state(playback);
                // Stopping the children discards whatever audio they still buffered. An idle or
                // paused player has none running, so the stop is a no-op there and the TV's mute
                // is never involved.
                vec![
                    Action::FlushSink,
                    Action::StopSink,
                    Action::UpdateState(playback),
                    Action::Reconnect { delay: retry_in },
                ]
            }
            // The client throttles this to one report per second, so one line is honest. Drops
            // mean the host or the network is too slow for the lead it was given.
            PlaybackEvent::LateAudio { late_by, dropped } => {
                eprintln!(
                    "[takt] dropped {dropped} late frame(s), worst {} ms",
                    late_by.as_millis()
                );
                Vec::new()
            }
            PlaybackEvent::Other => Vec::new(),
        }
    }

    /// Applies one external TV volume/mute event and returns whether MA should be notified.
    /// The TV's state is always recorded, for the UI and `/api/status`. MA hears only about a
    /// mute change, and only while `Playing`; the TV's level is never sent to it.
    pub fn handle_external_volume(
        &mut self,
        volume: Option<u8>,
        muted: bool,
        scenario: Option<String>,
    ) -> bool {
        // The TV is the source of truth, a mute the viewer pressed on the remote included: it is
        // recorded here and, while playing, reported to MA. The daemon adds nothing of its own.
        let mut state = self.state.write().expect("app state lock poisoned");
        let mute_changed = state.muted != muted;
        state.volume = volume;
        state.volume_scenario = scenario;
        state.muted = muted;
        mute_changed && state.state == PlaybackState::Playing
    }

    /// Dispatches actions returned by [`App::handle_event`].
    ///
    /// Every action is attempted even if an earlier one fails, so a fallible TV mute can never
    /// skip sink cleanup. The first error is returned after the sequence. This is public so
    /// fixture tests can dispatch TV-only actions to a fake. Shared state was already applied by
    /// `handle_event`; `UpdateState` additionally drives the TV's external-volume reporting gate.
    pub async fn execute_actions(&mut self, actions: Vec<Action>) -> Result<()> {
        let mut first_error = None;
        for action in actions {
            let result: Result<()> = async {
                match action {
                    Action::RestartSink => {
                        if let Some(sink) = &self.sink {
                            sink.restart().await?;
                        }
                    }
                    // The client flushes the sink itself on stream start/end/clear and after a
                    // failed attempt, so this is deliberately a no-op here. A flush only empties
                    // the daemon's bridge: `pacat` has no flush API, so the bytes already in its
                    // stdin pipe and PulseAudio's buffer die with the process, and a stream end
                    // stops it. That is why `StopSink`, not this barrier, is what makes a pause
                    // silent.
                    Action::FlushSink => {}
                    Action::StopSink => {
                        if let Some(sink) = &self.sink {
                            sink.stop().await?;
                        }
                    }
                    Action::SetMuted { muted, previous } => self
                        .tv
                        .set_muted(muted)
                        .inspect_err(|_| self.set_muted_state(previous))?,
                    Action::ResetOutputVolume => self.tv.reset_output_volume()?,
                    // Best effort, one attempt: a missing or refusing application manager must
                    // never stop playback, so the failure is logged and deliberately excluded
                    // from `first_error` (and therefore from the caller's error path).
                    Action::EnsureUiForeground => {
                        if let Some(grace) = &self.grace {
                            arm_grace(grace, Instant::now());
                        }
                        if let Err(error) = self.tv.ensure_ui_foreground() {
                            eprintln!("[takt] auto-open failed: {error:#}");
                        }
                    }
                    // Sent by the run loop through the control handle *after* this dispatch, so
                    // a failure to move the TV is never hidden by a report that claims it moved.
                    Action::ReportPlayerState(_) => {}
                    Action::UpdateState(playback) => {
                        self.tv.set_playing(playback == PlaybackState::Playing)?
                    }
                    // Persisting is best effort: a read-only config file must not stop playback,
                    // and the value is already in force in the sink and the shared state.
                    Action::StoreOutputDelay(millis) => {
                        if let Err(error) = self.config.store_output_delay(u64::from(millis)) {
                            eprintln!(
                                "[takt] output delay {millis} ms could not be persisted: {error:#}"
                            );
                        }
                        if let Some(control) = self.control.clone() {
                            if let Err(error) = control.output_delay_applied().await {
                                eprintln!("[takt] output delay report failed: {error:#}");
                            }
                        }
                    }
                    Action::Reconnect { .. } => {}
                }
                Ok(())
            }
            .await;

            if let Err(error) = result {
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }

        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    /// Dispatches the actions of one event and returns the mute state MA has to be told, if any.
    ///
    /// A report describes the output, so it goes out only after every action succeeded. A failed
    /// mute command is the exception: the client already told MA the new value, so MA is told the
    /// previous one.
    pub async fn apply_actions(&mut self, actions: Vec<Action>) -> Option<bool> {
        let report = report_from_actions(&actions);
        let previous = actions.iter().find_map(|action| match action {
            Action::SetMuted { previous, .. } => Some(*previous),
            _ => None,
        });
        match self.execute_actions(actions).await {
            Ok(()) => report,
            Err(error) => {
                eprintln!("[takt] action dispatch failed: {error:#}");
                previous
            }
        }
    }

    /// Runs the daemon forever.
    ///
    /// The client owns the connection and reconnects after a drop, so the outer loop only runs
    /// again when a connection ended for good: an invalid configuration, or a sink failure the
    /// host has to repair by building a new sink. A rebuilt connection uses the same persisted
    /// identity and seeds the first `client/state` with the current TV volume/mute.
    pub async fn run(mut self) -> Result<()> {
        let mut rebuild_delay = Duration::ZERO;
        loop {
            self.set_playback_state(PlaybackState::Connecting);
            // Resolution comes before the audio children: a dead address must not spawn a
            // pipeline that then waits a second and a half for a server. The Arc is cloned so the
            // field is not borrowed across the await; `self.config.server` is a separate borrow
            // that ends before the sink is set.
            let finder = self.finder.clone();
            let server = match finder {
                Some(finder) => {
                    crate::discovery::resolve(&self.config.server, finder.as_ref())
                        .await
                        .server
                }
                None => self.config.server.clone(),
            };
            let muted = self.state.read().expect("app state lock poisoned").muted;
            let identity = self
                .config
                .identity()
                .ok_or_else(|| anyhow!("the config holds no valid client identity"))?;
            let (sink, handle) =
                GstSink::start(self.visual.clone(), Arc::clone(&self.output_delay))?;
            self.sink = Some(handle);
            let client_config =
                client_config(server, self.config.player_name.clone(), identity, muted);

            let (client, mut events) = match Client::connect(client_config, Box::new(sink)).await {
                Ok(connection) => connection,
                Err(error) => {
                    // Only an invalid configuration or an address this build cannot use gets
                    // here; retrying would fail identically on every attempt.
                    self.sink = None;
                    return Err(error);
                }
            };
            self.control = Some(client.control());
            if let Some(viz) = &self.viz {
                // Nothing the old connection announced is valid on the new one.
                if let Some(line) = viz.write().expect("viz lock poisoned").reset() {
                    eprintln!("[takt] {line}");
                }
            }
            let played = self.run_connection(&mut events).await;
            self.control = None;
            if let Some(viz) = &self.viz {
                // Between connections the stream is gone, whatever a late client is told.
                if let Some(line) = viz.write().expect("viz lock poisoned").reset() {
                    eprintln!("[takt] {line}");
                }
            }
            // The event stream ended, so the connection task is done: report why it stopped.
            // A sink failure ends a connection for good, which is why the outer loop rebuilds
            // both the sink and the client here.
            match client.finished().await {
                Ok(()) => eprintln!("[takt] connection closed; rebuilding the audio sink"),
                Err(error) => {
                    eprintln!("[takt] connection failed: {error:#}; rebuilding the audio sink")
                }
            }
            self.sink = None;
            // A permanently broken pipeline must not churn MA at a fixed rate: a connection
            // that came up and played retries in one second, one that cannot even open its
            // sink backs off 1, 2, 4 … 30 seconds.
            rebuild_delay = next_backoff(rebuild_delay, played, MAX_BACKOFF);
            eprintln!(
                "[takt] rebuilding the audio sink in {}s",
                rebuild_delay.as_secs()
            );
            tokio::time::sleep(rebuild_delay).await;
        }
    }

    /// Drives one client connection until it ends.
    ///
    /// Returns whether a stream started in this connection, which tells the rebuild backoff a
    /// pipeline that worked apart from a pipeline that never opened.
    async fn run_connection(&mut self, events: &mut EventStream) -> bool {
        let mut played = false;
        loop {
            let input = tokio::select! {
                event = events.next() => match event {
                    Some(event) => SessionInput::Event(event),
                    // The client ended the connection: a fatal sink failure or a dropped stream.
                    None => return played,
                },
                command = next_command(&mut self.command_receiver) => {
                    SessionInput::Command(command)
                }
                volume = next_volume_event(&mut self.volume_receiver) => {
                    SessionInput::Volume(volume)
                }
            };

            match input {
                SessionInput::Event(event) => {
                    if let (Some(viz), Some(control)) = (&self.viz, &self.control) {
                        let mut queue = viz.write().expect("viz lock poisoned");
                        if crate::viz::feed(&mut queue, &event, |us| control.instant_at(us)) {
                            continue;
                        }
                    }
                    let event: PlaybackEvent = event.into();
                    if matches!(event, PlaybackEvent::StreamStart { .. }) {
                        played = true;
                    }
                    let actions = self.handle_event(event);
                    if let Some(muted) = self.apply_actions(actions).await {
                        self.report_player_state(muted).await;
                    }
                }
                SessionInput::Command(Some(command)) => {
                    if let Err(error) = self.send_transport(&command).await {
                        // A refused transport command (no controller role, command not
                        // advertised) is not a connection failure; the client keeps playing.
                        eprintln!("[takt] controller command {command:?} failed: {error:#}");
                    }
                }
                SessionInput::Command(None) => {
                    // A closed command channel is not an audio/session failure. Disable this
                    // branch so it cannot spin; the connection continues normally.
                    self.command_receiver = None;
                }
                SessionInput::Volume(Some((volume, muted, scenario))) => {
                    self.push_external_volume(volume, muted, scenario).await;
                }
                SessionInput::Volume(None) => {
                    // No Luna backend (or a dropped backend) must not spin or disconnect audio.
                    self.volume_receiver = None;
                }
            }
        }
    }

    /// Sends one controller command through the live connection.
    async fn send_transport(&self, command: &str) -> Result<()> {
        let Some(control) = self.control.clone() else {
            return Err(anyhow!("no connection is established"));
        };
        match parse_transport(command)? {
            Transport::Play => control.play().await,
            Transport::Pause => control.pause().await,
            Transport::Next => control.next().await,
            Transport::Previous => control.previous().await,
            Transport::Seek(position) => {
                self.set_seeking(true);
                control.seek(position).await
            }
            Transport::SeekRelative(offset) => {
                self.set_seeking(true);
                control.seek_relative(offset).await
            }
        }
    }

    /// Records one external TV volume/mute event and reports a mute change to MA while playing.
    async fn push_external_volume(
        &mut self,
        volume: Option<u8>,
        muted: bool,
        scenario: Option<String>,
    ) {
        let report = self.handle_external_volume(volume, muted, scenario);
        let Some(control) = self.control.clone() else {
            return;
        };
        if report {
            if let Err(error) = control.set_muted(muted).await {
                eprintln!("[takt] mute report failed: {error:#}");
            }
        }
    }

    /// Tells Music Assistant the fixed level and the TV's mute state.
    ///
    /// The level is reported with [`ControlHandle::report_volume`], not `set_volume`: the
    /// client's volume policy limits requests, while this is a statement about the player.
    async fn report_player_state(&mut self, muted: bool) {
        let Some(control) = self.control.clone() else {
            return;
        };
        if let Err(error) = control.report_volume(MA_VOLUME).await {
            eprintln!("[takt] player-state volume report failed: {error:#}");
            return;
        }
        if let Err(error) = control.set_muted(muted).await {
            eprintln!("[takt] player-state mute report failed: {error:#}");
        }
    }

    fn playback_state(&self) -> PlaybackState {
        self.state.read().expect("app state lock poisoned").state
    }

    /// One low-volume line per stream lifecycle event, with a wall-clock timestamp and the
    /// currently known track title so a track change can be correlated with sink restarts.
    /// (`stream/start` arrives before the new track's metadata, so its title is usually the
    /// previous track or `-`; the following track event carries the new title.)
    fn log_stream_event(&self, phase: &str, detail: &str) {
        let title = self
            .state
            .read()
            .expect("app state lock poisoned")
            .title
            .clone();
        eprintln!(
            "{}",
            stream_event_line(
                phase,
                unix_millis(),
                title.as_deref().unwrap_or("-"),
                detail
            )
        );
    }

    fn set_playback_state(&self, playback: PlaybackState) {
        self.state.write().expect("app state lock poisoned").state = playback;
    }

    fn set_muted_state(&self, muted: bool) {
        self.state.write().expect("app state lock poisoned").muted = muted;
    }

    /// Records whether a seek this host sent is still waiting for its stream.
    fn set_seeking(&self, seeking: bool) {
        let mut state = self.state.write().expect("app state lock poisoned");
        if state.seeking != seeking {
            state.seeking = seeking;
        }
    }
}

/// Input selected while connected: client event, HTTP command, or external TV audio event.
enum SessionInput {
    Event(Event),
    Command(Option<String>),
    Volume(Option<VolumeReading>),
}

/// A controller command from the HTTP layer, read.
#[derive(Debug, PartialEq, Eq)]
enum Transport {
    Play,
    Pause,
    Next,
    Previous,
    Seek(u64),
    SeekRelative(i64),
}

/// Reads `play`, `pause`, `next`, `previous`, `seek:<ms>` or `seek_rel:<ms>`.
fn parse_transport(command: &str) -> Result<Transport> {
    match command {
        "play" => Ok(Transport::Play),
        "pause" => Ok(Transport::Pause),
        "next" => Ok(Transport::Next),
        "previous" => Ok(Transport::Previous),
        other => {
            if let Some(target) = other.strip_prefix("seek:") {
                target
                    .parse()
                    .map(Transport::Seek)
                    .map_err(|_| anyhow!("malformed seek target {other:?}"))
            } else if let Some(offset) = other.strip_prefix("seek_rel:") {
                offset
                    .parse()
                    .map(Transport::SeekRelative)
                    .map_err(|_| anyhow!("malformed seek offset {other:?}"))
            } else {
                Err(anyhow!("unsupported transport command {other:?}"))
            }
        }
    }
}

/// Waits for an HTTP controller command, or forever when no receiver was installed.
async fn next_command(receiver: &mut Option<mpsc::UnboundedReceiver<String>>) -> Option<String> {
    match receiver {
        Some(receiver) => receiver.recv().await,
        None => std::future::pending().await,
    }
}

/// Waits for an external TV audio event, or forever when no receiver was installed.
async fn next_volume_event(
    receiver: &mut Option<mpsc::UnboundedReceiver<VolumeReading>>,
) -> Option<VolumeReading> {
    match receiver {
        Some(receiver) => receiver.recv().await,
        None => std::future::pending().await,
    }
}

/// Stable name for a [`StreamEndReason`], for the lifecycle log line.
fn end_reason_name(reason: StreamEndReason) -> &'static str {
    match reason {
        StreamEndReason::End => "end",
        StreamEndReason::RoleRemoved => "role_removed",
        // The reason enum is non-exhaustive: a later client revision may add one.
        _ => "unknown",
    }
}

/// Whether a run of failed connection attempts has lasted long enough to show `error`.
pub(crate) fn disconnect_is_error(since: Instant, now: Instant) -> bool {
    now.saturating_duration_since(since) >= DISCONNECT_ERROR_TIMEOUT
}

/// Extracts the MA correction from an action list, if the event produced one.
///
/// `execute_actions` ignores [`Action::ReportPlayerState`]; the run loop sends the value once the
/// whole action list (TV mute, sink restart/flush/stop) succeeded, so a failed TV call is
/// never followed by a report that claims it worked.
pub(crate) fn report_from_actions(actions: &[Action]) -> Option<bool> {
    actions.iter().find_map(|action| match action {
        Action::ReportPlayerState(muted) => Some(*muted),
        _ => None,
    })
}

/// The device description the daemon announced before the client crate existed.
///
/// `client/hello` carries it so Music Assistant shows the hardware rather than only the player
/// name; the software version is this binary's version.
fn device_info() -> DeviceInfo {
    DeviceInfo {
        product_name: "LG webOS TV".to_owned(),
        manufacturer: "LG".to_owned(),
        software_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
        mac_address: None,
    }
}

/// Maps an optional metadata text field from the client's empty-string convention to `None`.
fn none_if_empty(value: String) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

/// Flattens the client's color scheme into the state's serializable palette.
///
/// `ColorScheme` is non-exhaustive and carries a server timestamp; the daemon only needs the six
/// colors, and the client has already applied the timestamp before delivering the event.
fn theme_colors(scheme: ColorScheme) -> ThemeColors {
    ThemeColors {
        background_dark: scheme.background_dark,
        background_light: scheme.background_light,
        primary: scheme.primary,
        accent: scheme.accent,
        on_dark: scheme.on_dark,
        on_light: scheme.on_light,
    }
}

/// One `stream/<phase>` log line; `detail` (empty or starting with a space) follows the title.
fn stream_event_line(phase: &str, ts_ms: u128, title: &str, detail: &str) -> String {
    format!("[takt] stream/{phase} ts_ms={ts_ms} title={title}{detail}")
}

impl StreamFormat {
    /// What the stream start line adds after the title.
    fn describe(&self) -> String {
        format!(
            " codec={} rate={} bits={} channels={}",
            self.codec, self.rate, self.bits, self.channels
        )
    }
}

/// The client configuration of one connection: what this player announces to the server.
fn client_config(
    server: String,
    player_name: String,
    identity: Identity,
    muted: bool,
) -> ClientConfig {
    let mut client_config = ClientConfig::new(server, player_name, identity);
    client_config.device_info = Some(device_info());
    // The decoder pipeline forwards encoded FLAC frames unchanged.
    client_config.audio_mode = AudioMode::Passthrough;
    client_config.volume = MA_VOLUME;
    client_config.muted = muted;
    // gst-launch and pacat have to spawn before the first sample can play. Measured on
    // the TV at 100-300 ms; the extra margin is what removes the two underruns per
    // stream the fixed 250 ms default produced.
    client_config.required_lead_time_ms = REQUIRED_LEAD_TIME_MS;
    // A live source is sent only as far ahead as this, and a frame has to arrive one pre-port
    // delay before its play time: left to the client's estimator it settles at tens of
    // milliseconds on a LAN and every frame of a live source is dropped as late.
    client_config.min_buffer_ms = Some(MIN_BUFFER_MS);
    client_config.max_backoff = MAX_BACKOFF;
    // This host can change the delay after its audio port and stores it, so it advertises
    // `set_output_delay`: a server that knows the receiver's chain can correct the group's
    // alignment without anyone walking to the TV. The sink still owns the value.
    client_config.output_delay_control = true;
    // These two lines advertise the artwork role: a non-empty channel list, an album and
    // an artist image at the card size. The enabled `color` feature advertises the colour
    // role, and that role has no configuration.
    client_config.artwork_channels = artwork_channels();
    client_config.max_artwork_bytes = MAX_ARTWORK_BYTES;
    // Beats and loudness, dated by the server, for the native screen's reactivity. A
    // server without the role simply never sends them.
    client_config = client_config.with_visualizer(crate::viz::request());
    client_config
}

/// Wall-clock milliseconds since the Unix epoch, for correlating daemon log lines with MA and
/// `pactl` observation on the TV.
fn unix_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis())
}

/// The log line for a metadata event: whether the title changed and whether the artwork URL that
/// came with it is the one the previous event had. A new title with the same URL means the server
/// sent the old track's cover.
fn metadata_line(
    revision: u64,
    title_changed: bool,
    old_url: Option<&str>,
    new_url: Option<&str>,
) -> String {
    let url = match (old_url, new_url) {
        (_, None) => "none",
        (Some(old), Some(new)) if old == new => "same",
        _ => "new",
    };
    format!(
        "metadata rev {revision}: title {}, artwork url {url}",
        if title_changed { "changed" } else { "same" }
    )
}

/// The log line for an artwork frame: channel, size and encoding, or that the channel was cleared.
fn artwork_line(channel: u8, image: Option<&ArtworkImage>) -> String {
    match image {
        Some(image) => format!(
            "artwork ch{channel}: {} bytes {:?}",
            image.data.len(),
            image.format
        ),
        None => format!("artwork ch{channel}: cleared"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syncspin_client::NORMAL_PLAYBACK_SPEED;

    #[test]
    fn the_client_asks_for_a_buffer_that_covers_the_sink_pre_port_delay() {
        let config = client_config(
            "ma.test:8927".to_string(),
            "Test TV".to_string(),
            Identity::generate(),
            false,
        );
        // A live source is sent only as far ahead as this value; a frame has to arrive one
        // pre-port delay before its play time, so a derived value of tens of milliseconds
        // drops every frame of it.
        let min_buffer = config
            .min_buffer_ms
            .expect("the buffer is pinned, not derived");
        assert_eq!(min_buffer, 900);
        assert!(min_buffer >= crate::sink::gst::PRE_PORT_DELAY_MS + 100);
        assert!(config.required_lead_time_ms >= min_buffer);
    }

    #[test]
    fn the_stream_start_line_names_the_announced_format() {
        let format = StreamFormat {
            codec: "flac".to_string(),
            rate: 48_000,
            bits: 16,
            channels: 2,
        };
        assert_eq!(
            stream_event_line("start", 1234, "T", &format.describe()),
            "[takt] stream/start ts_ms=1234 title=T codec=flac rate=48000 bits=16 channels=2"
        );
    }

    #[test]
    fn the_other_stream_lines_keep_their_shape() {
        assert_eq!(
            stream_event_line("end reason=end", 7, "-", ""),
            "[takt] stream/end reason=end ts_ms=7 title=-"
        );
    }

    #[test]
    fn the_announced_format_of_the_client_reaches_the_event() {
        let event = Event::StreamStart {
            format: syncspin_client::AudioFormat::pcm(44_100, 2, 16),
        };
        assert_eq!(
            PlaybackEvent::from(event),
            PlaybackEvent::StreamStart {
                format: StreamFormat {
                    codec: "pcm".to_string(),
                    rate: 44_100,
                    bits: 16,
                    channels: 2,
                }
            }
        );
    }

    #[test]
    fn a_disconnect_run_shows_error_only_after_the_timeout() {
        let start = Instant::now();
        assert!(!disconnect_is_error(start, start));
        assert!(!disconnect_is_error(
            start,
            start + DISCONNECT_ERROR_TIMEOUT - Duration::from_millis(1)
        ));
        assert!(disconnect_is_error(start, start + DISCONNECT_ERROR_TIMEOUT));
        assert!(disconnect_is_error(
            start,
            start + DISCONNECT_ERROR_TIMEOUT + Duration::from_secs(5)
        ));
    }

    #[test]
    fn a_fatal_sink_rebuild_backs_off_unless_the_pipeline_played() {
        // A pipeline that cannot even open its sink must not churn MA at a fixed rate.
        let mut delay = Duration::ZERO;
        let mut delays = Vec::new();
        for _ in 0..6 {
            delay = next_backoff(delay, false, MAX_BACKOFF);
            delays.push(delay.as_secs());
        }
        assert_eq!(delays, vec![1, 2, 4, 8, 16, 30]);

        // A connection that played a stream retries in one second, so a one-off sink death
        // after a long session is not penalised.
        assert_eq!(
            next_backoff(Duration::from_secs(30), true, MAX_BACKOFF),
            Duration::from_secs(1)
        );
    }

    #[test]
    fn the_device_info_matches_the_old_client_hello() {
        let info = device_info();
        assert_eq!(info.product_name, "LG webOS TV");
        assert_eq!(info.manufacturer, "LG");
        assert_eq!(
            info.software_version.as_deref(),
            Some(env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(info.mac_address, None);
    }

    #[test]
    fn report_from_actions_extracts_the_correction() {
        let actions = vec![Action::ResetOutputVolume, Action::ReportPlayerState(true)];

        assert_eq!(report_from_actions(&actions), Some(true));
    }

    #[test]
    fn report_from_actions_is_none_without_a_correction() {
        let actions = vec![
            Action::ResetOutputVolume,
            Action::UpdateState(PlaybackState::Playing),
        ];

        assert_eq!(report_from_actions(&actions), None);
    }

    #[test]
    fn the_normal_playback_speed_is_the_one_a_track_without_a_speed_gets() {
        // The client fills `playback_speed` with its own default; the daemon forwards it as-is.
        assert_eq!(NORMAL_PLAYBACK_SPEED, 1_000);
    }

    #[test]
    fn the_artwork_channels_are_an_album_and_an_artist_image_at_the_card_size() {
        let channels = artwork_channels();
        assert_eq!(channels.len(), 2);
        let album = channels[0].expect("channel 0 is configured");
        let artist = channels[1].expect("channel 1 is configured");
        assert_eq!(album.source, ArtworkSource::Album);
        assert_eq!(artist.source, ArtworkSource::Artist);
        for channel in [album, artist] {
            assert_eq!(channel.format, ImageFormat::Jpeg);
            assert_eq!((channel.width, channel.height), (640, 640));
        }
        assert_eq!(MAX_ARTWORK_BYTES, 1_048_576);
    }

    #[test]
    fn transport_commands_are_read_with_their_numbers() {
        for (text, expected) in [
            ("play", Transport::Play),
            ("pause", Transport::Pause),
            ("next", Transport::Next),
            ("previous", Transport::Previous),
            ("seek:90000", Transport::Seek(90_000)),
            ("seek:0", Transport::Seek(0)),
            ("seek_rel:15000", Transport::SeekRelative(15_000)),
            ("seek_rel:-15000", Transport::SeekRelative(-15_000)),
        ] {
            assert_eq!(parse_transport(text).expect(text), expected, "{text}");
        }
    }

    #[test]
    fn a_malformed_or_unknown_transport_command_is_refused_with_its_text() {
        for (text, message) in [
            ("seek:", "malformed seek target"),
            ("seek:-5", "malformed seek target"),
            ("seek:abc", "malformed seek target"),
            ("seek_rel:", "malformed seek offset"),
            ("seek_rel:1.5", "malformed seek offset"),
            ("seek", "unsupported transport command"),
            ("stop", "unsupported transport command"),
            ("", "unsupported transport command"),
        ] {
            let error = parse_transport(text).expect_err(text);
            let error = error.to_string();
            assert!(error.contains(message), "{text}: {error}");
            assert!(
                error.contains(&format!("{text:?}")),
                "names the text: {error}"
            );
        }
    }

    #[tokio::test]
    async fn the_next_command_and_volume_event_come_from_their_receivers() {
        let (command_tx, command_rx) = mpsc::unbounded_channel();
        let mut commands = Some(command_rx);
        command_tx.send("pause".to_owned()).expect("send");
        assert_eq!(next_command(&mut commands).await.as_deref(), Some("pause"));
        drop(command_tx);
        assert_eq!(
            next_command(&mut commands).await,
            None,
            "the sender is gone"
        );

        let (volume_tx, volume_rx) = mpsc::unbounded_channel();
        let mut volumes = Some(volume_rx);
        volume_tx.send((Some(30), true, None)).expect("send");
        assert_eq!(
            next_volume_event(&mut volumes).await,
            Some((Some(30), true, None))
        );
        drop(volume_tx);
        assert_eq!(next_volume_event(&mut volumes).await, None);
    }

    #[tokio::test]
    async fn without_a_receiver_nothing_ever_arrives() {
        let wait = Duration::from_millis(30);
        let mut commands = None;
        assert!(tokio::time::timeout(wait, next_command(&mut commands))
            .await
            .is_err());
        let mut volumes = None;
        assert!(tokio::time::timeout(wait, next_volume_event(&mut volumes))
            .await
            .is_err());
    }

    #[test]
    fn stream_end_reasons_have_stable_log_names() {
        assert_eq!(end_reason_name(StreamEndReason::End), "end");
        assert_eq!(
            end_reason_name(StreamEndReason::RoleRemoved),
            "role_removed"
        );
    }

    #[test]
    fn the_log_timestamp_is_unix_milliseconds() {
        // 2020-09-13 in milliseconds: any real clock is past it.
        assert!(unix_millis() > 1_600_000_000_000);
    }

    #[test]
    fn a_new_title_with_the_same_artwork_url_is_named_in_the_metadata_line() {
        assert_eq!(
            metadata_line(3, true, Some("u1"), Some("u1")),
            "metadata rev 3: title changed, artwork url same"
        );
        assert_eq!(
            metadata_line(4, true, Some("u1"), Some("u2")),
            "metadata rev 4: title changed, artwork url new"
        );
        assert_eq!(
            metadata_line(5, false, Some("u2"), None),
            "metadata rev 5: title same, artwork url none"
        );
    }

    #[test]
    fn an_artwork_frame_is_logged_with_channel_size_and_encoding() {
        let image = ArtworkImage {
            format: syncspin_client::ImageFormat::Jpeg,
            data: vec![0; 1234],
        };
        assert_eq!(
            artwork_line(0, Some(&image)),
            "artwork ch0: 1234 bytes Jpeg"
        );
        assert_eq!(artwork_line(1, None), "artwork ch1: cleared");
    }
}
