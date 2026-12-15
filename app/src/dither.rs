//! What the room does about banding in the dark: a floor under its darkest colour and the noise
//! that is laid over it. The shader (`draw::ROOM`) computes the same formulas; the functions here
//! are the reference the tests read.

/// The darkest the brightest channel of the room may be, in levels of 255.
#[cfg(test)]
const FLOOR_LEVELS: f32 = 16.0;
/// Over how many levels the floor gives way to the picture.
#[cfg(test)]
const KNEE_LEVELS: f32 = 8.0;

/// How the room's noise is laid, always in the field before it rounds to 8 bits: the default is
/// 2x2 blocks (a texel of the room's half field) at plus or minus 1.5 levels, which the TV's own
/// filters spare more than single pixels. The switch file or variable `TAKT_DITHER` (`pixel`,
/// `off`) picks the others, for looking at them side by side: `pixel` is plus or minus 1 level at
/// every pixel of the frame, for which the field is worked out at the frame's own size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Block,
    Pixel,
    Off,
}

impl Mode {
    /// The mode a text names; anything else is the default.
    pub fn parse(text: &str) -> Mode {
        match text.trim() {
            "pixel" => Mode::Pixel,
            "off" => Mode::Off,
            _ => Mode::Block,
        }
    }

    /// The variable, or on the TV (where an app gets no environment) the content of the file.
    pub fn read() -> Mode {
        let text = std::env::var("TAKT_DITHER")
            .ok()
            .or_else(|| std::fs::read_to_string("/tmp/takt-dither").ok());
        text.map_or(Mode::Block, |t| Mode::parse(&t))
    }

    /// The noise the room's field carries at each of its texels, in levels: plus or minus this
    /// much, triangular.
    pub fn field_levels(self) -> f32 {
        match self {
            Mode::Block => 1.5,
            Mode::Pixel => 1.0,
            Mode::Off => 0.0,
        }
    }

    /// The size of the field: the whole frame for the pixel mode (a texel of noise per pixel),
    /// `asked` for the others.
    pub fn field_size(self, asked: crate::field::Size) -> crate::field::Size {
        match self {
            Mode::Pixel => crate::field::Size::Full,
            Mode::Block | Mode::Off => asked,
        }
    }
}

