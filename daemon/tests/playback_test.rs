//! Playback state-machine tests.
//!
//! Every event fed to `App::handle_event` is a [`PlaybackEvent`], the daemon's view of a
//! `syncspin_client` event, so no WebSocket, decoder, or player process is started. TV side
//! effects use a fake `TvControl`, while sink effects are asserted as observable `Action`s (the
//! real sink is not installed in these fixtures).

#![allow(dead_code)]

#[path = "../src/app.rs"]
mod app;
#[path = "../src/config.rs"]
mod config;
#[path = "../src/discovery.rs"]
mod discovery;
#[path = "../src/foreground.rs"]
mod foreground;
#[path = "../src/onset.rs"]
mod onset;
#[path = "../src/sink/mod.rs"]
mod sink;
#[path = "../src/state.rs"]
mod state;
#[path = "../src/visual.rs"]
mod visual;
#[path = "../src/viz.rs"]
mod viz;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, Result};
use app::{Action, App, PlaybackEvent, TvControl};
use config::Config;
use state::{PlaybackState, ThemeColors};
use syncspin_client::{
    ArtworkImage, ColorScheme, Event, ImageFormat, StreamEndReason, TrackProgress,
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum TvCall {
    Muted(bool),
    ResetOutput,
}

#[derive(Clone, Default)]
struct FakeTvControl {
    calls: Arc<Mutex<Vec<TvCall>>>,
}

impl FakeTvControl {
    fn calls(&self) -> Vec<TvCall> {
        self.calls.lock().expect("fake TV lock").clone()
    }
}

impl TvControl for FakeTvControl {
    fn set_muted(&self, muted: bool) -> Result<()> {
        self.calls
            .lock()
            .expect("fake TV lock")
            .push(TvCall::Muted(muted));
        Ok(())
    }

    fn reset_output_volume(&self) -> Result<()> {
        self.calls
            .lock()
            .expect("fake TV lock")
            .push(TvCall::ResetOutput);
        Ok(())
    }
}

#[derive(Clone, Default)]
struct FailingMuteTvControl {
    calls: Arc<Mutex<Vec<TvCall>>>,
}

impl TvControl for FailingMuteTvControl {
    fn set_muted(&self, muted: bool) -> Result<()> {
        self.calls
            .lock()
            .expect("failing fake TV lock")
            .push(TvCall::Muted(muted));
        Err(anyhow!("injected mute failure"))
    }

    fn reset_output_volume(&self) -> Result<()> {
        self.calls
            .lock()
            .expect("failing fake TV lock")
            .push(TvCall::ResetOutput);
        Ok(())
    }
}

/// The action of a mute command that changes the state.
fn mute_action(muted: bool) -> Action {
    Action::SetMuted {
        muted,
        previous: !muted,
    }
}

fn test_config() -> Config {
    serde_json::from_str(
        r#"{
            "server": "ma.test:8927",
            "player_name": "Test TV",
            "client_id": "0123456789abcdef0123456789abcdef"
        }"#,
    )
    .expect("test config parses")
}

fn test_app() -> (App, FakeTvControl) {
    let tv = FakeTvControl::default();
    let app = App::new(test_config(), Box::new(tv.clone()));
    (app, tv)
}

/// A stream/start: the client has already opened and primed the sink.
fn stream_start() -> PlaybackEvent {
    PlaybackEvent::StreamStart {
        format: app::StreamFormat {
            codec: "flac".to_string(),
            rate: 48_000,
            bits: 16,
            channels: 2,
        },
    }
}

/// A stream/end as Music Assistant sends it on pause.
fn stream_end() -> PlaybackEvent {
    PlaybackEvent::StreamEnd {
        reason: StreamEndReason::End,
    }
}

/// A stream/clear as Music Assistant sends it on seek.
fn stream_clear() -> PlaybackEvent {
    PlaybackEvent::StreamClear {
        from_timestamp: None,
    }
}

/// A volume command from Music Assistant; the level it asks for does not matter to the daemon.
fn volume_command() -> PlaybackEvent {
    PlaybackEvent::Volume { muted: None }
}

/// A mute command from Music Assistant.
fn mute_command(muted: bool) -> PlaybackEvent {
    PlaybackEvent::Volume { muted: Some(muted) }
}

fn track(title: &str, artist: &str, progress_ms: Option<u64>) -> PlaybackEvent {
    PlaybackEvent::Track {
        title: title.to_owned(),
        artist: artist.to_owned(),
        album: "Test Album".to_owned(),
        artwork_url: "http://198.51.100.20:9000/artwork/abc123".to_owned(),
        progress_ms,
        duration_ms: Some(355_000),
        playback_speed: 1_000,
    }
}

fn start_playback(app: &mut App) {
    app.handle_event(stream_start());
}

#[test]
fn stream_start_resets_the_output_and_reports_the_mute_state() {
    let (mut app, _tv) = test_app();
    // Luna (the idle TV) establishes the authoritative volume before MA starts playback.
    assert!(!app.handle_external_volume(Some(9), false, None));

    let actions = app.handle_event(stream_start());

    // The client restarts and flushes the sink itself, and the sink wrote the stream's codec
    // header before the first frame, so only the TV and MA view remain here. A fresh start has
    // no daemon auto-mute to lift, so it must not send a mute command either.
    assert_eq!(
        actions,
        vec![
            Action::UpdateState(PlaybackState::Playing),
            Action::EnsureUiForeground,
            Action::ResetOutputVolume,
            Action::ReportPlayerState(false),
        ]
    );
    let state = app.shared_state();
    let state = state.read().expect("state lock");
    assert_eq!(state.state, PlaybackState::Playing);
    assert!(!state.muted);
}

