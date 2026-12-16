//! Shared playback and now-playing state.
//!
//! Task 8 can clone [`SharedAppState`] into its HTTP/SSE handlers without coupling those
//! handlers to the daemon loop. The synchronous lock is only held for short in-memory reads
//! and writes, never across an `.await`.

use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};
use syncspin_client::ArtworkImage;

use crate::config::Config;

/// The colors the server derived from the audio, as `[R, G, B]` triples.
///
/// A color the server did not send is `None`. The field names match the wire; the palette is
/// already flattened, so the timestamp and the role lifecycle stay with the client.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ThemeColors {
    /// Background for dark mode.
    pub background_dark: Option<[u8; 3]>,
    /// Background for light mode.
    pub background_light: Option<[u8; 3]>,
    /// The dominant color.
    pub primary: Option<[u8; 3]>,
    /// A secondary or complementary color.
    pub accent: Option<[u8; 3]>,
    /// A light color for use on dark backgrounds.
    pub on_dark: Option<[u8; 3]>,
    /// A dark color for use on light backgrounds.
    pub on_light: Option<[u8; 3]>,
}

/// High-level daemon/playback lifecycle exposed to the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaybackState {
    Idle,
    Connecting,
    Playing,
    Paused,
    Error,
}

/// Serializable application state consumed by Task 8's status and SSE endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppState {
    pub state: PlaybackState,
    pub title: Option<String>,
    pub artist: Option<String>,
    /// Album title, when the server reports one. Shown as the stage's album chip.
    pub album: Option<String>,
    pub artwork_url: Option<String>,
    /// The most recent artwork image the server delivered on channel 0.
    ///
    /// Skipped in the JSON state: the encoded bytes are served by `GET /api/artwork`, and the
    /// status document only carries [`Self::artwork_revision`]. The image has its own lifecycle,
    /// independent of the metadata role, so a cleared track does not clear it.
    #[serde(skip)]
    pub artwork: Option<Arc<ArtworkImage>>,
    /// Monotonically increasing revision of artwork changes. Bumped for both a new image and a
    /// cleared channel, so the UI can reload the artwork it is showing.
    pub artwork_revision: u64,
    /// The artwork revision that belongs to the current metadata (0 while the cover of the
    /// current track has not arrived). An image binds in arrival order: the one that came since
    /// the previous metadata event binds to the next event with a new artwork url, and one that
    /// arrives after such an event while it waits binds to it; a metadata event with the same url
    /// keeps the binding.
    pub artwork_bound_revision: u64,
    /// An image that arrived with no metadata waiting for it (its revision, 0 for none), and
    /// whether the current metadata waits for its image.
    #[serde(skip)]
    pub artwork_pending: u64,
    #[serde(skip)]
    pub artwork_awaited: bool,
    /// The wait began with a clear, not with a metadata: the image that ends it may be the next
    /// title's, which has not arrived yet.
    #[serde(skip)]
    pub artwork_awaited_by_clear: bool,
    /// The most recent artist image the server delivered on channel 1; served by
    /// `GET /api/artwork/artist`, never part of the status JSON.
    #[serde(skip)]
    pub artist_artwork: Option<Arc<ArtworkImage>>,
    /// Revision of the artist image, bumped for a new image and for a cleared channel.
    pub artist_artwork_revision: u64,
    /// The server's color palette, when it sent one.
    pub color: Option<ThemeColors>,
    /// Track position in milliseconds at the time of the last metadata update.
    pub progress_ms: Option<u64>,
    /// Track duration in milliseconds, when reported by the server.
    pub duration_ms: Option<u64>,
    /// Playback speed per mille (1000 = normal), used to interpolate progress between updates.
    pub playback_speed: Option<u32>,
    /// Monotonically increasing revision of metadata events. A changed revision tells the UI to
    /// re-base progress even when `progress_ms` is numerically unchanged (seek to 0, repeat).
    pub metadata_revision: u64,
    /// A seek this host sent is waiting for its stream.
    ///
    /// The server answers a controller seek by ending the stream and starting a new one; a
    /// cold buffer makes that take seconds, and during the gap the daemon has nothing to say
    /// but "paused". This says why, so the UI can show "Seeking" instead of a lie.
    pub seeking: bool,
    /// TV-master volume on the webOS 0–100 scale. `None` until the TV reports it (initial Luna
    /// snapshot or a later external change). Only the UI and `/api/status` use it: Takt never
    /// writes it, and Music Assistant is told a fixed level.
    pub volume: Option<u8>,
    /// The audio scenario of the TV's last volume reading (for example
    /// `mastervolume_ext_speaker_arc`), so a reader can tell an external speaker, whose level the
    /// TV cannot know, from a level of the TV's own. `None` until a reading names one.
    pub volume_scenario: Option<String>,
    pub muted: bool,
    pub server: String,
    pub player_name: String,
    /// Delay after the TV's audio port, in milliseconds, as configured and currently applied.
    ///
    /// The UI reads it back after every write; zero is the default and means none.
    pub output_delay_ms: u16,
    /// How strongly the native screen reacts to the beat; the app reads it back after every write.
    pub beat_reaction: crate::config::BeatReaction,
}

