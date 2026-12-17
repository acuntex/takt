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
    /// The audio route of the TV's last volume reading, such as `mastervolume_ext_speaker_arc`.
    pub volume_scenario: Option<String>,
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

    /// The TV's own level. An external speaker (ARC, optical) rules the loudness itself: the TV
    /// cannot know it, whatever number it reports.
    pub fn tv_level(&self) -> Option<u8> {
        let external = self
            .volume_scenario
            .as_deref()
            .is_some_and(|s| s.starts_with("mastervolume_ext_speaker"));
        self.volume.filter(|_| !external)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The daemon serialises exactly this file (`daemon/src/state.rs`): every field of it that the
    /// screen needs must be read, or a renamed key would silently leave its default.
    #[test]
    fn the_fixture_the_daemon_sends_is_read_whole() {
        let status = Status::parse(include_str!("../../daemon/tests/fixtures/status.json"))
            .expect("the daemon's status parses");
        assert_eq!(
            status,
            Status {
                state: State::Playing,
                title: Some("Neon Harbour".into()),
                artist: Some("Mara Vell".into()),
                album: Some("Harbour Lights".into()),
                artwork_url: Some("http://192.0.2.10:8095/imageproxy/neon".into()),
                artwork_revision: 7,
                artwork_bound_revision: Some(6),
                color: Some(Colors {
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
                beat_reaction: crate::react::Intensity::Subtle,
            }
        );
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
