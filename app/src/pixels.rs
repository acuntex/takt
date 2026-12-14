//! RGBA pixels: decoding artwork, tidying what SDL and GL hand over, writing screenshots.

use std::io::Cursor;
use std::path::Path;

use image::{ImageFormat, ImageReader, Limits};

/// Artwork is 640 px today; this keeps a wild image from filling the TV's memory.
const MAX_SIDE: u32 = 2048;

/// Straight-alpha pixels, rows from the top, no padding.
#[derive(Default)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl std::fmt::Debug for Rgba {
    /// Only the size: a picture's pixels would fill a log or a failed assertion.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Rgba({}x{})", self.width, self.height)
    }
}

pub fn decode(bytes: &[u8]) -> Result<Rgba, String> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    reader.limits(limits);
    let image = reader.decode().map_err(|e| e.to_string())?.into_rgba8();
    Ok(Rgba {
        width: image.width(),
        height: image.height(),
        data: image.into_raw(),
    })
}

/// Copies `height` rows of `width` pixels out of a buffer whose rows are `pitch` bytes apart.
pub fn unpad(data: &[u8], width: usize, height: usize, pitch: usize) -> Vec<u8> {
    data.chunks(pitch)
        .take(height)
        .flat_map(|row| &row[..width * 4])
        .copied()
        .collect()
}

/// Turns the image upside down: GL reads a frame bottom row first.
pub fn flip(image: &mut Rgba) {
    let row = image.width as usize * 4;
    image.data = image.data.rchunks(row).flatten().copied().collect();
}

pub fn save_png(image: &Rgba, path: &Path) -> Result<(), String> {
    image::save_buffer_with_format(
        path,
        &image.data,
        image.width,
        image.height,
        image::ExtendedColorType::Rgba8,
        ImageFormat::Png,
    )
    .map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, RgbImage};
    use std::io::Cursor;

    fn encoded(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Vec::new();
        RgbImage::from_pixel(width, height, image::Rgb([200, 40, 90]))
            .write_to(&mut Cursor::new(&mut bytes), format)
            .expect("encode");
        bytes
    }

    #[test]
    fn a_picture_prints_its_size_not_its_pixels() {
        let picture = Rgba {
            width: 3,
            height: 2,
            data: vec![7; 24],
        };
        assert_eq!(format!("{picture:?}"), "Rgba(3x2)");
    }

    #[test]
    fn png_and_jpeg_decode_to_rgba() {
        for format in [ImageFormat::Png, ImageFormat::Jpeg] {
            let image = decode(&encoded(4, 2, format)).expect("decode");
            assert_eq!((image.width, image.height, image.data.len()), (4, 2, 32));
            assert!(image.data[0].abs_diff(200) < 8 && image.data[3] == 255);
        }
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(decode(b"not an image").is_err());
        assert!(decode(&encoded(4, 2, ImageFormat::Png)[..20]).is_err());
    }

    #[test]
    fn an_oversized_image_is_rejected() {
        assert!(decode(&encoded(2049, 1, ImageFormat::Png)).is_err());
        assert!(decode(&encoded(2048, 1, ImageFormat::Png)).is_ok());
    }

    #[test]
    fn unpad_drops_row_padding() {
        let padded = [1, 1, 1, 1, 9, 9, 2, 2, 2, 2, 9, 9];
        assert_eq!(unpad(&padded, 1, 2, 6), [1, 1, 1, 1, 2, 2, 2, 2]);
    }

    #[test]
    fn flip_swaps_the_rows() {
        let mut image = Rgba {
            width: 1,
            height: 2,
            data: vec![1, 1, 1, 1, 2, 2, 2, 2],
        };
        flip(&mut image);
        assert_eq!(image.data, [2, 2, 2, 2, 1, 1, 1, 1]);
    }

    #[test]
    fn a_saved_png_decodes_to_the_same_pixels_and_a_bad_path_is_an_error() {
        let image = Rgba {
            width: 2,
            height: 1,
            data: vec![255, 0, 0, 255, 0, 0, 255, 128],
        };
        let dir = std::env::temp_dir().join(format!("takt-png-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("shot.png");
        save_png(&image, &path).expect("save");
        let back = image::open(&path).expect("decode").to_rgba8();
        assert_eq!((back.width(), back.height()), (2, 1));
        assert_eq!(back.into_raw(), image.data);
        let missing = dir.join("no-such-dir").join("shot.png");
        let error = save_png(&image, &missing).expect_err("no such directory");
        assert!(error.contains("no-such-dir"), "{error}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