#[tokio::test]
async fn a_server_delay_is_applied_live_and_stored() {
    let shared = Arc::new(AtomicU64::new(0));
    let (app, _tv) = test_app();
    let mut app = app.with_output_delay(Arc::clone(&shared));

    let actions = app.handle_event(PlaybackEvent::OutputDelay {
        requested: 120,
        applied: 120,
    });

    assert_eq!(
        actions,
        vec![Action::StoreOutputDelay(120)],
        "the action persists the value and tells the session the sink adopted it"
    );
    assert_eq!(
        shared.load(Ordering::Relaxed),
        120,
        "the sink-side value is in force before anything is stored"
    );
    assert_eq!(
        app.shared_state()
            .read()
            .expect("state lock")
            .output_delay_ms,
        120,
        "the UI reads the value in force from the shared state"
    );

    // A repeated command is how a reconnect re-establishes the server's choice: accepted again,
    // and the same value simply stays.
    assert_eq!(
        app.handle_event(PlaybackEvent::OutputDelay {
            requested: 120,
            applied: 120,
        }),
        vec![Action::StoreOutputDelay(120)]
    );
    assert_eq!(shared.load(Ordering::Relaxed), 120);
}

#[tokio::test]
async fn a_server_delay_beyond_the_protocol_range_is_clamped() {
    let shared = Arc::new(AtomicU64::new(0));
    let (app, _tv) = test_app();
    let mut app = app.with_output_delay(Arc::clone(&shared));

    // The client already caps at 5000; the daemon applies the same bound so the stored value and
    // the reported one cannot disagree.
    let actions = app.handle_event(PlaybackEvent::OutputDelay {
        requested: 7_000,
        applied: 7_000,
    });

    assert_eq!(actions, vec![Action::StoreOutputDelay(5_000)]);
    assert_eq!(shared.load(Ordering::Relaxed), 5_000);
    assert_eq!(
        app.shared_state()
            .read()
            .expect("state lock")
            .output_delay_ms,
        5_000
    );
}

#[tokio::test]
async fn stream_end_stops_the_sink_without_touching_the_tv_mute() {
    let (mut app, tv) = test_app();
    start_playback(&mut app);

    let actions = app.handle_event(stream_end());

    assert_eq!(
        actions,
        vec![
            Action::FlushSink,
            Action::StopSink,
            Action::UpdateState(PlaybackState::Paused),
        ],
        "a pause discards buffered audio by stopping the player, not by muting the TV"
    );
    // There is deliberately no real sink in this test: `FlushSink` is a no-op and `StopSink`
    // has no handle. The fake TV records anything that would have reached the device.
    app.execute_actions(actions).await.expect("actions execute");
    assert!(
        tv.calls().is_empty(),
        "a pause must never touch the TV mute"
    );
    assert_eq!(
        app.shared_state().read().expect("state lock").state,
        PlaybackState::Paused
    );
}

#[tokio::test]
async fn stream_end_while_idle_stops_only_the_sink() {
    let (mut app, tv) = test_app();

    let actions = app.handle_event(stream_end());

    assert_eq!(
        actions,
        vec![
            Action::FlushSink,
            Action::StopSink,
            Action::UpdateState(PlaybackState::Paused),
        ],
        "an idle player has no children to stop, so the same sequence is a no-op"
    );
    app.execute_actions(actions).await.expect("actions execute");
    assert!(tv.calls().is_empty(), "an idle pause must not touch the TV");
}

#[test]
fn a_removed_player_role_is_handled_like_an_ordinary_stream_end() {
    let (mut app, _tv) = test_app();
    start_playback(&mut app);

    let actions = app.handle_event(PlaybackEvent::StreamEnd {
        reason: StreamEndReason::RoleRemoved,
    });

    assert_eq!(
        actions,
        vec![
            Action::FlushSink,
            Action::StopSink,
            Action::UpdateState(PlaybackState::Paused),
        ]
    );
    assert!(!actions.contains(&mute_action(true)));
    assert_eq!(
        app.shared_state().read().expect("state lock").state,
        PlaybackState::Paused
    );
}

#[tokio::test]
async fn resume_after_pause_reopens_the_pipeline_without_muting_the_tv() {
    let (mut app, tv) = test_app();
    start_playback(&mut app);

    let pause = app.handle_event(stream_end());
    assert_eq!(
        pause,
        vec![
            Action::FlushSink,
            Action::StopSink,
            Action::UpdateState(PlaybackState::Paused),
        ]
    );
    app.execute_actions(pause).await.expect("actions execute");

    // The client's `Sink::open` restarts both children on the next stream start; the daemon only
    // reflects the state and leaves the TV mute alone.
    let resume = app.handle_event(stream_start());
    assert_eq!(
        resume,
        vec![
            Action::UpdateState(PlaybackState::Playing),
            Action::EnsureUiForeground,
            Action::ResetOutputVolume,
            Action::ReportPlayerState(false),
        ]
    );
    assert!(
        !resume.contains(&mute_action(false)),
        "an idle pause leaves nothing muted, so a resume has nothing to lift"
    );
    app.execute_actions(resume).await.expect("actions execute");

    assert_eq!(
        tv.calls(),
        vec![TvCall::ResetOutput],
        "neither the pause nor the resume may touch the TV mute"
    );
    let state = app.shared_state();
    let state = state.read().expect("state lock");
    assert_eq!(state.state, PlaybackState::Playing);
    assert!(!state.muted);
}

#[test]
fn an_explicit_ma_mute_reaches_the_tv_and_survives_a_later_stream_start() {
    let (mut app, _tv) = test_app();
    assert!(!app.handle_external_volume(Some(30), false, None));
    start_playback(&mut app);

    let mute = app.handle_event(mute_command(true));
    assert_eq!(mute, vec![mute_action(true)], "MA's mute reaches the TV");

    // The pause path stops the sink; it must not lift the mute the user asked for.
    let pause = app.handle_event(stream_end());
    assert!(pause.contains(&Action::StopSink));
    assert!(!pause.contains(&mute_action(false)));

    // The resume re-affirms the user's mute instead of overriding it.
    let resume = app.handle_event(stream_start());
    assert_eq!(
        resume,
        vec![
            Action::UpdateState(PlaybackState::Playing),
            Action::EnsureUiForeground,
            Action::ResetOutputVolume,
            Action::ReportPlayerState(true),
        ]
    );
    assert!(
        !resume.contains(&mute_action(false)),
        "a stream start must not lift a user mute"
    );

    // A new track may start while the player is already in the playing state.
    let track_change = app.handle_event(stream_start());
    assert_eq!(
        track_change,
        vec![
            Action::UpdateState(PlaybackState::Playing),
            Action::ResetOutputVolume,
            Action::ReportPlayerState(true),
        ]
    );
    assert!(
        !track_change.contains(&Action::EnsureUiForeground),
        "a track change must not bring an already visible UI to the foreground again"
    );
    assert!(
        !track_change.contains(&mute_action(false)),
        "a track change must not override the user's mute"
    );
    let state = app.shared_state();
    let state = state.read().expect("state lock");
    assert_eq!(state.state, PlaybackState::Playing);
    assert!(state.muted);
}

