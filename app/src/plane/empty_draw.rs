//! Draws a screen without a track on the stage: the resting sky with its ring, the floor, the
//! title with its hint and identity below the plane, the running dots, the key hints and the logo.

use super::colours::{without_track, Scenes};
use super::figure::Figure;
use super::layout::Layout;
use super::legend::{self, Cap};
use super::sky::Sky;
use super::splash::Splash;
use super::stage::Words;
use super::{cover, empty, floor, title};
use crate::batch::Batch;
use crate::colours::{BRAND_DUSK, CREAM, EMPTY_DOTS, NEON, SAND};
use crate::draw::{tint, Rect, Renderer};
use crate::draw::{HEIGHT, WIDTH};
use crate::label::Label;
use crate::layers::Layer;
use crate::palette::{mix, scale};
use crate::screen::Empty;
use crate::text::{Face, Fonts};

/// The unlit dots' and the identity's share of their colour, and the legends' way from the floor to
/// cream.
const DOT_DIM: f32 = 0.35;
const IDENTITY_DIM: f32 = 0.85;
const LEGEND: f32 = 0.55;

/// What the screens without a track keep from frame to frame.
pub(super) struct EmptyScreen {
    sky: Sky,
    /// The words on the caps and beside them.
    keys: [(Label, Label); 3],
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
    /// The stage's figure, in the logo's pose; `None` leaves it out.
    pub figure: Option<&'a Figure>,
    /// Whether the key hints show (not under the controls or Settings).
    pub hints: bool,
}

impl EmptyScreen {
    pub fn new() -> Self {
        Self {
            sky: Sky::resting(EMPTY_DOTS),
            keys: std::array::from_fn(|_| (Label::new(), Label::new())),
            batch: Batch::default(),
        }
    }

    pub fn draw(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        frame: &Frame,
    ) -> Result<(), String> {
        let colours = without_track();
        let layout = frame.layout;
        let words = empty::copy(frame.kind, "", "");
        renderer.clear(colours.sky);
        if renderer.layer(Layer::Sky) {
            self.batch.clear();
            let ring = words.ring.then(|| empty::ring(frame.seconds));
            self.sky
                .draw_ring(&mut self.batch, layout, ring, f32::INFINITY);
            if let Some(figure) = frame.figure {
                figure.cut_out(&mut self.batch, layout.figure(), &colours);
            }
            renderer.batch(&self.batch);
            if let Some((texture, left, top)) = frame.words.and_then(|w| w.cut_out.as_ref()) {
                let rect = Rect {
                    x: layout.x(title::X) + left,
                    y: layout.plane() + top,
                    w: texture.width as f32,
                    h: texture.height as f32,
                };
                renderer.draw(texture, rect, tint(colours.sky, 1.0));
            }
        }
        if renderer.layer(Layer::Floor) {
            self.batch.clear();
            let (whole, _) = floor::rects(layout, 0.0);
            self.batch.rect(whole, 0.0, tint(colours.floor, 1.0));
            renderer.batch(&self.batch);
        }
        if let Some(shown) = frame.words {
            self.words(renderer, frame, shown, words.dots);
        }
        if frame.hints {
            self.legends(renderer, fonts, frame.kind)?;
        }
        if let (Some(figure), true) = (frame.figure, renderer.layer(Layer::Figure)) {
            self.batch.clear();
            figure.draw(&mut self.batch, layout.figure(), &colours);
            renderer.batch(&self.batch);
        }
        Ok(())
    }

    /// The splash: the dark, the resting dots as far as its front, the neon line, the floor as far
    /// as it has dropped in, and the figure. Colours by the circle the renderer holds.
    pub fn draw_splash(&mut self, renderer: &Renderer, frame: &SplashFrame) {
        let (layout, scenes) = (frame.layout, frame.scenes);
        renderer.clear(scenes.old.sky);
        if renderer.layer(Layer::Sky) {
            self.batch.clear();
            let screen = Rect {
                x: 0.0,
                y: 0.0,
                w: WIDTH as f32,
                h: HEIGHT as f32,
            };
            self.batch.rect(screen, 0.0, scenes.ink(|s| s.sky));
            let front = frame.splash.front();
            self.sky.draw_ring(&mut self.batch, layout, None, front);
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
    fn legends(&mut self, renderer: &Renderer, fonts: &Fonts, kind: Empty) -> Result<(), String> {
        let (items, edge, right): (&[legend::Item], _, _) = match kind {
            Empty::Nothing => (&legend::NOTHING, legend::LEFT, false),
            Empty::Restart => (&legend::RESTART, legend::RIGHT, true),
            _ => return Ok(()),
        };
        let colour = mix(BRAND_DUSK, CREAM, LEGEND);
        let width = |label: &Label| label.texture.as_ref().map_or(0.0, |t| t.width as f32);
        let mut widths = Vec::with_capacity(items.len());
        for (item, (cap, word)) in items.iter().zip(&mut self.keys) {
            if let Some(text) = item.cap.word() {
                cap.set_tracked(
                    renderer,
                    fonts,
                    Face::Sans,
                    legend::CAP_SIZE,
                    legend::TRACK,
                    text,
                    colour,
                )?;
            }
            word.set_tracked(
                renderer,
                fonts,
                Face::Sans,
                legend::WORD_SIZE,
                legend::TRACK,
                item.word,
                colour,
            )?;
            let cap_word = item.cap.word().map_or(0.0, |_| width(cap));
            widths.push((item.cap.width(cap_word), width(word)));
        }
        let places = legend::place(&widths, edge, right);
        for ((item, labels), (&(cap_w, _), &(cap_x, word_x))) in
            items.iter().zip(&self.keys).zip(widths.iter().zip(&places))
        {
            let (cap, word) = labels;
            self.batch.clear();
            key(&mut self.batch, item.cap, (cap_x, cap_w), colour);
            renderer.batch(&self.batch);
            if item.cap.word().is_some() {
                centred(renderer, cap, cap_x + (cap_w - width(cap)) / 2.0);
            }
            centred(renderer, word, word_x);
        }
        Ok(())
    }
}

/// A label on the legends' middle line, from `x`.
fn centred(renderer: &Renderer, label: &Label, x: f32) {
    if let Some(t) = &label.texture {
        let (w, h) = (t.width as f32, t.height as f32);
        let y = (legend::Y - h / 2.0).round();
        renderer.draw(t, Rect { x, y, w, h }, tint(label.color(), 1.0));
    }
}

/// A key cap: the outline pill, and on it the arrows of `Cap::LeftRight`.
fn key(batch: &mut Batch, cap: Cap, (x, w): (f32, f32), colour: [u8; 3]) {
    let r = legend::HEIGHT / 2.0;
    let (a, b) = ((x + r, legend::Y), (x + w - r, legend::Y));
    batch.capsule(a, b, r, 0.0, tint(colour, 1.0));
    batch.capsule(a, b, r - legend::OUTLINE, 0.0, tint(BRAND_DUSK, 1.0));
    if cap == Cap::LeftRight {
        let s = legend::ARROW;
        for (i, way) in [-1.0_f32, 1.0].into_iter().enumerate() {
            let centre = x + legend::ARROW_X + i as f32 * legend::ARROW_PITCH;
            let tip = (centre + way * s * 0.8, legend::Y);
            let back = centre - way * s * 0.8;
            let points = [tip, (back, legend::Y - s), (back, legend::Y + s)];
            batch.polygon(&points, 0.0, tint(colour, 1.0));
        }
    }
}
