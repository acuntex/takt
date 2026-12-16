//! The empty screens as textures and rectangles, built once per change and drawn every frame:
//! Takt's own room with the centre column of one empty screen, the swap between two of them and the
//! hand-over from the intro. A screen with a track is the new stage's (`plane::stage`).

use crate::art;
use crate::colours::{CREAM, NEON, NIGHT, SAND, SPLASH};
use crate::pixels::Rgba;
use std::rc::Rc;
use std::time::Instant;

use crate::draw::{tint, Block, Rect, Renderer, RoomLook, Texture};
use crate::layers::Layer;
use crate::motion::{self, Kind};
use crate::screen::{Empty, Mode, View};
use crate::stage::Lights;
use crate::text::{Face, Fonts};
use crate::wrap;
use crate::{empty, shapes};

/// The old playing screen's cover (side, top left corner at rest): the idle look's reference
/// until idle goes.
pub(crate) const COVER: f32 = 600.0;
pub(crate) const COVER_X: f32 = 150.0;
pub(crate) const COVER_Y: f32 = 190.0;
/// Where the intro's figure lands (left, top, side), the colours it settles into and the alpha its
/// stroke ends at.
pub type FigureTarget = ((f32, f32, f32), [u8; 3], [u8; 3], f32);

/// The brand room's picture: big enough that the GPU's own stretch of it shows no slope changes.
pub(crate) const ROOM_W: u32 = 480;
pub(crate) const ROOM_H: u32 = 270;

struct Part {
    texture: Rc<Texture>,
    rect: Rect,
    /// What the texture is multiplied by where the part is drawn in its own colour: text is a white
    /// picture; a picture that has its colours is drawn in white.
    color: [u8; 3],
}

/// White: a part drawn as its picture is.
const PLAIN: [u8; 3] = [255, 255, 255];

/// The pieces of an empty screen's centre column.
struct Brand {
    symbol: Part,
    symbol_dot: Part,
    title: Option<Part>,
    /// One line, or the restart screen's wrapped body.
    hint: Vec<Part>,
    identity: Option<Part>,
    identity_dot: Part,
    neon: bool,
    dots: Option<(Texture, [Rect; 3])>,
}

/// One empty screen: its room and its column.
pub struct Scene {
    room: Option<Texture>,
    brand: Option<Brand>,
}

impl Scene {
    /// The scene of an empty screen; a view with a track has none.
    pub fn build(renderer: &Renderer, fonts: &Fonts, view: &View) -> Result<Self, String> {
        match view.mode {
            Mode::Brand(kind) => Self::brand(renderer, fonts, view, kind),
            Mode::Playing | Mode::Paused | Mode::Offline => Err("no old scene for a track".into()),
        }
    }