#[test]
fn a_user_mute_survives_a_pause_stop() {
    let (mut app, _tv) = test_app();
    assert!(!app.handle_external_volume(Some(30), false, None));
    start_playback(&mut app);

    app.handle_event(mute_command(true));

    let pause = app.handle_event(stream_end());
    assert_eq!(
        pause,
        vec![
            Action::FlushSink,
            Action::StopSink,
            Action::UpdateState(PlaybackState::Paused),
        ],
        "the pause path is the same whether or not the TV is muted"
    );
    assert!(app.shared_state().read().expect("state lock").muted);

    let resume = app.handle_event(stream_start());
    assert_eq!(
        resume,
        vec![
            Action::UpdateState(PlaybackState::Playing),
            Action::EnsureUiForeground,
            Action::ResetOutputVolume,
            Action::ReportPlayerState(true),
        ]
    );
    assert!(
        !resume.contains(&mute_action(false)),
        "the user's mute must outlive the pause"
    );
    let state = app.shared_state();
    let state = state.read().expect("state lock");
    assert!(state.muted);
}

#[test]
fn disconnect_while_idle_does_not_mute_the_tv() {
    let (mut app, tv) = test_app();

    let actions = app.handle_event(PlaybackEvent::Disconnected {
        reason: "test disconnected".to_owned(),
        retry_in: Duration::from_secs(1),
    });

    assert!(!actions.contains(&mute_action(true)));
    assert!(
        actions.contains(&Action::StopSink),
        "the stop is unconditional; with no children it is a no-op"
    );
    assert!(
        tv.calls().is_empty(),
        "an idle disconnect must not touch TV mute"
    );
    assert!(!app.shared_state().read().expect("state lock").muted);
}

#[tokio::test]
async fn disconnect_while_paused_does_not_mute_the_tv() {
    let (mut app, tv) = test_app();
    start_playback(&mut app);
    let pause = app.handle_event(stream_end());
    app.execute_actions(pause).await.expect("actions execute");
    assert!(tv.calls().is_empty(), "the pause did not touch the TV");

    let disconnect = app.handle_event(PlaybackEvent::Disconnected {
        reason: "test disconnected".to_owned(),
        retry_in: Duration::from_secs(1),
    });
    app.execute_actions(disconnect)
        .await
        .expect("actions execute");

    assert!(
        tv.calls().is_empty(),
        "a Music Assistant restart while paused must not mute the TV"
    );
    assert!(!app.shared_state().read().expect("state lock").muted);
}

#[test]
fn disconnect_while_playing_stops_the_sink_without_muting_the_tv() {
    let (mut app, _tv) = test_app();
    start_playback(&mut app);

    let disconnect = app.handle_event(PlaybackEvent::Disconnected {
        reason: "test disconnected".to_owned(),
        retry_in: Duration::from_secs(1),
    });
    assert_eq!(
        disconnect,
        vec![
            Action::FlushSink,
            Action::StopSink,
            Action::UpdateState(PlaybackState::Connecting),
            Action::Reconnect {
                delay: Duration::from_secs(1)
            },
        ],
        "the stop discards the tail; no mute command is involved"
    );
    assert!(
        !app.shared_state().read().expect("state lock").muted,
        "a Music Assistant restart must not leave the TV muted"
    );
    assert_eq!(
        app.shared_state().read().expect("state lock").state,
        PlaybackState::Connecting,
        "the client retries on its own, so the UI shows 'connecting' first"
    );
}

#[test]
fn a_fatal_disconnect_reports_the_clients_own_delay() {
    let (mut app, _tv) = test_app();
    start_playback(&mut app);

    // A sink failure ends the connection for good; the client reports no retry delay.
    let disconnect = app.handle_event(PlaybackEvent::Disconnected {
        reason: "the audio sink failed".to_owned(),
        retry_in: Duration::ZERO,
    });

    assert_eq!(
        disconnect.last(),
        Some(&Action::Reconnect {
            delay: Duration::ZERO
        })
    );
}

#[test]
fn resume_after_a_disconnect_reopens_the_pipeline_without_a_mute_command() {
    let (mut app, _tv) = test_app();
    start_playback(&mut app);
    app.handle_event(PlaybackEvent::Disconnected {
        reason: "test disconnected".to_owned(),
        retry_in: Duration::from_secs(1),
    });

    let resume = app.handle_event(stream_start());
    assert!(
        !resume.contains(&mute_action(false)) && !resume.contains(&mute_action(true)),
        "a resume after a disconnect must not send any mute command"
    );
}

#[test]
fn remote_tv_mute_is_recorded_reported_and_survives_a_stream_start() {
    let (mut app, _tv) = test_app();
    start_playback(&mut app);

    // The viewer pressed mute on the remote: recorded, and reported to MA while playing.
    assert!(
        app.handle_external_volume(Some(30), true, None),
        "a playing player reports the external mute to MA"
    );
    assert!(app.shared_state().read().expect("state lock").muted);

    let start = app.handle_event(stream_start());
    assert!(
        !start.contains(&mute_action(false)),
        "an external mute is user intent and must survive stream starts"
    );
    assert_eq!(
        start,
        vec![
            Action::UpdateState(PlaybackState::Playing),
            Action::ResetOutputVolume,
            Action::ReportPlayerState(true),
        ],
        "the stream start re-affirms the TV's real mute state to MA"
    );
    assert!(app.shared_state().read().expect("state lock").muted);
}

#[test]
fn initial_tv_mute_survives_a_stream_start() {
    let (app, _tv) = test_app();
    let mut app = app.with_tv_volume(Some(20), true, None);

    let start = app.handle_event(stream_start());
    assert!(
        !start.contains(&mute_action(false)),
        "a TV that was already muted must stay muted when playback starts"
    );
    let state = app.shared_state();
    let state = state.read().expect("state lock");
    assert_eq!(state.volume, Some(20));
    assert!(state.muted);
}

