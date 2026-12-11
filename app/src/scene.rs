//! The playing screen as textures and rectangles, built once per change and drawn every frame.
//!
//! Layout and numbers are the mockup's: cover 600 px at (150, 190), text column from x = 870,
//! 954 px wide, bottom-aligned at y = 710, progress line at y = 748.

use crate::art;
use crate::draw::{Rect, Renderer, Texture, HEIGHT, WIDTH};
use crate::palette::{mix, Palette};
use crate::screen::{Cover, Mode, View};
use crate::text::{Face, Fonts};
use crate::wrap;

const COVER: f32 = 600.0;
const COVER_X: f32 = 150.0;
const COVER_Y: f32 = 190.0;
const COLUMN_X: f32 = 870.0;
const COLUMN_W: i32 = 954;
const COLUMN_BOTTOM: f32 = 710.0;
const TITLE_SIZES: [i32; 11] = [124, 120, 116, 112, 108, 104, 100, 96, 92, 88, 84];
const TITLE_MAX_H: i32 = 330;
const TITLE_LINE: f32 = 1.02;
const PROGRESS: Rect = Rect {
    x: COLUMN_X,
    y: 748.0,
    w: COLUMN_W as f32,
    h: 6.0,
};
/// What a paused cover and the room behind it give up.
const PAUSED_COVER: f32 = 0.62;
const PAUSED_DIM: f32 = 0.22;
const ROOM_TINT: f32 = 0.52;
const GAP: f32 = 22.0;

struct Part {
    texture: Texture,
    rect: Rect,
}

pub struct Scene {
    clear: [u8; 3],
    room: Option<Texture>,
    tint: [u8; 3],
    vignette: Option<Texture>,
    paused: bool,
    shadow: Option<Part>,
    cover: Vec<Part>,
    texts: Vec<Part>,
    /// The state glyph: a triangle texture for playing, `None` for the two bars of paused.
    glyph: Option<Part>,
    glyph_at: Rect,
    acc: [u8; 3],
    track: bool,
}

fn rgba([r, g, b]: [u8; 3]) -> [u8; 4] {
    [r, g, b, 255]
}

impl Scene {
    pub fn build(renderer: &Renderer, fonts: &Fonts, view: &View) -> Result<Self, String> {
        match view.mode {
            Mode::Brand(line) => Self::brand(renderer, fonts, line),
            Mode::Playing | Mode::Paused => Self::playing(renderer, fonts, view),
        }
    }

    fn empty(clear: [u8; 3]) -> Self {
        Self {
            clear,
            room: None,
            tint: clear,
            vignette: None,
            paused: false,
            shadow: None,
            cover: Vec::new(),
            texts: Vec::new(),
            glyph: None,
            glyph_at: Rect {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
            },
            acc: clear,
            track: false,
        }
    }

    /// Takt's own background and one centred line.
    fn brand(renderer: &Renderer, fonts: &Fonts, line: &str) -> Result<Self, String> {
        let p = Palette::resolve(None);
        let mut scene = Self::empty(p.bg);
        if let Some(image) = fonts.line(Face::Sans, 46, line, rgba(p.text))? {
            let texture = renderer.upload(&image);
            let rect = Rect {
                x: (WIDTH as f32 - texture.width as f32) / 2.0,
                y: (HEIGHT as f32 - texture.height as f32) / 2.0,
                w: texture.width as f32,
                h: texture.height as f32,
            };
            scene.texts.push(Part { texture, rect });
        }
        Ok(scene)
    }

    fn playing(renderer: &Renderer, fonts: &Fonts, view: &View) -> Result<Self, String> {
        let p = &view.palette;
        let mut scene = Self::empty(p.bg);
        scene.paused = matches!(view.mode, Mode::Paused);
        scene.track = true;
        scene.acc = p.acc;
        scene.vignette = Some(renderer.upload(&art::vignette(96, 54)));
        scene.shadow = Some(Part {
            texture: renderer.upload(&art::shadow(64)),
            rect: Rect {
                x: COVER_X - 70.0,
                y: COVER_Y - 40.0,
                w: COVER + 140.0,
                h: COVER + 140.0,
            },
        });
        let cover_rect = Rect {
            x: COVER_X,
            y: COVER_Y,
            w: COVER,
            h: COVER,
        };

        match &view.cover {
            Cover::Image(image) => {
                scene.room = Some(renderer.upload(&art::downscale(image, 24)));
                let mut square = art::downscale(image, COVER as u32);
                let radius = 10.0 * square.width as f32 / COVER;
                art::round_corners(&mut square, radius);
                scene.cover.push(Part {
                    texture: renderer.upload(&square),
                    rect: cover_rect,
                });
            }
            Cover::Sleeve => scene.sleeve(renderer, fonts, view, cover_rect)?,
        }

        scene.column(renderer, fonts, view)?;
        Ok(scene)
    }

    /// The drawn sleeve: gradient, the artist's initials, a play triangle and a note.
    fn sleeve(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        view: &View,
        rect: Rect,
    ) -> Result<(), String> {
        let p = &view.palette;
        let mut base = art::sleeve(COVER as u32, mix(p.pri, [0, 0, 0], 0.35), p.bg);
        art::round_corners(&mut base, 10.0);
        self.cover.push(Part {
            texture: renderer.upload(&base),
            rect,
        });
        let at = |x: f32, y: f32, texture: Texture| Part {
            rect: Rect {
                x: rect.x + x,
                y: rect.y + y,
                w: texture.width as f32,
                h: texture.height as f32,
            },
            texture,
        };
        let initials = art::initials(&view.artist);
        if let Some(image) = fonts.line(Face::Display, 330, &initials, rgba(p.text))? {
            self.cover.push(at(34.0, 20.0, renderer.upload(&image)));
        }
        let triangle = renderer.upload(&art::triangle(48, 86, p.acc));
        self.cover.push(at(452.0, 470.0, triangle));
        if let Some(image) = fonts.line(Face::Sans, 28, "No artwork", [182, 172, 163, 255])? {
            self.cover.push(at(44.0, 512.0, renderer.upload(&image)));
        }
        Ok(())
    }