    /// Takt's own background and the centre column of one empty screen.
    fn brand(renderer: &Renderer, fonts: &Fonts, view: &View, kind: Empty) -> Result<Self, String> {
        let room = renderer.upload(&art::brand_room(ROOM_W, ROOM_H));
        let words = empty::copy(kind, &view.server, &view.player);
        let max = 1500;
        let sans = |size: i32, text: &str| {
            let w = |s: &str| fonts.width(Face::Sans, size, s);
            wrap::ellipsize(text, max, &w)
        };
        let title = fonts.line(Face::Display, 110, words.title)?;
        let restart = kind == Empty::Restart;
        // The restart screen's body is a paragraph: wrapped, one picture per line.
        let hint_lines: Vec<String> = if restart {
            let w = |s: &str| fonts.width(Face::Sans, 38, s);
            wrap::wrap_lines(&words.hint, empty::BODY_WIDTH, &w)
        } else {
            vec![sans(38, &words.hint)]
        };
        let mut hint = Vec::new();
        for line in &hint_lines {
            hint.extend(fonts.line(Face::Sans, 38, line)?);
        }
        let identity = match &words.identity {
            Some(text) => fonts.line(Face::Sans, 30, &sans(30, text))?,
            None => None,
        };
        let size = |image: &Option<crate::pixels::Rgba>| {
            image
                .as_ref()
                .map_or((0.0, 0.0), |i| (i.width as f32, i.height as f32))
        };
        let sizes: Vec<(f32, f32)> = hint
            .iter()
            .map(|i| (i.width as f32, i.height as f32))
            .collect();
        let column = if restart {
            empty::restart_layout(size(&title), &sizes)
        } else {
            empty::layout(
                size(&title),
                sizes.first().copied().unwrap_or((0.0, 0.0)),
                identity.as_ref().map(|i| (i.width as f32, i.height as f32)),
            )
        };
        let part = |image: Option<crate::pixels::Rgba>, rect: Rect, color| {
            image.map(|image| Part {
                texture: renderer.upload(&image).into(),
                rect,
                color,
            })
        };
        let symbol = empty::SYMBOL as u32;
        let brand = Brand {
            symbol: Part {
                texture: renderer.upload(&shapes::symbol(symbol)).into(),
                rect: column.symbol,
                color: PLAIN,
            },
            symbol_dot: Part {
                texture: renderer.upload(&shapes::disc(19 * symbol / 100)).into(),
                rect: Rect {
                    x: column.symbol.x + column.symbol.w * 0.405,
                    y: column.symbol.y + column.symbol.h * 0.725,
                    w: column.symbol.w * 0.19,
                    h: column.symbol.h * 0.19,
                },
                color: PLAIN,
            },
            title: part(title, column.title, CREAM),
            hint: hint
                .into_iter()
                .zip(column.body.iter().copied())
                .map(|(image, rect)| Part {
                    texture: renderer.upload(&image).into(),
                    rect,
                    color: SAND,
                })
                .collect(),
            identity: part(identity, column.identity, SAND),
            identity_dot: Part {
                texture: renderer
                    .upload(&shapes::disc(empty::IDENTITY_DOT as u32))
                    .into(),
                rect: column.identity_dot,
                color: PLAIN,
            },
            neon: words.neon,
            dots: words.dots.then(|| {
                (
                    renderer.upload(&shapes::disc(empty::DOT as u32)),
                    column.dots,
                )
            }),
        };
        Ok(Self {
            room: Some(room),
            brand: Some(brand),
        })
    }

    /// The empty screen's centre column, `ms` after it appeared, at the opacity `fade` (the symbol at
    /// `symbol`, which stays when one empty screen replaces another); the dots pulse.
    pub fn brand_column(&self, renderer: &Renderer, ms: f32, fade: f32, symbol: f32) {
        if !renderer.layer(Layer::Brand) {
            return;
        }
        let Some(brand) = &self.brand else { return };
        let symbol_tint = |c| tint(c, symbol);
        let tint = |c, alpha: f32| tint(c, alpha * fade);
        renderer.draw(&brand.symbol.texture, brand.symbol.rect, symbol_tint(CREAM));
        renderer.draw(
            &brand.symbol_dot.texture,
            brand.symbol_dot.rect,
            symbol_tint(NEON),
        );
        for part in brand
            .title
            .iter()
            .chain(&brand.hint)
            .chain(brand.identity.iter())
        {
            renderer.draw(&part.texture, part.rect, tint(part.color, 1.0));
        }
        if brand.identity.is_some() {
            let colour = if brand.neon { NEON } else { SAND };
            renderer.draw(
                &brand.identity_dot.texture,
                brand.identity_dot.rect,
                tint(colour, 1.0),
            );
        }
        if let Some((texture, rects)) = &brand.dots {
            for (i, rect) in rects.iter().enumerate() {
                let (alpha, scale) = motion::dot_pulse(ms, i);
                let grown = rect.scaled(scale);
                renderer.draw(texture, grown, tint(CREAM, alpha));
            }
        }
    }

    /// Where the logo is (left, top, side) and the colours it has: the intro's big figure, the same
    /// figure, lands on it.
    fn flight_target(&self) -> Option<FigureTarget> {
        let rect = self.brand.as_ref()?.symbol.rect;
        Some(((rect.x, rect.y, rect.w), CREAM, NEON, 1.0))
    }

    /// A scene without pictures, for the tests of the stage.
    #[cfg(test)]
    fn blank() -> Self {
        Self {
            room: None,
            brand: None,
        }
    }