#[test]
fn stream_clear_restarts_the_sink_and_keeps_playing() {
    let (mut app, _tv) = test_app();
    app.handle_event(stream_start());

    let actions = app.handle_event(stream_clear());

    // The restarted sink re-primes the decoder with the stream's cached FLAC header itself.
    assert_eq!(actions, vec![Action::RestartSink]);
    assert_eq!(
        app.shared_state().read().expect("state lock").state,
        PlaybackState::Playing
    );
}

#[test]
fn metadata_and_controller_state_update_the_shared_app_state() {
    let (mut app, _tv) = test_app();

    assert!(app
        .handle_event(track("Bohemian Rhapsody", "Queen", Some(120_000)))
        .is_empty());
    assert!(app.handle_event(PlaybackEvent::ControllerState).is_empty());

    let state = app.shared_state();
    let state = state.read().expect("state lock");
    assert_eq!(state.title.as_deref(), Some("Bohemian Rhapsody"));
    assert_eq!(state.artist.as_deref(), Some("Queen"));
    assert_eq!(state.album.as_deref(), Some("Test Album"));
    assert_eq!(
        state.artwork_url.as_deref(),
        Some("http://198.51.100.20:9000/artwork/abc123")
    );
    assert_eq!(state.progress_ms, Some(120_000));
    assert_eq!(state.duration_ms, Some(355_000));
    assert_eq!(state.playback_speed, Some(1000));
    assert_eq!(state.metadata_revision, 1);
    // MA's controller state is not authoritative for the TV volume; only Luna reports it.
    assert_eq!(state.volume, None);
    assert!(!state.muted);
    assert_eq!(state.server, "ma.test:8927");
    assert_eq!(state.player_name, "Test TV");
}

#[test]
fn empty_metadata_text_is_stored_as_absent() {
    let (mut app, _tv) = test_app();
    app.handle_event(track("Song", "Artist", Some(0)));

    app.handle_event(PlaybackEvent::Track {
        title: String::new(),
        artist: String::new(),
        album: String::new(),
        artwork_url: String::new(),
        progress_ms: None,
        duration_ms: None,
        playback_speed: 1_000,
    });

    let state = app.shared_state();
    let state = state.read().expect("state lock");
    assert_eq!(state.title, None);
    assert_eq!(state.artist, None);
    assert_eq!(state.album, None);
    assert_eq!(state.artwork_url, None);
    assert_eq!(state.progress_ms, None);
    assert_eq!(state.duration_ms, None);
}

#[test]
fn the_track_event_forwards_the_reported_playback_speed() {
    let (mut app, _tv) = test_app();

    app.handle_event(PlaybackEvent::Track {
        title: "Half speed".to_owned(),
        artist: "Artist".to_owned(),
        album: String::new(),
        artwork_url: String::new(),
        progress_ms: Some(1_000),
        duration_ms: Some(300_000),
        playback_speed: 500,
    });

    assert_eq!(
        app.shared_state()
            .read()
            .expect("state lock")
            .playback_speed,
        Some(500)
    );
}

#[test]
fn the_track_event_maps_progress_into_the_daemon_view() {
    let (mut app, _tv) = test_app();
    let mut progress = TrackProgress::default();
    progress.position_ms = Some(120_000);
    progress.duration_ms = Some(355_000);
    progress.speed_permille = 500;
    let event = Event::Track {
        title: "Half speed".to_owned(),
        artist: "Artist".to_owned(),
        album: "Album".to_owned(),
        album_artist: String::new(),
        artwork_url: String::new(),
        year: None,
        track: None,
        timestamp_us: 0,
        progress,
    };

    app.handle_event(event.into());

    let state = app.shared_state();
    let state = state.read().expect("state lock");
    assert_eq!(state.progress_ms, Some(120_000));
    assert_eq!(state.duration_ms, Some(355_000));
    assert_eq!(state.playback_speed, Some(500));
}

#[test]
fn metadata_event_increments_the_revision_even_when_progress_is_unchanged() {
    let (mut app, _tv) = test_app();

    app.handle_event(track("Repeat", "Artist", Some(0)));
    let first = app.shared_state().read().expect("state lock").clone();
    assert_eq!(first.metadata_revision, 1);
    assert_eq!(first.progress_ms, Some(0));

    app.handle_event(track("Repeat", "Artist", Some(0)));
    let second = app.shared_state().read().expect("state lock").clone();
    assert_eq!(second.metadata_revision, 2);
    assert_eq!(second.progress_ms, Some(0));
}

#[test]
fn track_cleared_removes_the_metadata_and_keeps_playback_and_artwork() {
    let (mut app, _tv) = test_app();
    start_playback(&mut app);
    app.handle_event(PlaybackEvent::Artwork {
        channel: 0,
        image: Some(ArtworkImage {
            format: ImageFormat::Jpeg,
            data: vec![0xff, 0xd8],
        }),
    });
    app.handle_event(track("Song", "Artist", Some(1_000)));

    app.handle_event(Event::TrackCleared.into());

    let state = app.shared_state();
    let state = state.read().expect("state lock");
    assert_eq!(state.title, None);
    assert_eq!(state.artist, None);
    assert_eq!(state.album, None);
    assert_eq!(state.artwork_url, None);
    assert_eq!(state.progress_ms, None);
    assert_eq!(state.duration_ms, None);
    assert_eq!(state.playback_speed, None);
    assert_eq!(state.metadata_revision, 2);
    assert_eq!(state.state, PlaybackState::Playing);
    assert!(
        state.artwork.is_some(),
        "the artwork role has its own lifecycle"
    );
}