// Temporary for issue #305: removed before merge.
/// The noise in levels: the mode's own, or what `text` names, held to 0 to 8. `Off` stays without
/// noise; junk and numbers that are not finite keep the mode's own.
pub fn levels(text: Option<&str>, mode: Mode) -> f32 {
    if mode == Mode::Off {
        return 0.0;
    }
    text.and_then(|t| t.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .map_or(mode.field_levels(), |v| v.clamp(0.0, 8.0))
}

// Temporary for issue #305: removed before merge.
/// `levels` on the variable `TAKT_DITHER_LEVELS`, or on the TV the content of the file.
pub fn read_levels(mode: Mode) -> f32 {
    let text = std::env::var("TAKT_DITHER_LEVELS")
        .ok()
        .or_else(|| std::fs::read_to_string("/tmp/takt-dither-levels").ok());
    levels(text.as_deref(), mode)
}

#[cfg(test)]
/// The brightest channel after the floor, in levels: 16 up to 12, the picture's own from 20, and a
/// quadratic between that meets both without a step in the value or the slope.
pub fn floored(level: f32) -> f32 {
    let top = FLOOR_LEVELS + KNEE_LEVELS / 2.0;
    let bottom = FLOOR_LEVELS - KNEE_LEVELS / 2.0;
    if level <= bottom {
        FLOOR_LEVELS
    } else if level < top {
        level + (top - level).powi(2) / (2.0 * KNEE_LEVELS)
    } else {
        level
    }
}

#[cfg(test)]
/// `colour` (0 to 1 per channel) with its brightest channel lifted to `floored`, the others in the
/// same ratio; black becomes the floor's grey.
pub fn floor(colour: [f32; 3]) -> [f32; 3] {
    let brightest = colour[0].max(colour[1]).max(colour[2]) * 255.0;
    if brightest <= 0.0 {
        return [FLOOR_LEVELS / 255.0; 3];
    }
    let scale = floored(brightest) / brightest;
    colour.map(|c| c * scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_modes_are_named_and_the_default_is_the_block() {
        assert_eq!(Mode::parse("pixel\n"), Mode::Pixel);
        assert_eq!(Mode::parse("off"), Mode::Off);
        assert_eq!(Mode::parse("block"), Mode::Block);
        assert_eq!(Mode::parse("nonsense"), Mode::Block);
        // All the noise is laid in the field, before it rounds: 1.5 levels per texel of the half
        // field for the block, 1 level per pixel for the pixel mode, none for off.
        assert_eq!(Mode::Block.field_levels(), 1.5);
        assert_eq!(Mode::Pixel.field_levels(), 1.0);
        assert_eq!(Mode::Off.field_levels(), 0.0);
    }

    #[test]
    fn the_switch_sets_the_amplitude_and_junk_keeps_the_modes_own() {
        assert_eq!(levels(None, Mode::Block), 1.5);
        assert_eq!(levels(Some("3\n"), Mode::Block), 3.0);
        assert_eq!(levels(Some("2.5"), Mode::Pixel), 2.5);
        assert_eq!(levels(Some("3"), Mode::Off), 0.0);
        assert_eq!(levels(Some("-1"), Mode::Block), 0.0);
        assert_eq!(levels(Some("99"), Mode::Block), 8.0);
        for junk in ["", "abc", "nan", "inf"] {
            assert_eq!(levels(Some(junk), Mode::Block), 1.5, "{junk}");
        }
    }

    #[test]
    fn the_pixel_mode_takes_the_whole_frame_for_its_field() {
        use crate::field::Size;
        assert_eq!(Mode::Pixel.field_size(Size::Half), Size::Full);
        assert_eq!(Mode::Pixel.field_size(Size::Quarter), Size::Full);
        assert_eq!(Mode::Block.field_size(Size::Quarter), Size::Quarter);
        assert_eq!(Mode::Off.field_size(Size::Half), Size::Half);
    }

    #[test]
    fn the_floor_holds_the_darkest_at_16_levels_and_leaves_the_picture_alone_from_20() {
        for level in [0.0, 4.0, 12.0] {
            assert_eq!(floored(level), 16.0, "{level}");
        }
        for level in [20.0, 21.0, 60.0, 255.0] {
            assert_eq!(floored(level), level, "{level}");
        }
    }

    #[test]
    fn the_knee_never_falls_and_has_no_step_in_value_or_slope_at_its_ends() {
        let mut last = floored(0.0);
        let mut level = 0.0;
        while level <= 40.0 {
            let now = floored(level);
            assert!(now >= last - 1e-6, "falls at {level}");
            last = now;
            level += 0.01;
        }
        let slope = |at: f32| (floored(at + 0.001) - floored(at - 0.001)) / 0.002;
        assert!(slope(12.0).abs() < 0.01, "{}", slope(12.0));
        assert!((slope(20.0) - 1.0).abs() < 0.01, "{}", slope(20.0));
        assert!((floored(12.0) - 16.0).abs() < 1e-4 && (floored(20.0) - 20.0).abs() < 1e-4);
    }

    #[test]
    fn the_floor_lifts_the_brightest_channel_and_keeps_the_hue() {
        let [r, g, b] = floor([8.0 / 255.0, 4.0 / 255.0, 2.0 / 255.0]);
        assert!((r * 255.0 - 16.0).abs() < 1e-3, "{}", r * 255.0);
        assert!((g / r - 0.5).abs() < 1e-4 && (b / r - 0.25).abs() < 1e-4);
        let black = floor([0.0; 3]);
        assert!(black.iter().all(|c| (c * 255.0 - 16.0).abs() < 1e-3));
        let bright = [0.5, 0.3, 0.2];
        assert_eq!(floor(bright), bright);
    }
}