    /// The room at `alpha` (`base`: the opaque first layer, over the clear colour).
    fn room(&self, renderer: &Renderer, alpha: f32, base: bool, block: Option<Block>) {
        if !renderer.layer(Layer::Room) {
            if base {
                renderer.clear(NIGHT);
            }
            return;
        }
        let (shadow_box, _) = crate::shadow::placed(block);
        let look = RoomLook {
            tint: NIGHT.map(|c| f32::from(c) / 255.0),
            tint_amount: 0.0,
            vignette: 0.0,
            dim: 0.0,
            alpha: if base { 1.0 } else { alpha },
            shadow: 0.0,
            shadow_box,
            lights: Lights::OFF,
        };
        if base {
            renderer.clear(NIGHT);
        }
        if let Some(room) = &self.room {
            renderer.room(room, look);
        }
    }
}

/// An empty screen that is leaving: when it started, the opacity it had then and when it had
/// appeared (its dots go on pulsing while it fades).
struct Leaving {
    scene: Scene,
    since: Instant,
    from: f32,
    born: Instant,
}

impl Leaving {
    fn alpha(&self, now: Instant) -> f32 {
        let ms = now.saturating_duration_since(self.since).as_secs_f32() * 1000.0;
        motion::swap_out(Kind::EmptySwap, self.from, ms)
    }
}

/// Leaving scenes kept besides the shown one.
const MAX_LEAVING: usize = 2;

struct Entry {
    revision: u64,
    /// Which empty screen it is.
    brand: u8,
    scene: Scene,
    since: Instant,
    kind: Kind,
}

/// The empty screen on screen and, during a swap, the ones leaving it.
#[derive(Default)]
pub struct Stage {
    shown: Option<Entry>,
    /// Scenes on their way out, oldest first.
    leaving: Vec<Leaving>,
    /// When the hand-over from the intro began (see `handover`); `None` once it is over.
    hand_over: Option<Instant>,
    /// The pictures of the hand-over, made on first use.
    art: std::cell::OnceCell<HandOverArt>,
}

/// A round light: white with an alpha that falls smoothly from the middle to the edge.
fn soft_disc(side: u32) -> Rgba {
    let mut image = Rgba {
        width: side,
        height: side,
        data: vec![255; (side * side * 4) as usize],
    };
    let half = side as f32 / 2.0;
    for y in 0..side {
        for x in 0..side {
            let (dx, dy) = (x as f32 + 0.5 - half, y as f32 + 0.5 - half);
            let t = (1.0 - (dx * dx + dy * dy).sqrt() / half).clamp(0.0, 1.0);
            let alpha = t * t * (3.0 - 2.0 * t);
            image.data[((y * side + x) * 4 + 3) as usize] = (alpha * 255.0).round() as u8;
        }
    }
    image
}

/// The veil that lets the room bloom from a point, and the dot's light.
struct HandOverArt {
    veil: Texture,
    light: Texture,
}

impl HandOverArt {
    fn new(renderer: &Renderer) -> Self {
        // White with an alpha that is 0 inside and rises to 1 from `FEATHER` of the radius.
        const SIDE: u32 = 128;
        const FEATHER: f32 = crate::handover::VEIL_FEATHER;
        let mut veil = Rgba {
            width: SIDE,
            height: SIDE,
            data: vec![255; (SIDE * SIDE * 4) as usize],
        };
        for y in 0..SIDE {
            for x in 0..SIDE {
                let (dx, dy) = (x as f32 + 0.5 - 64.0, y as f32 + 0.5 - 64.0);
                let t = (((dx * dx + dy * dy).sqrt() / 64.0 - FEATHER) / (1.0 - FEATHER))
                    .clamp(0.0, 1.0);
                let smooth = t * t * (3.0 - 2.0 * t);
                veil.data[((y * SIDE + x) * 4 + 3) as usize] = (smooth * 255.0).round() as u8;
            }
        }
        Self {
            veil: renderer.upload(&veil),
            light: renderer.upload(&soft_disc(128)),
        }
    }