#[test]
fn the_artist_image_has_its_own_channel_and_revision() {
    let (mut app, _tv) = test_app();
    let album = ArtworkImage {
        format: ImageFormat::Jpeg,
        data: vec![0xff, 0xd8, 0x0a],
    };
    let artist = ArtworkImage {
        format: ImageFormat::Jpeg,
        data: vec![0xff, 0xd8, 0x0b],
    };
    app.handle_event(PlaybackEvent::Artwork {
        channel: 1,
        image: Some(artist.clone()),
    });
    {
        let state = app.shared_state();
        let state = state.read().expect("state lock");
        assert_eq!(
            state
                .artist_artwork
                .as_ref()
                .map(|image| image.data.clone()),
            Some(artist.data.clone())
        );
        assert_eq!(state.artist_artwork_revision, 1);
        assert!(state.artwork.is_none(), "the album is untouched");
        assert_eq!(state.artwork_revision, 0);
    }
    app.handle_event(PlaybackEvent::Artwork {
        channel: 0,
        image: Some(album.clone()),
    });
    {
        let state = app.shared_state();
        let state = state.read().expect("state lock");
        assert_eq!(state.artwork_revision, 1);
        assert_eq!(state.artist_artwork_revision, 1, "the artist is untouched");
        assert_eq!(
            state
                .artist_artwork
                .as_ref()
                .map(|image| image.data.clone()),
            Some(artist.data.clone())
        );
    }
    app.handle_event(PlaybackEvent::Artwork {
        channel: 1,
        image: None,
    });
    let state = app.shared_state();
    let state = state.read().expect("state lock");
    assert!(state.artist_artwork.is_none());
    assert_eq!(state.artist_artwork_revision, 2, "a clear is a change too");
    assert!(state.artwork.is_some());
}

#[test]
fn artwork_replaces_and_clears_its_channel_by_revision() {
    let (mut app, _tv) = test_app();
    let first = ArtworkImage {
        format: ImageFormat::Jpeg,
        data: vec![0xff, 0xd8, 0x01],
    };
    let second = ArtworkImage {
        format: ImageFormat::Jpeg,
        data: vec![0xff, 0xd8, 0x02],
    };

    app.handle_event(
        Event::Artwork {
            channel: 0,
            image: Some(first.clone()),
        }
        .into(),
    );
    {
        let state = app.shared_state();
        let state = state.read().expect("state lock");
        assert_eq!(
            state.artwork.as_ref().map(|image| image.data.clone()),
            Some(first.data.clone())
        );
        assert_eq!(state.artwork_revision, 1);
        assert_eq!(state.title, None, "artwork does not require metadata");
    }

    app.handle_event(PlaybackEvent::Artwork {
        channel: 2,
        image: Some(second.clone()),
    });
    {
        let state = app.shared_state();
        let state = state.read().expect("state lock");
        assert_eq!(
            state.artwork.as_ref().map(|image| image.data.clone()),
            Some(first.data.clone()),
            "a channel we did not advertise changes neither the image nor the revision"
        );
        assert_eq!(state.artwork_revision, 1);
        assert_eq!(state.artist_artwork_revision, 0);
    }

    app.handle_event(PlaybackEvent::Artwork {
        channel: 0,
        image: Some(second.clone()),
    });
    {
        let state = app.shared_state();
        let state = state.read().expect("state lock");
        assert_eq!(
            state.artwork.as_ref().map(|image| image.data.clone()),
            Some(second.data.clone())
        );
        assert_eq!(state.artwork_revision, 2);
    }
    app.handle_event(PlaybackEvent::Artwork {
        channel: 0,
        image: None,
    });
    {
        let state = app.shared_state();
        let state = state.read().expect("state lock");
        assert!(state.artwork.is_none());
        assert_eq!(state.artwork_revision, 3);
    }

    app.handle_event(
        Event::Artwork {
            channel: 0,
            image: Some(first.clone()),
        }
        .into(),
    );
    {
        let state = app.shared_state();
        let state = state.read().expect("state lock");
        assert_eq!(
            state.artwork.as_ref().map(|image| image.data.clone()),
            Some(first.data.clone()),
            "an image after a clear shows again"
        );
        assert_eq!(state.artwork_revision, 4);
    }
}

#[test]
fn color_events_store_and_clear_the_palette() {
    let (mut app, _tv) = test_app();
    let mut scheme = ColorScheme::default();
    scheme.primary = Some([1, 2, 3]);
    scheme.accent = Some([4, 5, 6]);

    app.handle_event(Event::Color(scheme).into());

    let state = app.shared_state();
    let state = state.read().expect("state lock");
    assert_eq!(
        state.color,
        Some(ThemeColors {
            primary: Some([1, 2, 3]),
            accent: Some([4, 5, 6]),
            ..ThemeColors::default()
        })
    );
    drop(state);

    app.handle_event(Event::ColorCleared.into());
    assert_eq!(app.shared_state().read().expect("state lock").color, None);
}

#[tokio::test]
async fn ma_mute_and_unmute_only_set_the_tv_mute() {
    let (mut app, tv) = test_app();

    for muted in [true, false] {
        let actions = app.handle_event(mute_command(muted));
        assert_eq!(
            actions,
            vec![Action::SetMuted {
                muted,
                previous: !muted
            }]
        );
        app.execute_actions(actions)
            .await
            .expect("mute action executes");
    }

    assert_eq!(tv.calls(), vec![TvCall::Muted(true), TvCall::Muted(false)]);
}

#[tokio::test]
async fn ma_volume_command_changes_nothing_and_is_answered() {
    let (mut app, tv) = test_app();

    // Before and after the first TV snapshot alike: nothing is written, MA is answered.
    let before = app.handle_event(volume_command());
    assert!(!app.handle_external_volume(Some(9), false, None));
    let after = app.handle_event(volume_command());

    assert_eq!(before, vec![Action::ReportPlayerState(false)]);
    assert_eq!(after, vec![Action::ReportPlayerState(false)]);
    app.execute_actions(after)
        .await
        .expect("report dispatch is a no-op without a connection");
    assert!(tv.calls().is_empty());
    assert_eq!(
        app.shared_state().read().expect("state lock").volume,
        Some(9)
    );
}

#[tokio::test]
async fn a_stream_start_resets_the_output_without_any_tv_snapshot() {
    let (mut app, tv) = test_app();

    let actions = app.handle_event(stream_start());
    assert!(actions.contains(&Action::ResetOutputVolume));
    app.execute_actions(vec![Action::ResetOutputVolume])
        .await
        .expect("reset executes");

    assert_eq!(tv.calls(), vec![TvCall::ResetOutput]);
}

#[test]
fn music_assistant_is_told_full_volume() {
    assert_eq!(app::MA_VOLUME, 100);
}

