//! Draws a screen without a track on the stage: the resting sky with its ring, the floor, the
//! title with its hint and identity below the plane, the running dots, the key hints and the logo.

use super::colours::Scenes;
use super::controls::{hint_slide, HINT};
use super::figure::Figure;
use super::layout::Layout;
use super::legend;
use super::legend_draw::Legends;
use super::sky::Sky;
use super::splash::Splash;
use super::stage::Words;
use super::{cover, empty, floor, title};
use crate::batch::Batch;
use crate::colours::{BRAND_DUSK, CREAM, EMPTY_DOTS, NEON, SAND};
use crate::draw::{tint, Rect, Renderer};
use crate::draw::{HEIGHT, WIDTH};
use crate::layers::Layer;
use crate::palette::{mix, scale};
use crate::screen::Empty;
use crate::text::Fonts;

/// The unlit dots' and the identity's share of their colour.
const DOT_DIM: f32 = 0.35;
const IDENTITY_DIM: f32 = 0.85;
/// The whole screen, for the sky inside the circle.
const SCREEN: Rect = Rect {
    x: 0.0,
    y: 0.0,
    w: WIDTH as f32,
    h: HEIGHT as f32,
};

/// What the screens without a track keep from frame to frame.
pub(super) struct EmptyScreen {
    sky: Sky,
    /// The key hints.
    keys: Legends,
    batch: Batch,
}

/// What one frame of the splash shows.
pub(super) struct SplashFrame<'a> {
    pub layout: Layout,
    pub splash: &'a Splash,
    pub figure: &'a Figure,
    /// Outside and inside the circle of a track's colours.
    pub scenes: Scenes<'a>,
}

/// What one frame of an empty screen shows.
pub(super) struct Frame<'a> {
    pub kind: Empty,
    pub layout: Layout,
    /// Since the stage began: the ring and the running dot.
    pub seconds: f32,
    /// The words' pictures, once they are made.
    pub words: Option<&'a Words>,
    /// The stage's figure, in the logo's pose.
    pub figure: &'a Figure,
    /// How far the key hints are in (they give way to the controls and Settings).
    pub hints: f32,
    /// The share of the resting dots' radii.
    pub grow: f32,
}

impl EmptyScreen {
    pub fn new() -> Self {
        Self {
            sky: Sky::resting(EMPTY_DOTS),
            keys: Legends::new(),
            batch: Batch::default(),
        }
    }

    pub fn draw(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        frame: &Frame,
        scenes: Scenes,
    ) -> Result<(), String> {
        let layout = frame.layout;
        let words = empty::copy(frame.kind, "", "");
        renderer.clear(scenes.old.sky);
        if renderer.layer(Layer::Sky) {
            self.batch.clear();
            self.batch.rect(SCREEN, 0.0, scenes.ink(|s| s.sky));
            let ring = words.ring.then(|| empty::ring(frame.seconds));
            self.sky
                .draw_ring(&mut self.batch, layout, ring, f32::INFINITY, frame.grow);
            frame
                .figure
                .cut_out(&mut self.batch, layout.figure(), scenes);
            renderer.batch(&self.batch);
            if let Some((texture, left, top)) = frame.words.and_then(|w| w.cut_out.as_ref()) {
                let rect = Rect {
                    x: layout.x(title::X) + left,
                    y: layout.plane() + top,
                    w: texture.width as f32,
                    h: texture.height as f32,
                };
                renderer.draw(texture, rect, scenes.ink(|s| s.sky));
            }
        }
        if renderer.layer(Layer::Floor) {
            self.batch.clear();
            let (whole, _) = floor::rects(layout, 0.0);
            self.batch.rect(whole, 0.0, scenes.ink(|s| s.floor));
            renderer.batch(&self.batch);
        }
        if let Some(shown) = frame.words {
            self.words(renderer, frame, shown, words.dots);
        }
        if frame.hints > 0.0 {
            self.legends(renderer, fonts, frame.kind, frame.hints)?;
        }
        if renderer.layer(Layer::Figure) {
            self.batch.clear();
            frame.figure.draw(&mut self.batch, layout.figure(), scenes);
            renderer.batch(&self.batch);
        }
        Ok(())
    }

    /// The resting dots at the share `grow` of their radii, without their ring: on a track's stage
    /// as they shrink away.
    pub fn rest(&self, batch: &mut Batch, layout: Layout, grow: f32) {
        self.sky.draw_ring(batch, layout, None, f32::INFINITY, grow);
    }

