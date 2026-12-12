//! The beat stage as numbers (spec 7.4): how strong the glow behind the cover, the light, the
//! spectrum bands, the room's lift and the hit ring are for what the reaction engine reports. The
//! formulas and constants are the mockup's. The engine's values already carry the intensity's gain
//! and the availability gains of 7.4a, so nothing here applies them again. `gate` is the quiet
//! passage gate (`gate(loudness)`: 0 in a quiet passage, 1 in a loud one) and `lively` says
//! whether the mode is Lively.

// The room shader takes these once the stage is drawn (the next pieces).
#![allow(dead_code)]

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

/// Whether a hit of `level` shows at all: Lively shows every hit, Subtle only the strong ones.
pub fn hit_shows(level: f32, lively: bool) -> bool {
    lively || level >= 0.55
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn subtle_shows_only_strong_hits() {
        assert!(hit_shows(0.1, true));
        assert!(!hit_shows(0.54, false));
        assert!(hit_shows(0.55, false));
    }
}
