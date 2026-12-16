//! A line of text kept as a white texture, rebuilt only when its text changes; its colour is kept
//! beside the texture and multiplied in when it is drawn.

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

    /// The colour to draw the texture in.
    pub fn color(&self) -> [u8; 3] {
        self.color
    }

    /// Whether the picture has to be made again: other text, face, size or spacing, or none yet.
    fn stale(&self, face: Face, size: i32, track: i32, text: &str) -> bool {
        !self.has_texture
            || self.text != text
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

    /// Sets the text; nothing is rasterised when it is the same text, face and size.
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
        self.color = color;
        if !self.stale(face, size, track, text) {
            return Ok(());
        }
        let image: Option<Rgba> = fonts.line_tracked(face, size, text, track)?;
        self.texture = image.map(|image| renderer.upload(&image));
        self.text = text.to_owned();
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
    fn a_label_is_rebuilt_when_its_text_face_size_or_spacing_changes() {
        let mut label = Label::new();
        assert!(label.stale(Face::Sans, 30, 0, "Playing"));
        label.text = "Playing".to_owned();
        label.face = Some(Face::Sans);
        label.size = 30;
        label.has_texture = true;
        assert!(!label.stale(Face::Sans, 30, 0, "Playing"));
        assert!(label.stale(Face::Sans, 30, 0, "Paused"));
        assert!(label.stale(Face::Display, 30, 0, "Playing"));
        assert!(label.stale(Face::Sans, 44, 0, "Playing"));
        assert!(label.stale(Face::Sans, 30, 3, "Playing"), "letter spacing");
    }

    #[test]
    fn the_colour_is_kept_beside_the_picture() {
        let mut label = Label::new();
        label.color = [10, 20, 30];
        assert_eq!(label.color(), [10, 20, 30]);
    }
}
