//! The beat stage as numbers (spec 7.4): how strong the glow behind the cover, the light, the
//! spectrum bands, the room's lift and the hit ring are for what the reaction engine reports. The
//! formulas and constants are the mockup's. The engine's values already carry the intensity's gain
//! and the availability gains of 7.4a, so nothing here applies them again. `gate` is the quiet
//! passage gate (`gate(loudness)`: 0 in a quiet passage, 1 in a loud one) and `lively` says
//! whether the mode is Lively.

// The ring, the bands and the sheen are drawn by the next pieces.
#![allow(dead_code)]

use crate::draw::{Block, Rect};
use crate::react::{Reaction, BANDS};

/// Where the glow sits: the middle of the cover (the mockup's glow circle is centred on it).
const CENTRE: (f32, f32) = (
    crate::scene::COVER_X + crate::scene::COVER / 2.0,
    crate::scene::COVER_Y + crate::scene::COVER / 2.0,
);
/// How far the glow and the light reach, in pixels, before they fade out (62 % of the way to the
/// far corner of the mockup's 1300 px circle).
const REACH: f32 = 570.0;
/// The light's reach against the glow's.
const LIGHT_REACH: f32 = 0.8;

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

/// The lights for what the engine reports, with the palette's primary and accent colours (0 to 1)
/// and the idle block that has moved the cover: the glow and the light go with it.
pub fn lights(react: &Reaction, pri: [f32; 3], acc: [f32; 3], block: Option<Block>) -> Lights {
    if react.on <= 0.0 {
        return Lights::OFF;
    }
    let place = |dy: f32, reach: f32, alpha: f32| {
        let point = Rect {
            x: CENTRE.0,
            y: CENTRE.1 + dy,
            w: 0.0,
            h: 0.0,
        };
        match block {
            Some(block) => {
                let at = block.apply(point);
                [at.x, at.y, reach * block.scale, alpha * block.alpha]
            }
            None => [point.x, point.y, reach, alpha],
        }
    };
    let glow_scale = glow_scale(react.loudness);
    let (light_alpha, dy, mix) =
        light(react.light_pos, react.light_level, react.gate, react.lively);
    Lights {
        glow: place(
            0.0,
            REACH * glow_scale,
            glow_alpha(react.glow, react.gate, react.lively) * react.on,
        ),
        glow_colour: pri,
        light: place(dy, REACH * glow_scale * LIGHT_REACH, light_alpha * react.on),
        light_colour: [0, 1, 2].map(|i| pri[i] + (acc[i] - pri[i]) * mix),
        lift: lift(react.glow, react.gate) * react.on,
        bands: std::array::from_fn(|i| band(i, react.bands[i])),
        bands_alpha: bands_alpha(react.gate, react.lively) * react.on,
        bands_high: acc,
    }
}