#[test]
fn ma_mute_is_applied_and_updates_the_mute_state() {
    let (mut app, _tv) = test_app();
    assert!(!app.handle_external_volume(Some(30), false, None));

    let actions = app.handle_event(mute_command(true));

    assert_eq!(actions, vec![mute_action(true)]);
    let state = app.shared_state();
    let state = state.read().expect("state lock");
    assert_eq!(state.volume, Some(30));
    assert!(state.muted);
}

#[tokio::test]
async fn a_player_state_report_does_not_touch_the_tv() {
    let (mut app, tv) = test_app();
    start_playback(&mut app);

    // The report is a statement about the output, so dispatching it must not re-set the TV
    // (which would flash the volume OSD on every stream start).
    app.execute_actions(vec![Action::ReportPlayerState(false)])
        .await
        .expect("report dispatch is a no-op without a connection");

    assert!(tv.calls().is_empty(), "a report must not re-set the TV");
}

#[tokio::test]
async fn a_failing_tv_mute_does_not_abort_the_disconnect_cleanup() {
    let tv = FailingMuteTvControl::default();
    let calls = Arc::clone(&tv.calls);
    let mut app = App::new(test_config(), Box::new(tv));
    start_playback(&mut app);
    let mut actions = app.handle_event(PlaybackEvent::Disconnected {
        reason: "test disconnected".to_owned(),
        retry_in: Duration::from_secs(1),
    });
    // A failing TV call is injected in front of the sink cleanup; this sentinel after it makes
    // continued dispatch observable without starting real processes. The old short-circuit
    // returned before cleanup and never reached it.
    actions.insert(0, mute_action(true));
    actions.push(Action::ResetOutputVolume);

    let error = app
        .execute_actions(actions)
        .await
        .expect_err("the TV error is returned after cleanup");

    assert!(error.to_string().contains("injected mute failure"));
    assert_eq!(
        calls.lock().expect("failing fake TV lock").as_slice(),
        &[TvCall::Muted(true), TvCall::ResetOutput]
    );
    assert_eq!(
        app.shared_state().read().expect("state lock").state,
        PlaybackState::Connecting
    );
}

#[tokio::test]
async fn a_failed_mute_command_restores_and_reports_the_previous_state() {
    // (state before, command): a mute, an unmute and a repeated mute.
    for (before, command) in [(false, true), (true, false), (true, true)] {
        let mut app = App::new(test_config(), Box::new(FailingMuteTvControl::default()));
        app.handle_external_volume(Some(30), before, None);
        start_playback(&mut app);
        let actions = app.handle_event(mute_command(command));

        let report = app.apply_actions(actions).await;

        assert_eq!(report, Some(before), "{before} -> {command}");
        assert_eq!(app.shared_state().read().expect("state lock").muted, before);
        assert!(
            app.handle_external_volume(Some(30), !before, None),
            "a later remote change is still reported"
        );
    }
}

#[tokio::test]
async fn a_successful_mute_command_needs_no_report() {
    let (mut app, _tv) = test_app();
    let actions = app.handle_event(mute_command(true));

    assert_eq!(app.apply_actions(actions).await, None);
    assert!(app.shared_state().read().expect("state lock").muted);
}

#[test]
fn only_a_mute_change_is_sent_to_ma_while_playing() {
    let (mut app, _tv) = test_app();
    assert!(!app.handle_external_volume(Some(30), false, None));
    start_playback(&mut app);

    assert!(
        !app.handle_external_volume(Some(63), false, None),
        "a level is not sent"
    );
    assert!(
        app.handle_external_volume(Some(63), true, None),
        "a remote mute is sent"
    );
    assert!(
        !app.handle_external_volume(Some(12), true, None),
        "nor is a muted level"
    );

    let state = app.shared_state();
    let state = state.read().expect("state lock");
    assert_eq!(state.volume, Some(12));
    assert!(state.muted);
}

#[test]
fn external_volume_while_idle_updates_state_without_ma_report() {
    let (mut app, _tv) = test_app();

    assert!(!app.handle_external_volume(Some(9), false, None));

    let state = app.shared_state();
    let state = state.read().expect("state lock");
    assert_eq!(state.volume, Some(9));
    assert!(!state.muted);
}

#[test]
fn external_volume_while_paused_updates_state_without_ma_report() {
    let (mut app, _tv) = test_app();
    start_playback(&mut app);
    app.handle_event(stream_end());

    assert!(!app.handle_external_volume(Some(12), true, None));

    let state = app.shared_state();
    let state = state.read().expect("state lock");
    assert_eq!(state.volume, Some(12));
    assert!(state.muted, "the TV's latest mute state is still recorded");
}

#[derive(Clone, Default)]
struct PlaybackGateTvControl {
    playing: Arc<Mutex<Vec<bool>>>,
}

impl TvControl for PlaybackGateTvControl {
    fn set_muted(&self, _muted: bool) -> Result<()> {
        Ok(())
    }

    fn reset_output_volume(&self) -> Result<()> {
        Ok(())
    }

    fn set_playing(&self, playing: bool) -> Result<()> {
        self.playing
            .lock()
            .expect("playing gate lock")
            .push(playing);
        Ok(())
    }
}

#[tokio::test]
async fn playback_state_actions_drive_the_tv_external_reporting_gate() {
    let tv = PlaybackGateTvControl::default();
    let playing = Arc::clone(&tv.playing);
    let mut app = App::new(test_config(), Box::new(tv));

    app.execute_actions(vec![
        Action::UpdateState(PlaybackState::Playing),
        Action::UpdateState(PlaybackState::Paused),
    ])
    .await
    .expect("state actions execute");

    assert_eq!(
        playing.lock().expect("playing gate lock").as_slice(),
        &[true, false]
    );
}

#[derive(Clone, Default)]
struct AutoOpenTvControl {
    foreground_calls: Arc<Mutex<usize>>,
    fail: bool,
}

impl AutoOpenTvControl {
    fn calls(&self) -> usize {
        *self.foreground_calls.lock().expect("auto-open fake lock")
    }
}

impl TvControl for AutoOpenTvControl {
    fn set_muted(&self, _muted: bool) -> Result<()> {
        Ok(())
    }

    fn reset_output_volume(&self) -> Result<()> {
        Ok(())
    }