    /// The splash colour over everything the bloom has not reached yet.
    fn veil(&self, renderer: &Renderer, h: f32) {
        let [r, g, b] = SPLASH.map(|c| f32::from(c) / 255.0);
        let colour = [r, g, b, 1.0];
        let reach = crate::handover::veil_half_size(h);
        let (cx, cy) = crate::handover::ORIGIN;
        let (left, right) = ((cx - reach).max(0.0), (cx + reach).min(1920.0));
        let (top, bottom) = ((cy - reach).max(0.0), (cy + reach).min(1080.0));
        let fill = |x: f32, y: f32, w: f32, h: f32| {
            if w > 0.0 && h > 0.0 {
                renderer.fill(Rect { x, y, w, h }, colour);
            }
        };
        fill(0.0, 0.0, 1920.0, top);
        fill(0.0, bottom, 1920.0, 1080.0 - bottom);
        fill(0.0, top, left, bottom - top);
        fill(right, top, 1920.0 - right, bottom - top);
        if reach > 0.0 {
            renderer.draw(
                &self.veil,
                Rect {
                    x: cx - reach,
                    y: cy - reach,
                    w: 2.0 * reach,
                    h: 2.0 * reach,
                },
                colour,
            );
        }
    }

    /// The dot's light: a neon disc that grows and fades.
    fn light(&self, renderer: &Renderer, alpha: f32, radius: f32) {
        if alpha <= 0.0 {
            return;
        }
        let [r, g, b] = NEON.map(|c| f32::from(c) / 255.0);
        let (cx, cy) = crate::handover::ORIGIN;
        renderer.draw(
            &self.light,
            Rect {
                x: cx - radius,
                y: cy - radius,
                w: 2.0 * radius,
                h: 2.0 * radius,
            },
            [r, g, b, alpha],
        );
    }
}

impl Stage {
    /// Drops every scene: the next one comes as the first, with nothing to change from.
    pub fn forget(&mut self) {
        self.shown = None;
        self.leaving.clear();
    }

    /// Whether a scene is shown yet.
    pub fn has_scene(&self) -> bool {
        self.shown.is_some()
    }

    /// The dot's light while the first screen is awaited.
    pub fn waiting_light(&self, renderer: &Renderer, alpha: f32, radius: f32) {
        self.art
            .get_or_init(|| HandOverArt::new(renderer))
            .light(renderer, alpha, radius);
    }

    /// Whether the shown scene is not the one `view` asks for.
    pub fn stale(&self, view: &View) -> bool {
        self.shown
            .as_ref()
            .is_none_or(|e| e.revision != view.revision)
    }

    /// Builds a scene for `view` when it differs from the shown one and starts the swap.
    pub fn update(
        &mut self,
        view: &View,
        build: impl FnOnce() -> Result<Scene, String>,
        now: Instant,
    ) -> Result<(), String> {
        if self
            .shown
            .as_ref()
            .is_some_and(|e| e.revision == view.revision)
        {
            return Ok(());
        }
        let brand = match view.mode {
            Mode::Brand(kind) => 1 + kind as u8,
            Mode::Playing | Mode::Paused | Mode::Offline => 0,
        };
        let scene = build()?;
        self.change(view.revision, brand, scene, now);
        Ok(())
    }

    /// Shows `scene`: a cut, or a swap from another empty screen.
    fn change(&mut self, revision: u64, brand: u8, scene: Scene, now: Instant) {
        let old = self.shown.take();
        let kind = motion::kind(old.as_ref().map(|e| e.brand), brand);
        match (kind, old) {
            (Kind::Cut, _) | (_, None) => self.leaving.clear(),
            (Kind::EmptySwap, Some(old)) => {
                // A scene still arriving leaves from where it is; the ones already leaving go on.
                let ms = Self::elapsed(&old, now);
                let from = if old.kind == Kind::EmptySwap && ms < motion::DONE_MS {
                    motion::swap_in(old.kind, ms)
                } else {
                    1.0
                };
                self.leaving.push(Leaving {
                    scene: old.scene,
                    since: now,
                    from,
                    born: old.since,
                });
                let extra = self.leaving.len().saturating_sub(MAX_LEAVING);
                self.leaving.drain(..extra);
            }
        }
        self.shown = Some(Entry {
            revision,
            brand,
            scene,
            since: now,
            kind,
        });
    }

    fn elapsed(entry: &Entry, now: Instant) -> f32 {
        now.saturating_duration_since(entry.since).as_secs_f32() * 1000.0
    }

