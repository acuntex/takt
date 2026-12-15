//! The daemon's `/api/status` document, as far as the screen needs it.

use serde::Deserialize;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    #[default]
    Idle,
    Connecting,
    Playing,
    Paused,
    Error,
}

/// The palette the server derived from the audio, as `[R, G, B]`; a missing color is `None`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Colors {
    pub background_dark: Option<[u8; 3]>,
    pub background_light: Option<[u8; 3]>,
    pub primary: Option<[u8; 3]>,
    pub accent: Option<[u8; 3]>,
    pub on_dark: Option<[u8; 3]>,
    pub on_light: Option<[u8; 3]>,
}

impl Colors {
    /// No color at all: the server's way to say "nothing" between two songs.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Every field has a default and unknown keys are ignored, so a newer or older daemon still parses.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Status {
    pub state: State,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    /// The url of the image the server describes; the same url is the same image.
    pub artwork_url: Option<String>,
    pub artwork_revision: u64,
    /// The artwork revision that belongs to the current metadata (0: its cover has not arrived);
    /// absent from a daemon that does not say.
    pub artwork_bound_revision: Option<u64>,
    pub color: Option<Colors>,
    pub progress_ms: Option<u64>,
    pub duration_ms: Option<u64>,
    pub playback_speed: Option<u32>,
    pub metadata_revision: u64,
    pub seeking: bool,
    /// The TV's volume on its 0 to 100 scale, when it has reported one.
    pub volume: Option<u8>,
    pub muted: bool,
    pub server: String,
    pub player_name: String,
    pub output_delay_ms: u16,
    /// How strongly the screen reacts to the beat; the default when the daemon does not say.
    pub beat_reaction: crate::react::Intensity,
}

impl Status {
    pub fn parse(json: &str) -> Result<Self, String> {
        serde_json::from_str(json).map_err(|e| format!("status: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = r#"{
        "state": "playing", "title": "Neon Harbour", "artist": "Mara Vell", "album": "Low Tide Radio",
        "artwork_url": null, "artwork_revision": 7,
        "color": {"background_dark": [58, 16, 48], "background_light": null, "primary": [194, 54, 122],
                  "accent": [255, 122, 89], "on_dark": null, "on_light": [30, 8, 20]},
        "progress_ms": 61000, "duration_ms": 227000, "playback_speed": 1000, "metadata_revision": 12,
        "seeking": false, "volume": 23, "muted": false, "server": "192.0.2.10:8927",
        "player_name": "Living Room", "output_delay_ms": 40, "beat_reaction": "lively"
    }"#;

    #[test]
    fn a_full_status_parses() {
        let status = Status::parse(FULL).unwrap();
        assert_eq!(status.state, State::Playing);
        assert_eq!(status.title.as_deref(), Some("Neon Harbour"));
        assert_eq!(status.artwork_revision, 7);
        assert_eq!(status.duration_ms, Some(227_000));
        assert_eq!(status.volume, Some(23));
        assert_eq!(status.output_delay_ms, 40);
        assert_eq!(status.beat_reaction, crate::react::Intensity::Lively);
        let color = status.color.unwrap();
        assert_eq!(color.accent, Some([255, 122, 89]));
        assert_eq!(color.background_light, None);
    }

    #[test]
    fn missing_null_and_unknown_fields_are_fine() {
        let bare = Status::parse(r#"{"state":"idle"}"#).unwrap();
        assert_eq!(
            (bare.state, bare.title, bare.color),
            (State::Idle, None, None)
        );
        let nulls =
            Status::parse(r#"{"state":"paused","color":null,"title":null,"later":{"x":1}}"#);
        assert_eq!(nulls.unwrap().state, State::Paused);
    }

    #[test]
    fn an_unknown_state_is_an_error() {
        assert!(Status::parse(r#"{"state":"dancing"}"#).is_err());
        assert!(Status::parse("not json").is_err());
    }

    #[test]
    fn the_beat_reaction_reads_its_three_names_and_anything_else_is_lively() {
        use crate::react::Intensity;
        let read = |json: &str| Status::parse(json).unwrap().beat_reaction;
        assert_eq!(read(r#"{"beat_reaction":"off"}"#), Intensity::Off);
        assert_eq!(read(r#"{"beat_reaction":"subtle"}"#), Intensity::Subtle);
        assert_eq!(read(r#"{"beat_reaction":"lively"}"#), Intensity::Lively);
        for odd in [r#""loud""#, "3", "null", r#""""#] {
            let json = format!(r#"{{"beat_reaction":{odd}}}"#);
            assert_eq!(read(&json), Intensity::Lively, "{json}");
        }
        assert_eq!(read(r#"{"state":"idle"}"#), Intensity::Lively, "absent");
    }
}