    fn ensure_ui_foreground(&self) -> Result<()> {
        *self.foreground_calls.lock().expect("auto-open fake lock") += 1;
        if self.fail {
            return Err(anyhow!("injected auto-open failure"));
        }
        Ok(())
    }
}

fn auto_open_app(config: Config) -> (App, AutoOpenTvControl) {
    let tv = AutoOpenTvControl::default();
    let app = App::new(config, Box::new(tv.clone()));
    (app, tv)
}

#[tokio::test]
async fn auto_open_runs_once_per_playback_start() {
    let (mut app, tv) = auto_open_app(test_config());
    // Paused is a non-playing state; the next stream start is a playback start.
    app.handle_event(stream_end());

    let start = app.handle_event(stream_start());
    assert_eq!(
        start
            .iter()
            .filter(|action| **action == Action::EnsureUiForeground)
            .count(),
        1
    );
    app.execute_actions(start).await.expect("actions execute");
    assert_eq!(tv.calls(), 1);

    // A second stream/start while already playing is a track change, not a playback start.
    let track_change = app.handle_event(stream_start());
    assert!(!track_change.contains(&Action::EnsureUiForeground));
    app.execute_actions(track_change)
        .await
        .expect("actions execute");
    assert_eq!(tv.calls(), 1, "a track change must not auto-open again");
}

#[tokio::test]
async fn auto_open_is_skipped_when_disabled() {
    let mut config = test_config();
    config.auto_open = false;
    let (mut app, tv) = auto_open_app(config);
    app.handle_event(stream_end());

    let start = app.handle_event(stream_start());

    assert!(!start.contains(&Action::EnsureUiForeground));
    app.execute_actions(start).await.expect("actions execute");
    assert_eq!(tv.calls(), 0, "auto_open: false must not touch the TV");
}

#[tokio::test]
async fn auto_open_failure_does_not_stop_playback() {
    let mut config = test_config();
    config.auto_open = true;
    let tv = AutoOpenTvControl {
        fail: true,
        ..AutoOpenTvControl::default()
    };
    let mut app = App::new(config, Box::new(tv.clone()));

    let start = app.handle_event(stream_start());
    app.execute_actions(start)
        .await
        .expect("an auto-open failure must never propagate");

    assert_eq!(tv.calls(), 1, "the failure must not be retried");
    assert_eq!(
        app.shared_state().read().expect("state lock").state,
        PlaybackState::Playing
    );
}

#[test]
fn client_events_become_the_daemon_events_with_their_data() {
    use std::time::Duration;
    let cases = [
        (
            Event::Connected {
                server_id: "server-1".to_owned(),
                encrypted: true,
            },
            PlaybackEvent::Connected {
                server_id: "server-1".to_owned(),
                encrypted: true,
            },
        ),
        (
            Event::StreamEnd {
                reason: StreamEndReason::RoleRemoved,
            },
            PlaybackEvent::StreamEnd {
                reason: StreamEndReason::RoleRemoved,
            },
        ),
        (
            Event::StreamClear {
                from_timestamp: Some(42),
            },
            PlaybackEvent::StreamClear {
                from_timestamp: Some(42),
            },
        ),
        (
            Event::LateAudio {
                late_by: Duration::from_millis(30),
                dropped: 7,
            },
            PlaybackEvent::LateAudio {
                late_by: Duration::from_millis(30),
                dropped: 7,
            },
        ),
        (
            Event::State(syncspin_client::PlaybackState::default()),
            PlaybackEvent::ControllerState,
        ),
        (
            Event::Volume {
                requested: 10,
                applied: 100,
                muted: Some(true),
            },
            PlaybackEvent::Volume { muted: Some(true) },
        ),
        (
            Event::Volume {
                requested: 10,
                applied: 100,
                muted: None,
            },
            PlaybackEvent::Volume { muted: None },
        ),
        (
            Event::OutputDelay {
                requested: 250,
                applied: 200,
            },
            PlaybackEvent::OutputDelay {
                requested: 250,
                applied: 200,
            },
        ),
        (
            Event::Disconnected {
                reason: "closed".to_owned(),
                retry_in: Duration::from_secs(3),
            },
            PlaybackEvent::Disconnected {
                reason: "closed".to_owned(),
                retry_in: Duration::from_secs(3),
            },
        ),
    ];
    for (event, expected) in cases {
        let shown = format!("{event:?}");
        assert_eq!(PlaybackEvent::from(event), expected, "{shown}");
    }
}

#[test]
fn a_connection_makes_playback_idle() {
    let (mut app, _tv) = test_app();
    app.handle_event(stream_start());
    assert_eq!(
        app.shared_state().read().expect("state lock").state,
        PlaybackState::Playing
    );

    app.connection_established();

    assert_eq!(
        app.shared_state().read().expect("state lock").state,
        PlaybackState::Idle
    );
}

#[test]
fn a_stream_start_ends_the_wait_for_a_seek() {
    let (mut app, _tv) = test_app();
    app.shared_state().write().expect("state lock").seeking = true;

    app.handle_event(stream_start());

    assert!(!app.shared_state().read().expect("state lock").seeking);
}

fn track_with_art(title: &str, url: &str) -> PlaybackEvent {
    PlaybackEvent::Track {
        title: title.to_owned(),
        artist: "Test Artist".to_owned(),
        album: "Test Album".to_owned(),
        artwork_url: url.to_owned(),
        progress_ms: Some(0),
        duration_ms: Some(200_000),
        playback_speed: 1_000,
    }
}

fn cover() -> PlaybackEvent {
    PlaybackEvent::Artwork {
        channel: 0,
        image: Some(ArtworkImage {
            format: ImageFormat::Jpeg,
            data: vec![1, 2, 3],
        }),
    }
}

fn bound(app: &App) -> u64 {
    app.shared_state()
        .read()
        .expect("state lock")
        .artwork_bound_revision
}