    /// Drops the leaving scenes once the swap is over.
    pub fn advance(&mut self, now: Instant) {
        if let Some(entry) = &self.shown {
            if Self::elapsed(entry, now) >= motion::DONE_MS {
                self.leaving.clear();
            }
        }
    }

    pub fn in_transition(&self) -> bool {
        !self.leaving.is_empty()
    }

    /// Starts the hand-over from the intro at `at`: the room blooms from the dot and the column
    /// comes in (see `handover`).
    pub fn start_hand_over(&mut self, at: Instant) {
        self.hand_over = Some(at);
        // Whatever the first scene replaced (the empty screen shown while it was built) was never
        // seen: it must not fade out under the bloom or after it.
        self.leaving.clear();
        if let Some(entry) = &mut self.shown {
            entry.kind = Kind::Cut;
            entry.since = at;
        }
    }

    /// How long the hand-over has been going, while it is.
    fn hand_over_ms(&self, now: Instant) -> Option<f32> {
        let ms = now.saturating_duration_since(self.hand_over?).as_secs_f32() * 1000.0;
        (ms < crate::handover::DONE_MS).then_some(ms)
    }

    /// Where the intro's figure lands on the shown scene (see `Scene::flight_target`).
    pub fn flight_target(&self) -> Option<FigureTarget> {
        self.shown.as_ref()?.scene.flight_target()
    }

    /// When the running transition started.
    pub fn started(&self) -> Option<Instant> {
        self.shown.as_ref().map(|e| e.since)
    }

    /// The empty screen, its column moved by `block` (the idle look).
    pub fn draw(&self, renderer: &Renderer, now: Instant, block: Option<Block>) {
        let Some(entry) = &self.shown else { return };
        let ms = Self::elapsed(entry, now);
        let scene = &entry.scene;
        if let Some(h) = self.hand_over_ms(now) {
            self.draw_hand_over(renderer, scene, h);
            return;
        }
        scene.room(renderer, 1.0, true, block);
        renderer.set_block(block);
        for old in &self.leaving {
            let born = now.saturating_duration_since(old.born).as_secs_f32() * 1000.0;
            old.scene.brand_column(renderer, born, old.alpha(now), 0.0);
        }
        let alpha = match entry.kind {
            Kind::EmptySwap => motion::swap_in(entry.kind, ms),
            Kind::Cut => (ms / 600.0).clamp(0.0, 1.0),
        };
        let symbol = if entry.kind == Kind::EmptySwap {
            1.0
        } else {
            alpha
        };
        scene.brand_column(renderer, ms, alpha, symbol);
        renderer.set_block(None);
    }

    /// The first screen after the intro: the dot turns the room on (see `handover`).
    fn draw_hand_over(&self, renderer: &Renderer, scene: &Scene, h: f32) {
        let art = self.art.get_or_init(|| HandOverArt::new(renderer));
        renderer.set_block(Some(Block {
            scale: crate::handover::exhale(h),
            dx: 0.0,
            dy: 0.0,
            alpha: 1.0,
        }));
        scene.room(renderer, 1.0, true, None);
        renderer.set_block(None);
        art.veil(renderer, h);
        let (radius, alpha) = crate::handover::dot_light(h);
        art.light(renderer, alpha, radius);
        // Its column comes in with the title's line, and its logo shows where the intro's figure
        // has landed on it.
        let symbol = if h >= crate::intro::FLIGHT_MS {
            1.0
        } else {
            0.0
        };
        scene.brand_column(renderer, h, crate::handover::text(1, h).alpha, symbol);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_kinds_of_empty_screen_crossfade_and_the_same_one_does_not() {
        let t0 = Instant::now();
        let mut stage = Stage::default();
        stage.change(1, 1, Scene::blank(), t0);
        stage.change(2, 2, Scene::blank(), t0);
        assert_eq!(stage.shown.as_ref().map(|e| e.kind), Some(Kind::EmptySwap));
        assert_eq!(stage.leaving.len(), 1);
        stage.change(3, 2, Scene::blank(), t0);
        assert!(stage.leaving.is_empty(), "the same screen is a cut");
    }
}