    /// The splash: the dark, the resting dots as far as its front, the neon line, the floor as far
    /// as it has dropped in, and the figure. Colours by the circle the renderer holds.
    pub fn draw_splash(&mut self, renderer: &Renderer, frame: &SplashFrame) {
        let (layout, scenes) = (frame.layout, frame.scenes);
        renderer.clear(scenes.old.sky);
        if renderer.layer(Layer::Sky) {
            self.batch.clear();
            self.batch.rect(SCREEN, 0.0, scenes.ink(|s| s.sky));
            let front = frame.splash.front();
            self.sky
                .draw_ring(&mut self.batch, layout, None, front, 1.0);
            frame
                .figure
                .cut_out(&mut self.batch, layout.figure(), scenes);
            renderer.batch(&self.batch);
        }
        if renderer.layer(Layer::Floor) {
            self.batch.clear();
            if let Some(floor) = frame.splash.floor(layout) {
                self.batch.rect(floor, 0.0, scenes.ink(|s| s.floor));
            }
            if let Some(line) = frame.splash.line(layout) {
                self.batch.rect(line, 0.0, tint(NEON, 1.0));
            }
            renderer.batch(&self.batch);
        }
        if renderer.layer(Layer::Figure) {
            self.batch.clear();
            frame.figure.draw(&mut self.batch, layout.figure(), scenes);
            renderer.batch(&self.batch);
        }
    }

    fn words(&mut self, renderer: &Renderer, frame: &Frame, shown: &Words, dots: bool) {
        let layout = frame.layout;
        let (fitted, lines) = &shown.title;
        let x = layout.x(title::X);
        if renderer.layer(Layer::Title) {
            for (line, y) in lines.iter().zip(title::baselines(layout, fitted)) {
                if let Some(line) = line {
                    line.draw(renderer, (x, y), tint(CREAM, 1.0));
                }
            }
            if let (true, Some(Some(last))) = (dots, lines.last()) {
                self.batch.clear();
                let lit = empty::lit_dot(frame.seconds);
                let from = x + last.width() + empty::DOT_AFTER;
                for k in 0..3 {
                    let (radius, colour) = if k == lit {
                        (empty::DOT_LIT, CREAM)
                    } else {
                        (empty::DOT_UNLIT, scale(CREAM, DOT_DIM))
                    };
                    let at = (
                        from + k as f32 * empty::DOT_PITCH,
                        layout.plane() - empty::DOT_ABOVE,
                    );
                    self.batch.disc(at, radius, 0.0, tint(colour, 1.0));
                }
                renderer.batch(&self.batch);
            }
        }
        if !renderer.layer(Layer::Texts) {
            return;
        }
        let (left, pitch) = if frame.kind == Empty::Restart {
            (layout.x(cover::X), empty::BODY_PITCH)
        } else {
            (x, empty::HINT_PITCH)
        };
        let first = layout.plane() + empty::HINT_BELOW;
        for (i, line) in shown.hint.iter().enumerate() {
            if let Some(line) = line {
                line.draw(renderer, (left, first + i as f32 * pitch), tint(SAND, 1.0));
            }
        }
        if let Some(identity) = &shown.identity {
            let y = first + shown.hint.len() as f32 * pitch + empty::IDENTITY_GAP;
            let dot = if frame.kind == Empty::Nothing {
                NEON
            } else {
                SAND
            };
            self.batch.clear();
            let centre = (x + empty::IDENTITY_DOT, y - empty::IDENTITY_DOT - 1.0);
            self.batch
                .disc(centre, empty::IDENTITY_DOT, 0.0, tint(dot, 1.0));
            renderer.batch(&self.batch);
            identity.draw(
                renderer,
                (x + empty::IDENTITY_WORDS, y),
                tint(scale(SAND, IDENTITY_DIM), 1.0),
            );
        }
    }

    /// The key hints of `kind`: at the left under nothing playing, at the right under the restart
    /// hint, none under the others.
    fn legends(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        kind: Empty,
        amount: f32,
    ) -> Result<(), String> {
        let (items, edge, right): (&[legend::Item], _, _) = match kind {
            Empty::Nothing => (&legend::NOTHING, legend::LEFT, false),
            Empty::Restart => (&legend::RESTART, legend::RIGHT, true),
            _ => return Ok(()),
        };
        let colour = mix(BRAND_DUSK, CREAM, HINT);
        self.keys.draw(
            renderer,
            fonts,
            items,
            (edge, right),
            colour,
            hint_slide(amount),
        )
    }
}