impl AppState {
    /// Creates the initial idle state, retaining the configured server/player identity.
    pub fn new(config: &Config) -> Self {
        Self {
            state: PlaybackState::Idle,
            title: None,
            artist: None,
            album: None,
            artwork_url: None,
            artwork: None,
            artwork_revision: 0,
            artwork_bound_revision: 0,
            artwork_pending: 0,
            artwork_awaited: false,
            artwork_awaited_by_clear: false,
            artist_artwork: None,
            artist_artwork_revision: 0,
            color: None,
            progress_ms: None,
            duration_ms: None,
            playback_speed: None,
            metadata_revision: 0,
            seeking: false,
            volume: None,
            volume_scenario: None,
            muted: false,
            server: config.server.clone(),
            player_name: config.player_name.clone(),
            output_delay_ms: config.output_delay_ms,
            beat_reaction: config.beat_reaction,
        }
    }
}

/// Thread-safe handle shared by the daemon loop and, later, the HTTP/SSE API.
pub type SharedAppState = Arc<RwLock<AppState>>;

#[cfg(test)]
mod tests {
    use super::*;

    /// The app reads this very file (`app/src/status.rs`): a renamed field fails here or there.
    /// Every value differs from the app's default, so that none can go missing unnoticed.
    #[test]
    fn the_status_serialises_to_the_fixture_the_app_reads() {
        let state = AppState {
            state: PlaybackState::Playing,
            title: Some("Neon Harbour".into()),
            artist: Some("Mara Vell".into()),
            album: Some("Harbour Lights".into()),
            artwork_url: Some("http://192.0.2.10:8095/imageproxy/neon".into()),
            artwork: None,
            artwork_revision: 7,
            artwork_bound_revision: 6,
            artwork_pending: 0,
            artwork_awaited: false,
            artwork_awaited_by_clear: false,
            artist_artwork: None,
            artist_artwork_revision: 3,
            color: Some(ThemeColors {
                background_dark: Some([58, 16, 48]),
                background_light: Some([245, 232, 236]),
                primary: Some([194, 54, 122]),
                accent: Some([255, 122, 89]),
                on_dark: Some([255, 240, 230]),
                on_light: Some([30, 12, 24]),
            }),
            progress_ms: Some(61_000),
            duration_ms: Some(227_000),
            playback_speed: Some(1000),
            metadata_revision: 12,
            seeking: true,
            volume: Some(23),
            volume_scenario: Some("mastervolume_tv_speaker".into()),
            muted: true,
            server: "192.0.2.10:8927".into(),
            player_name: "Living Room".into(),
            output_delay_ms: 40,
            beat_reaction: crate::config::BeatReaction::Subtle,
        };
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/status.json")).unwrap();
        assert_eq!(serde_json::to_value(&state).unwrap(), fixture);
    }
}
