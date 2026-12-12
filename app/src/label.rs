//! A line of text kept as a texture and rebuilt only when its text or colour changes.

use crate::draw::{Renderer, Texture};
use crate::pixels::Rgba;
use crate::text::{Face, Fonts};

pub struct Label {
    text: String,
    face: Option<Face>,
    size: i32,
    track: i32,
    color: [u8; 3],
    has_texture: bool,
    pub texture: Option<Texture>,
}

impl Label {
    pub fn new() -> Self {
        Self {
            text: String::new(),
            face: None,
            size: 0,
            track: 0,
            color: [0; 3],
            has_texture: false,
            texture: None,
        }
    }

    /// Whether the picture has to be made again: other text, face, size or colour, or none yet.
    fn stale(&self, face: Face, size: i32, track: i32, text: &str, color: [u8; 3]) -> bool {
        !self.has_texture
            || self.text != text
            || self.color != color
            || self.face != Some(face)
            || self.size != size
            || self.track != track
    }

    /// Sets the text in the sans face.
    pub fn set(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        size: i32,
        text: &str,
        color: [u8; 3],
    ) -> Result<(), String> {
        self.set_face(renderer, fonts, Face::Sans, size, text, color)
    }

    /// Sets the text; nothing is rasterised when it is the same text, face, size and colour.
    pub fn set_face(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        face: Face,
        size: i32,
        text: &str,
        color: [u8; 3],
    ) -> Result<(), String> {
        self.set_tracked(renderer, fonts, face, size, 0, text, color)
    }

    /// Sets the text with `track` extra pixels between the characters.
    #[allow(clippy::too_many_arguments)]
    pub fn set_tracked(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        face: Face,
        size: i32,
        track: i32,
        text: &str,
        color: [u8; 3],
    ) -> Result<(), String> {
        if !self.stale(face, size, track, text, color) {
            return Ok(());
        }
        let image: Option<Rgba> =
            fonts.line_tracked(face, size, text, [color[0], color[1], color[2], 255], track)?;
        self.texture = image.map(|image| renderer.upload(&image));
        self.text = text.to_owned();
        self.color = color;
        self.face = Some(face);
        self.size = size;
        self.track = track;
        self.has_texture = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_is_rebuilt_when_its_text_colour_face_or_size_changes() {
        let mut label = Label::new();
        assert!(label.stale(Face::Sans, 30, 0, "Playing", [255, 255, 255]));
        label.text = "Playing".to_owned();
        label.color = [255, 255, 255];
        label.face = Some(Face::Sans);
        label.size = 30;
        label.has_texture = true;
        assert!(!label.stale(Face::Sans, 30, 0, "Playing", [255, 255, 255]));
        assert!(label.stale(Face::Sans, 30, 0, "Paused", [255, 255, 255]));
        assert!(label.stale(Face::Sans, 30, 0, "Playing", [10, 10, 10]));
        assert!(label.stale(Face::Display, 30, 0, "Playing", [255, 255, 255]));
        assert!(label.stale(Face::Sans, 44, 0, "Playing", [255, 255, 255]));
        assert!(
            label.stale(Face::Sans, 30, 3, "Playing", [255, 255, 255]),
            "letter spacing"
        );
    }
}
