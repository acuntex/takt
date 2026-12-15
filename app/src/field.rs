//! The room's field: the room is worked out at a fraction of the frame's size into a texture and
//! stretched over the frame by one cheap quad (`draw::Renderer::room`). The size, the noise the
//! dither reads and the rule for when the field must be worked out again live here, apart from GL,
//! so the tests can read them.

/// The side of the noise texture in texels; it repeats over the frame.
pub const NOISE_SIDE: usize = 64;

/// How big the field is: the frame over two (the default), or over four where half did not reach
/// the frame budget. `TAKT_ROOM_RES=480` (or the file `/tmp/takt-room-res` on the TV, where an app
/// gets no environment) picks the quarter; anything else is the half. The whole frame is what the
/// pixel dither takes (`dither::Mode::field_size`); no text names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Full,
    Half,
    Quarter,
}

impl Size {
    /// The size a text names; anything else is the default.
    pub fn parse(text: &str) -> Size {
        match text.trim() {
            "480" => Size::Quarter,
            _ => Size::Half,
        }
    }

    pub fn read() -> Size {
        let text = std::env::var("TAKT_ROOM_RES")
            .ok()
            .or_else(|| std::fs::read_to_string("/tmp/takt-room-res").ok());
        text.map_or(Size::Half, |t| Size::parse(&t))
    }

    /// The field's width and height in texels for a frame of `width` x `height`.
    pub fn of(self, width: u32, height: u32) -> (u32, u32) {
        let by = match self {
            Size::Full => 1,
            Size::Half => 2,
            Size::Quarter => 4,
        };
        (width / by, height / by)
    }
}

/// The noise texture's bytes: four independent uniform channels per texel from a fixed generator,
/// so the same noise lays itself every start (the dither never moves). Two channels make the
/// triangular noise of the field; the other two are not read.
pub fn noise_bytes() -> Vec<u8> {
    let mut state: u32 = 0x9E37_79B9;
    (0..NOISE_SIDE * NOISE_SIDE * 4)
        .map(|_| {
            // xorshift32; its top byte is the one that is well mixed.
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 24) as u8
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_noise_starts_with_the_bytes_of_the_fixed_generator() {
        let noise = noise_bytes();
        assert_eq!(noise.len(), NOISE_SIDE * NOISE_SIDE * 4);
        assert_eq!(noise[..8], [81, 224, 123, 1, 230, 249, 186, 252]);
    }

    #[test]
    fn the_field_is_half_the_frame_and_a_quarter_where_asked() {
        assert_eq!(Size::parse(""), Size::Half);
        assert_eq!(Size::parse("nonsense"), Size::Half);
        assert_eq!(Size::parse("480\n"), Size::Quarter);
        assert_eq!(Size::Full.of(1920, 1080), (1920, 1080));
        assert_eq!(Size::Half.of(1920, 1080), (960, 540));
        assert_eq!(Size::Quarter.of(1920, 1080), (480, 270));
    }

    #[test]
    fn the_noise_is_the_same_every_start_and_flat_in_its_levels() {
        let a = noise_bytes();
        assert_eq!(a.len(), NOISE_SIDE * NOISE_SIDE * 4);
        assert_eq!(a, noise_bytes());
        for channel in 0..4 {
            let values: Vec<f64> = a
                .iter()
                .skip(channel)
                .step_by(4)
                .map(|&b| f64::from(b))
                .collect();
            let mean = values.iter().sum::<f64>() / values.len() as f64;
            let variance =
                values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / values.len() as f64;
            // A uniform byte has mean 127.5 and variance 256^2 / 12.
            assert!((mean - 127.5).abs() < 4.0, "channel {channel} mean {mean}");
            assert!(
                (variance / (65_536.0 / 12.0) - 1.0).abs() < 0.08,
                "channel {channel} variance {variance}"
            );
        }
    }

    #[test]
    fn the_channels_do_not_repeat_one_another() {
        let a = noise_bytes();
        let same = a.chunks(4).filter(|t| t[0] == t[1] || t[2] == t[3]).count();
        // Independent bytes agree one time in 256 per pair.
        assert!(same < NOISE_SIDE * NOISE_SIDE / 50, "{same}");
    }

    #[test]
    fn the_noise_starts_as_the_xorshift_from_its_seed_does() {
        assert_eq!(noise_bytes()[..8], [81, 224, 123, 1, 230, 249, 186, 252]);
    }
}