/// The quiet passage gate: loudness below 0.12 gives 0, above 0.55 gives 1, a smoothstep between.
pub fn gate(loudness: f32) -> f32 {
    let t = ((loudness - 0.12) / (0.55 - 0.12)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The bass glow behind the cover: 0.06 at rest, up to 0.40 (0.46 in Lively) on a strong bass.
/// (Where the light adds to it, the caller caps the sum at 0.5.)
pub fn glow_alpha(bass: f32, gate: f32, lively: bool) -> f32 {
    let base = 0.06 + 0.34 * bass.clamp(0.0, 1.0) * (0.35 + 0.65 * gate);
    base * if lively { 1.15 } else { 1.0 }
}

/// The glow's size: loudness breathes it between 0.92 and 1.04 of its radius.
pub fn glow_scale(loudness: f32) -> f32 {
    0.92 + 0.12 * loudness.clamp(0.0, 1.0)
}

/// The f_peak light behind the cover: its alpha, how far it sits below (positive) or above
/// (negative) the middle of the cover in pixels (screen down is positive, as a translateY: low
/// tones sit low), and how far its colour is from the primary towards the accent (0 to 1).
pub fn light(pos: f32, level: f32, gate: f32, lively: bool) -> (f32, f32, f32) {
    let alpha = 0.3 * level.clamp(0.0, 1.0) * (0.35 + 0.65 * gate) * if lively { 1.2 } else { 1.0 };
    let offset = (0.5 - pos.clamp(0.0, 1.0)) * 380.0;
    let t = ((pos - 0.15) / 0.70).clamp(0.0, 1.0);
    (alpha, offset, t * t * (3.0 - 2.0 * t))
}

/// How strong the spectrum bands lie over the room as a whole.
pub fn bands_alpha(gate: f32, lively: bool) -> f32 {
    (if lively { 0.55 } else { 0.32 }) * (0.4 + 0.6 * gate)
}

/// The strength of band `index` (0 low to 15 high): the middle ones sit behind the text and are
/// softer.
pub fn band(index: usize, value: f32) -> f32 {
    let soft = if index > 4 && index < 11 { 0.6 } else { 1.0 };
    (value * soft).clamp(0.0, 1.0)
}

/// How much the bass brightens the room, as the factor `1 + lift` on its colour: at most 0.04,
/// never a flash (the bass carries the intensity's gain, so Subtle lifts half as much).
pub fn lift(bass: f32, gate: f32) -> f32 {
    0.04 * gate.clamp(0.0, 1.0) * bass.clamp(0.0, 1.0)
}

/// The hit ring `ms` after a hit of `level` (0 to 1): its alpha and its scale. It rises in 30 ms,
/// falls with e^(-t / 330 ms) and is gone after 1.6 s.
pub fn ring(ms: f32, level: f32, gate: f32, lively: bool) -> (f32, f32) {
    if !(0.0..1600.0).contains(&ms) {
        return (0.0, 1.0);
    }
    let peak = (if lively { 0.4 } else { 0.22 }) * level.clamp(0.0, 1.0) * (0.4 + 0.6 * gate);
    let shape = if ms < 30.0 {
        ms / 30.0
    } else {
        (-(ms - 30.0) / 330.0).exp()
    };
    (peak * shape, 1.0 + 0.14 * (1.0 - (-ms / 280.0).exp()))
}

/// The treble's sheen over the cover (Lively only).
pub fn sheen(treble: f32, gate: f32, lively: bool) -> f32 {
    if lively {
        0.09 * treble.clamp(0.0, 1.0) * gate
    } else {
        0.0
    }
}

/// The hit ring now, for what the engine reports: its alpha and its scale (1 when there is none).
pub fn ring_now(react: &Reaction) -> (f32, f32) {
    let (alpha, scale) = ring(react.ring_ms, react.ring_peak, react.gate, react.lively);
    (alpha * react.on, scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loud() -> Reaction {
        Reaction {
            glow: 1.0,
            loudness: 1.0,
            gate: 1.0,
            lively: true,
            on: 1.0,
            light_pos: 0.0,
            light_level: 1.0,
            ..Reaction::REST
        }
    }

    const PRI: [f32; 3] = [0.8, 0.2, 0.2];
    const ACC: [f32; 3] = [0.2, 0.4, 1.0];

    #[test]
    fn the_glow_sits_on_the_cover_and_the_light_follows_the_pitch() {
        let lights = lights(&loud(), PRI, ACC, None);
        assert!(near(lights.glow[0], 450.0) && near(lights.glow[1], 490.0));
        assert!(near(lights.glow[2], 570.0 * 1.04));
        assert!(near(lights.glow[3], 0.46));
        assert_eq!(lights.glow_colour, PRI);
        assert!(near(lights.light[1], 490.0 + 190.0), "a low tone sits low");
        assert!(near(lights.light[2], 570.0 * 1.04 * 0.8));
        assert!(near(lights.light[3], 0.36));
        assert_eq!(lights.light_colour, PRI, "the lowest tone is the primary");
        assert!(near(lights.lift, 0.04));
        assert!(near(lights.bands_alpha, 0.55));
        assert_eq!(lights.bands_high, ACC);
        let high = Reaction {
            light_pos: 1.0,
            ..loud()
        };
        let high = super::lights(&high, PRI, ACC, None);
        assert!(near(high.light[1], 490.0 - 190.0));
        assert!(
            (0..3).all(|i| near(high.light_colour[i], ACC[i])),
            "the highest is the accent"
        );
    }

    #[test]
    fn nothing_lights_when_the_setting_is_off_and_it_glides_in_with_the_setting() {
        assert_eq!(lights(&Reaction::REST, PRI, ACC, None), Lights::OFF);
        let half = Reaction { on: 0.5, ..loud() };
        let half = lights(&half, PRI, ACC, None);
        assert!(near(half.glow[3], 0.23) && near(half.lift, 0.02));
        assert!(near(half.light[3], 0.18));
        assert!(near(half.bands_alpha, 0.55 * 0.5));
    }

    #[test]
    fn the_bands_follow_the_spectrum_and_the_middle_ones_are_softer() {
        let mut react = loud();
        react.bands = [1.0; BANDS];
        let bands = lights(&react, PRI, ACC, None).bands;
        assert!(near(bands[0], 1.0) && near(bands[15], 1.0));
        assert!(near(bands[7], 0.6));
        react.bands[3] = 0.25;
        assert!(near(lights(&react, PRI, ACC, None).bands[3], 0.25));
        let calm = Reaction {
            lively: false,
            gate: 0.5,
            ..react
        };
        assert!(near(lights(&calm, PRI, ACC, None).bands_alpha, 0.32 * 0.7));
    }

    #[test]
    fn the_lights_go_with_the_idle_block() {
        let block = Block {
            scale: 0.5,
            dx: 100.0,
            dy: -20.0,
            alpha: 0.5,
        };
        let lights = lights(&loud(), PRI, ACC, Some(block));
        // The block scales about the middle of the screen (960, 540).
        assert!(near(lights.glow[0], 960.0 + (450.0 - 960.0) * 0.5 + 100.0));
        assert!(near(lights.glow[1], 540.0 + (490.0 - 540.0) * 0.5 - 20.0));
        assert!(near(lights.glow[2], 570.0 * 1.04 * 0.5));
        assert!(near(lights.glow[3], 0.23), "the block's opacity");
        assert!(near(lights.light[3], 0.18));
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn the_glow_rests_at_a_little_and_a_strong_bass_lifts_it_to_0_40() {
        assert!(near(glow_alpha(0.0, 1.0, false), 0.06));
        assert!(near(glow_alpha(1.0, 1.0, false), 0.40));
        assert!(near(glow_alpha(1.0, 1.0, true), 0.46));
        assert!(near(
            glow_alpha(0.5, 0.5, true),
            (0.06 + 0.34 * 0.5 * 0.675) * 1.15
        ));
        assert!(near(glow_alpha(1.0, 0.5, false), 0.06 + 0.34 * 0.675));
        assert!(
            glow_alpha(5.0, 1.0, true) < 0.47,
            "a wild bass is clamped to 1"
        );
        assert!(
            near(glow_alpha(1.0, 0.0, false), 0.06 + 0.34 * 0.35),
            "off still has the shape"
        );
    }

    #[test]
    fn the_gate_is_shut_in_a_quiet_passage_and_open_in_a_loud_one() {
        assert_eq!(gate(0.0), 0.0);
        assert_eq!(gate(0.12), 0.0);
        assert!(near(gate(0.335), 0.5));
        assert_eq!(gate(0.55), 1.0);
        assert_eq!(gate(2.0), 1.0);
    }

    #[test]
    fn loudness_breathes_the_glow_between_0_92_and_1_04() {
        assert!(near(glow_scale(0.0), 0.92));
        assert!(near(glow_scale(1.0), 1.04));
        assert!(near(glow_scale(2.0), 1.04));
    }

    #[test]
    fn the_light_rises_with_the_pitch_and_turns_from_primary_to_accent() {
        let (_, low, mix_low) = light(0.0, 1.0, 1.0, false);
        let (_, mid, mix_mid) = light(0.5, 1.0, 1.0, false);
        let (_, high, mix_high) = light(1.0, 1.0, 1.0, false);
        assert!(near(low, 190.0) && near(mid, 0.0) && near(high, -190.0));
        assert!(near(mix_low, 0.0) && near(mix_mid, 0.5) && near(mix_high, 1.0));
        assert!(near(light(0.5, 1.0, 1.0, false).0, 0.3));
        assert!(near(light(0.5, 1.0, 1.0, true).0, 0.36));
        assert!(near(light(0.5, 1.0, 0.0, false).0, 0.3 * 0.35));
        assert_eq!(light(0.5, 0.0, 1.0, true).0, 0.0, "no level, no light");
    }

    #[test]
    fn the_bands_are_stronger_in_lively_and_softer_in_the_middle() {
        assert!(near(bands_alpha(1.0, true), 0.55));
        assert!(near(bands_alpha(1.0, false), 0.32));
        assert!(near(bands_alpha(0.5, false), 0.32 * 0.7));
        assert!(near(band(0, 1.0), 1.0) && near(band(15, 1.0), 1.0));
        assert!(near(band(4, 1.0), 1.0) && near(band(11, 1.0), 1.0));
        assert!(near(band(5, 1.0), 0.6) && near(band(10, 1.0), 0.6));
        assert!(near(band(3, 2.0), 1.0) && near(band(3, -1.0), 0.0));
    }

    #[test]
    fn the_bass_lifts_the_room_by_at_most_four_percent() {
        assert_eq!(lift(0.0, 1.0), 0.0);
        assert!(near(lift(1.0, 1.0), 0.04));
        assert!(lift(9.0, 9.0) <= 0.04, "clamped");
        assert!(near(lift(0.5, 1.0), 0.02), "Subtle's bass is half");
        assert!(near(lift(1.0, 0.5), 0.02));
    }

    #[test]
    fn the_ring_rises_in_30_ms_falls_slowly_and_is_gone_after_1_6_s() {
        assert_eq!(ring(-1.0, 1.0, 1.0, true), (0.0, 1.0));
        assert_eq!(ring(0.0, 1.0, 1.0, true).0, 0.0);
        assert!(near(ring(15.0, 1.0, 1.0, true).0, 0.2));
        assert!(near(ring(30.0, 1.0, 1.0, true).0, 0.4));
        assert!(near(ring(360.0, 1.0, 1.0, true).0, 0.4 * (-1.0_f32).exp()));
        assert_eq!(ring(1_600.0, 1.0, 1.0, true), (0.0, 1.0));
        assert!(near(ring(30.0, 1.0, 1.0, false).0, 0.22));
        assert!(near(ring(30.0, 0.5, 0.5, true).0, 0.4 * 0.5 * 0.7));
        let (_, rest) = ring(10.0, 1.0, 1.0, true);
        let (_, late) = ring(1_500.0, 1.0, 1.0, true);
        assert!(
            rest > 1.0 && late > rest && late < 1.14,
            "it grows to about 14 %"
        );
    }

    #[test]
    fn the_sheen_is_lively_only_and_follows_the_treble() {
        assert!(near(sheen(1.0, 1.0, true), 0.09));
        assert!(near(sheen(0.5, 0.5, true), 0.09 * 0.25));
        assert_eq!(sheen(1.0, 1.0, false), 0.0);
        assert!(near(sheen(5.0, 1.0, true), 0.09), "clamped");
    }

    #[test]
    fn the_ring_now_follows_the_engine_and_the_setting() {
        let ring = |ms, peak, on| Reaction {
            ring_ms: ms,
            ring_peak: peak,
            on,
            ..loud()
        };
        let (alpha, scale) = ring_now(&ring(30.0, 1.0, 1.0));
        assert!(near(alpha, 0.4) && scale > 1.0);
        assert!(near(ring_now(&ring(30.0, 0.7, 0.5)).0, 0.4 * 0.7 * 0.5));
        assert_eq!(ring_now(&ring(30.0, 0.0, 1.0)).0, 0.0, "no ring");
        assert_eq!(ring_now(&ring(2_000.0, 1.0, 1.0)), (0.0, 1.0), "gone");
    }
}