#[test]
fn the_artwork_binds_to_the_metadata_it_arrived_with_whichever_came_first() {
    let (mut app, _tv) = test_app();
    // Cover before the metadata with the new url (Music Assistant's usual order).
    app.handle_event(cover());
    app.handle_event(track_with_art("One", "http://198.51.100.20/a"));
    assert_eq!(bound(&app), 1, "the cover that came before the title");
    // A metadata resend with the same url keeps the binding.
    app.handle_event(track_with_art("One", "http://198.51.100.20/a"));
    assert_eq!(bound(&app), 1);
    // Metadata first, cover after: the new url has no cover yet, then it gets this one.
    app.handle_event(track_with_art("Two", "http://198.51.100.20/b"));
    assert_eq!(bound(&app), 0, "no cover of the new track has arrived");
    app.handle_event(cover());
    assert_eq!(bound(&app), 2);
    // A cover that arrives with nothing waiting is held for the next new url, not bound now.
    app.handle_event(cover());
    assert_eq!(bound(&app), 2);
    app.handle_event(track_with_art("Three", "http://198.51.100.20/c"));
    assert_eq!(bound(&app), 3);
}

#[test]
fn a_cleared_cover_binds_nothing_and_does_not_take_the_next_covers_place() {
    let (mut app, _tv) = test_app();
    app.handle_event(cover());
    app.handle_event(PlaybackEvent::Artwork {
        channel: 0,
        image: None,
    });
    app.handle_event(track_with_art("One", "http://198.51.100.20/a"));
    assert_eq!(bound(&app), 0, "the clear is no cover of this title");
    app.handle_event(cover());
    assert_eq!(bound(&app), 3, "the cover that came after the clear");
}

fn cleared() -> PlaybackEvent {
    PlaybackEvent::Artwork {
        channel: 0,
        image: None,
    }
}

#[test]
fn a_cleared_cover_then_an_image_before_the_new_metadata_binds_to_that_metadata() {
    let (mut app, _tv) = test_app();
    app.handle_event(cover());
    app.handle_event(track_with_art("One", "http://198.51.100.20/a"));
    // The server clears the cover and sends the next one before the next title.
    app.handle_event(cleared());
    app.handle_event(cover());
    app.handle_event(track_with_art("Two", "http://198.51.100.20/b"));
    assert_eq!(bound(&app), 3, "the image that came before the metadata");
    // Nothing is awaited any more: the next image waits for the next new url, it is not bound
    // to the title it follows.
    app.handle_event(cover());
    assert_eq!(bound(&app), 3);
    app.handle_event(track_with_art("Three", "http://198.51.100.20/c"));
    assert_eq!(
        bound(&app),
        4,
        "the second image binds to the second metadata"
    );
}

#[test]
fn a_cleared_cover_then_the_metadata_then_the_image_binds_as_before() {
    let (mut app, _tv) = test_app();
    app.handle_event(cover());
    app.handle_event(track_with_art("One", "http://198.51.100.20/a"));
    app.handle_event(cleared());
    app.handle_event(track_with_art("Two", "http://198.51.100.20/b"));
    assert_eq!(bound(&app), 0, "no image of this title yet");
    app.handle_event(cover());
    assert_eq!(bound(&app), 3);
}

#[test]
fn an_image_a_metadata_waited_for_is_not_the_next_metadatas_image() {
    let (mut app, _tv) = test_app();
    app.handle_event(track_with_art("Two", "http://198.51.100.20/b"));
    app.handle_event(cover());
    assert_eq!(bound(&app), 1);
    // The next title has no image yet: the previous one's must not be bound to it.
    app.handle_event(track_with_art("Three", "http://198.51.100.20/c"));
    assert_eq!(bound(&app), 0);
    app.handle_event(cover());
    assert_eq!(bound(&app), 2);
}

#[test]
fn the_status_does_not_show_the_artwork_bookkeeping() {
    let (app, _tv) = test_app();
    let json = serde_json::to_value(&*app.shared_state().read().expect("state lock")).unwrap();
    let keys: Vec<&String> = json.as_object().unwrap().keys().collect();
    assert!(
        !keys
            .iter()
            .any(|k| k.contains("awaited") || k.contains("pending")),
        "{keys:?}"
    );
}

#[test]
fn a_level_after_an_unknown_level_is_shown_again_with_the_scenario_of_each() {
    let (mut app, _tv) = test_app();
    let route = Some("mastervolume_ext_speaker_urcu_oss".to_owned());
    let speakers = Some("mastervolume_tv_speaker".to_owned());

    app.handle_external_volume(Some(30), false, speakers.clone());
    {
        let state = app.shared_state();
        let state = state.read().expect("state lock");
        assert_eq!(state.volume, Some(30));
        assert_eq!(state.volume_scenario, speakers);
    }
    app.handle_external_volume(None, false, route.clone());
    {
        let state = app.shared_state();
        let state = state.read().expect("state lock");
        assert_eq!(state.volume, None, "the old level is not true any more");
        assert_eq!(state.volume_scenario, route);
    }
    app.handle_external_volume(Some(20), false, speakers.clone());
    let state = app.shared_state();
    let state = state.read().expect("state lock");
    assert_eq!(state.volume, Some(20));
    assert_eq!(state.volume_scenario, speakers);
}

#[test]
fn a_mute_that_comes_without_a_level_is_still_sent_to_ma_while_playing() {
    let (mut app, _tv) = test_app();
    app.handle_external_volume(
        None,
        false,
        Some("mastervolume_ext_speaker_urcu_oss".to_owned()),
    );
    start_playback(&mut app);

    assert!(
        app.handle_external_volume(
            None,
            true,
            Some("mastervolume_ext_speaker_urcu_oss".to_owned())
        ),
        "a remote mute is sent although the level is unknown"
    );
    assert!(app.shared_state().read().expect("state lock").muted);
}

#[test]
fn the_status_names_the_scenario_and_has_a_null_level_until_one_is_read() {
    let (mut app, _tv) = test_app();
    let status =
        |app: &App| serde_json::to_value(&*app.shared_state().read().expect("state lock")).unwrap();
    let before = status(&app);
    assert!(before["volume"].is_null());
    assert!(before["volume_scenario"].is_null());

    app.handle_external_volume(
        None,
        false,
        Some("mastervolume_ext_speaker_urcu_oss".to_owned()),
    );
    let after = status(&app);
    assert!(after["volume"].is_null());
    assert_eq!(
        after["volume_scenario"],
        "mastervolume_ext_speaker_urcu_oss"
    );
}
