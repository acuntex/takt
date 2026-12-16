//! The beat stage as numbers (spec 7.4): how strong the glow behind the cover, the light, the
//! spectrum bands, the room's lift and the hit ring are for what the reaction engine reports. The
//! formulas and constants are the mockup's. The engine's values already carry the intensity's gain
//! and the availability gains of 7.4a, so nothing here applies them again. `gate` is the quiet
//! passage gate (`gate(loudness)`: 0 in a quiet passage, 1 in a loud one) and `lively` says
//! whether the mode is Lively.

use crate::react::BANDS;

/// What the room shader adds besides the picture: the bass glow and the f_peak light as radial
/// patches (centre x and y in pixels, reach in pixels, alpha) with their colours, and the bass
/// lift as the factor `1 + lift`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lights {
    pub glow: [f32; 4],
    pub glow_colour: [f32; 3],
    pub light: [f32; 4],
    pub light_colour: [f32; 3],
    pub lift: f32,
    /// The spectrum's bands, low at the floor to high at the ceiling, each 0 to 1, how strongly
    /// the bands lie over the room, and the colour of the highest band (the lowest is
    /// `glow_colour`, the ones between mix the two).
    pub bands: [f32; BANDS],
    pub bands_alpha: f32,
    pub bands_high: [f32; 3],
}

impl Lights {
    pub const OFF: Lights = Lights {
        glow: [0.0; 4],
        glow_colour: [0.0; 3],
        light: [0.0; 4],
        light_colour: [0.0; 3],
        lift: 0.0,
        bands: [0.0; BANDS],
        bands_alpha: 0.0,
        bands_high: [0.0; 3],
    };
}

/// The quiet passage gate: loudness below 0.12 gives 0, above 0.55 gives 1, a smoothstep between.
pub fn gate(loudness: f32) -> f32 {
    let t = ((loudness - 0.12) / (0.55 - 0.12)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn the_gate_is_shut_in_a_quiet_passage_and_open_in_a_loud_one() {
        assert_eq!(gate(0.0), 0.0);
        assert_eq!(gate(0.12), 0.0);
        assert!(near(gate(0.335), 0.5));
        assert_eq!(gate(0.55), 1.0);
        assert_eq!(gate(2.0), 1.0);
    }
}
