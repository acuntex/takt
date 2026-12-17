//! The music's shared terms: how early frames are taken, the bands asked for and the reaction
//! setting.

use std::time::Duration;

/// How far ahead of `now` the caller takes frames from the queue: the nod starts its dip 120 ms
/// before its beat.
pub const LEAD: Duration = Duration::from_millis(120);

/// How much earlier than their date beats are scheduled, in ms: Music Assistant dates them about
/// 120 ms after the audible onset (measured with `scripts/viz`, spec 7.4b). 0 until a second track
/// and a slow-motion check on the TV confirm it; then 105, a little under the measurement so a beat
/// is never early. Re-measure on every Music Assistant upgrade.
pub const BEAT_LEAD_MS: u64 = 0;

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

    /// The share of every amount. The hand's flight and breath show where the beat is and stay
    /// whole above `Off` (see `Figure::step`).
    pub fn gain(self) -> f32 {
        match self {
            Intensity::Off => 0.0,
            Intensity::Subtle => 0.5,
            Intensity::Lively => 1.0,
        }
    }
}