    /// State line, title, artist and album, stacked upward from the bottom of the column.
    fn column(&mut self, renderer: &Renderer, fonts: &Fonts, view: &View) -> Result<(), String> {
        let p = &view.palette;
        let upper = view.title.to_uppercase();
        let fitted = wrap::fit(
            &upper,
            &TITLE_SIZES,
            COLUMN_W,
            TITLE_MAX_H,
            TITLE_LINE,
            &|size, s| fonts.width(Face::Display, size, s),
        );
        let slot = fitted.size as f32 * TITLE_LINE;

        let sans = |size: i32, text: &str| {
            let w = |s: &str| fonts.width(Face::Sans, size, s);
            wrap::ellipsize(text, COLUMN_W, &w)
        };
        let artist = fonts.line(Face::Sans, 46, &sans(46, &view.artist), rgba(p.text))?;
        let album = fonts.line(
            Face::Sans,
            30,
            &sans(30, &view.album),
            rgba(mix(p.text, p.bg, 0.4)),
        )?;
        let word = if self.paused { "PAUSED" } else { "PLAYING" };
        let state = fonts.line(Face::Sans, 32, word, rgba(p.acc))?;

        let mut y = COLUMN_BOTTOM;
        let mut place = |scene: &mut Self, image: Option<crate::pixels::Rgba>, x: f32, gap: f32| {
            let Some(image) = image else { return };
            let texture = renderer.upload(&image);
            y -= texture.height as f32;
            let rect = Rect {
                x,
                y,
                w: texture.width as f32,
                h: texture.height as f32,
            };
            scene.texts.push(Part { texture, rect });
            y -= gap;
        };
        place(self, album, COLUMN_X, 6.0);
        place(self, artist, COLUMN_X, GAP);

        y -= slot * fitted.lines.len() as f32;
        let top = y;
        for (i, line) in fitted.lines.iter().enumerate() {
            let Some(image) = fonts.line(Face::Display, fitted.size, line, rgba(p.text))? else {
                continue;
            };
            let texture = renderer.upload(&image);
            let rect = Rect {
                x: COLUMN_X,
                y: top + slot * i as f32 + (slot - texture.height as f32) / 2.0,
                w: texture.width as f32,
                h: texture.height as f32,
            };
            self.texts.push(Part { texture, rect });
        }
        y -= GAP;

        // The state line: a glyph, then the word.
        let glyph_w = 26.0;
        if let Some(image) = state {
            y -= image.height as f32;
            self.glyph_at = Rect {
                x: COLUMN_X,
                y: y + (image.height as f32 - 26.0) / 2.0,
                w: glyph_w,
                h: 26.0,
            };
            let texture = renderer.upload(&image);
            let rect = Rect {
                x: COLUMN_X + glyph_w + 14.0,
                y,
                w: texture.width as f32,
                h: texture.height as f32,
            };
            self.texts.push(Part { texture, rect });
            if !self.paused {
                self.glyph = Some(Part {
                    texture: renderer.upload(&art::triangle(26, 26, p.acc)),
                    rect: self.glyph_at,
                });
            }
        }
        Ok(())
    }

    /// One frame. `progress` is 0 to 1 and is the only thing that moves between rebuilds.
    pub fn draw(&self, renderer: &Renderer, progress: f32) {
        let full = Rect {
            x: 0.0,
            y: 0.0,
            w: WIDTH as f32,
            h: HEIGHT as f32,
        };
        let [r, g, b] = self.tint.map(|c| f32::from(c) / 255.0);
        renderer.clear(self.clear);
        if let Some(room) = &self.room {
            renderer.draw(room, full, [1.0; 4]);
            renderer.fill(full, [r, g, b, ROOM_TINT]);
        }
        if let Some(vignette) = &self.vignette {
            renderer.draw(vignette, full, [1.0; 4]);
        }
        if self.paused {
            renderer.fill(full, [0.0, 0.0, 0.0, PAUSED_DIM]);
        }
        let alpha = if self.paused { PAUSED_COVER } else { 1.0 };
        if let Some(shadow) = &self.shadow {
            renderer.draw(&shadow.texture, shadow.rect, [1.0, 1.0, 1.0, alpha]);
        }
        for part in &self.cover {
            renderer.draw(&part.texture, part.rect, [1.0, 1.0, 1.0, alpha]);
        }
        for part in &self.texts {
            renderer.draw(&part.texture, part.rect, [1.0; 4]);
        }
        let [ar, ag, ab] = self.acc.map(|c| f32::from(c) / 255.0);
        if let Some(glyph) = &self.glyph {
            renderer.draw(&glyph.texture, glyph.rect, [1.0; 4]);
        } else if self.paused {
            let bar = Rect {
                w: 8.0,
                ..self.glyph_at
            };
            renderer.fill(bar, [ar, ag, ab, 1.0]);
            renderer.fill(
                Rect {
                    x: bar.x + 15.0,
                    ..bar
                },
                [ar, ag, ab, 1.0],
            );
        }
        if self.track {
            renderer.fill(PROGRESS, [1.0, 1.0, 1.0, 0.14]);
            let done = Rect {
                w: PROGRESS.w * progress.clamp(0.0, 1.0),
                ..PROGRESS
            };
            renderer.fill(done, [ar, ag, ab, 1.0]);
        }
    }
}
