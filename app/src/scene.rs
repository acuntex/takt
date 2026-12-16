//! The playing screen as textures and rectangles, built once per change and drawn every frame.
//!
//! Layout and numbers are the mockup's: cover 600 px at (150, 190), text column from x = 870,
//! 954 px wide, bottom-aligned at y = 710, progress line at y = 748.

use crate::anim::{Curve, Tween};
use crate::art;
use crate::colours::{CREAM, DANGER, NEON, NIGHT, SAND, SPLASH};
use crate::memo::Memo;
use crate::pixels::Rgba;
use crate::plan::{self, Line, Plan, Spec, Text};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver};
use std::thread;
use std::time::Instant;

use crate::draw::{tint, Block, Rect, Renderer, RoomLook, Texture};
use crate::figure::Dot;
use crate::figure_draw::FigureArt;
use crate::layers::Layer;
use crate::motion::{self, Kind, Pose, Shown};
use crate::react::Reaction;
use crate::screen::{Cover, Empty, Mode, View};
use crate::stage::Lights;
use crate::text::{Face, Fonts};
use crate::wrap;
use crate::{empty, shapes};

pub(crate) const COVER: f32 = 600.0;
/// The cover's top left corner at rest: the one place the layout is written down (the idle figure
/// and the glow derive from it).
pub(crate) const COVER_X: f32 = 150.0;
pub(crate) const COVER_Y: f32 = 190.0;
/// How far the hit ring's halo reaches beyond the cover's edge in its picture.
const HALO_MARGIN: f32 = 100.0;
const COLUMN_X: f32 = 870.0;
pub(crate) const COLUMN_W: i32 = 954;
const COLUMN_BOTTOM: f32 = 710.0;
pub(crate) const TITLE_SIZES: [i32; 11] = [124, 120, 116, 112, 108, 104, 100, 96, 92, 88, 84];
pub(crate) const TITLE_MAX_H: i32 = 330;
pub(crate) const TITLE_LINE: f32 = 1.02;
const PROGRESS: Rect = Rect {
    x: COLUMN_X,
    y: 748.0,
    w: COLUMN_W as f32,
    h: 6.0,
};
/// What a paused cover and the room behind it give up.
const PAUSED_COVER: f32 = 0.62;
const PAUSED_DIM: f32 = 0.22;
/// The ranges the retarget rule measures against: playing to paused is a full move (700 ms and
/// 1400 ms), and the larger offline move takes the same time.
const COVER_SPAN: f32 = 1.0 - PAUSED_COVER;
const DIM_SPAN: f32 = PAUSED_DIM;
/// The state word and glyph crossfade.
const WORD_FADE_MS: f32 = 200.0;
/// The same for a lost link.
const OFFLINE_COVER: f32 = 0.35;
const OFFLINE_DIM: f32 = 0.55;
/// Where the intro's figure lands (left, top, side), the colours it settles into and the alpha its
/// stroke ends at.
pub type FigureTarget = ((f32, f32, f32), [u8; 3], [u8; 3], f32);

/// The status figure's side, and the gap between the state word and it.
const FIGURE: u32 = 32;
const FIGURE_GAP: f32 = 20.0;
/// The figure's stroke opacity: the text colour, quiet.
const FIGURE_STROKE: f32 = 0.35;
/// The idle dancer's stroke: lighter than the status figure's (spec 8.7).
const IDLE_FIGURE_STROKE: f32 = 0.85;
/// How far the cover grows at the peak of a beat's nod (and shrinks in its dip, by a quarter of it).
const NOD_SCALE: f32 = 0.035;
const ROOM_TINT: f32 = 0.52;
/// The room picture: the blurred cover spread over the screen, big enough that the GPU's own
/// stretch of it shows no slope changes.
pub(crate) const ROOM_W: u32 = 480;
pub(crate) const ROOM_H: u32 = 270;
const GAP: f32 = 22.0;

/// The pictures that depend on constants only (sizes), built on first use and then shared by every
/// scene: rasterising them anew with each track took over a second on the TV. Their pixels are
/// made by a thread started with the app, so not even the first track waits for them.
pub struct Fixed {
    figures: Memo<u32, FigureArt>,
    halos: Memo<u32, Texture>,
    sheens: Memo<(), Texture>,
    ahead: Receiver<Rasters>,
    rasters: RefCell<Option<Rasters>>,
}

/// The pixels the first scene needs, rasterised ahead.
struct Rasters {
    idle: (u32, (Rgba, Rgba)),
    status: (u32, (Rgba, Rgba)),
    halo: (u32, Rgba),
    sheen: Rgba,
}

/// The side the idle dancer is rasterised at.
fn idle_side() -> u32 {
    (crate::idle::FIGURE / crate::idle::SCALE).ceil() as u32
}

impl Fixed {
    pub fn new() -> Self {
        let (tx, ahead) = channel();
        thread::spawn(move || {
            let margin = HALO_MARGIN as u32;
            let _ = tx.send(Rasters {
                idle: (idle_side(), FigureArt::rasterise(idle_side())),
                status: (FIGURE, FigureArt::rasterise(FIGURE)),
                halo: (margin, shapes::halo(COVER as u32, margin, 18.0)),
                sheen: shapes::sheen(COVER as u32, 10.0),
            });
        });
        Self {
            figures: Memo::new(),
            halos: Memo::new(),
            sheens: Memo::new(),
            ahead,
            rasters: RefCell::new(None),
        }
    }

    /// Whether the rasters made ahead are done, so that building a scene does not wait for them.
    pub fn ready(&self) -> bool {
        let mut rasters = self.rasters.borrow_mut();
        if rasters.is_none() {
            match self.ahead.try_recv() {
                Ok(made) => *rasters = Some(made),
                // The thread is gone: `ahead` falls back to rasterising on demand.
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return true,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        rasters.is_some()
    }

    /// Takes one piece out of the rasters made ahead, waiting for them if they are not done.
    fn ahead<T>(&self, pick: impl FnOnce(&mut Rasters) -> Option<T>) -> Option<T> {
        let mut rasters = self.rasters.borrow_mut();
        if rasters.is_none() {
            *rasters = self.ahead.recv().ok();
        }
        rasters.as_mut().and_then(pick)
    }

    fn figure(&self, renderer: &Renderer, side: u32) -> Rc<FigureArt> {
        self.figures.get(side, || {
            let made = self.ahead(|r| {
                let (_, pixels) = if side == r.idle.0 {
                    &mut r.idle
                } else if side == r.status.0 {
                    &mut r.status
                } else {
                    return None;
                };
                // Each is used once: the memo keeps the figure.
                Some(std::mem::take(pixels))
            });
            match made {
                Some(pixels) => FigureArt::from_rasters(renderer, &pixels),
                None => FigureArt::build(renderer, side),
            }
        })
    }

    fn halo(&self, renderer: &Renderer, margin: u32) -> Rc<Texture> {
        self.halos.get(margin, || {
            let made = self.ahead(|r| (r.halo.0 == margin).then(|| std::mem::take(&mut r.halo.1)));
            let image = made.unwrap_or_else(|| shapes::halo(COVER as u32, margin, 18.0));
            renderer.upload(&image)
        })
    }

    fn sheen(&self, renderer: &Renderer) -> Rc<Texture> {
        self.sheens.get((), || {
            let image = self
                .ahead(|r| Some(std::mem::take(&mut r.sheen)))
                .unwrap_or_else(|| shapes::sheen(COVER as u32, 10.0));
            renderer.upload(&image)
        })
    }
}

struct Part {
    texture: Rc<Texture>,
    rect: Rect,
    /// What the texture is multiplied by where the part is drawn in its own colour: text and the
    /// triangle are white pictures; a picture that has its colours is drawn in white.
    color: [u8; 3],
}

/// The lines of text a scene shows, by what identifies their picture.
pub type Lines = HashMap<Line, Rc<Texture>>;

/// The texture of `text`: uploaded when the plan made a picture, else the one of the scene on
/// screen.
fn texture_of(renderer: &Renderer, lines: &Lines, text: &Text) -> Result<Rc<Texture>, String> {
    match &text.image {
        Some(image) => Ok(Rc::new(renderer.upload(image))),
        None => lines
            .get(&text.line)
            .cloned()
            .ok_or_else(|| "the plan reuses a line the scene on screen does not have".into()),
    }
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

/// How much the cover shows and how far the screen is dimmed: eased between states, so a pause, an
/// outage or a return never jumps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level {
    pub cover: f32,
    pub dim: f32,
}

impl Level {
    pub const PLAYING: Level = Level {
        cover: 1.0,
        dim: 0.0,
    };
}

pub struct Scene {
    clear: [u8; 3],
    room: Option<Texture>,
    room_tint: f32,
    /// Whether the vignette darkens this room.
    vignette: bool,
    brand: Option<Brand>,
    tint: [u8; 3],
    paused: bool,
    /// The link is lost: the last track stays, dimmed, with a danger dot.
    offline: bool,
    /// Whether the cover's shadow lies on this room.
    shadow: bool,
    cover: Vec<Part>,
    /// Text parts with their group: 0 state line, 1 title, 2 artist, 3 album.
    texts: Vec<(usize, Part)>,
    /// The textures of the playing scene's lines, for the next scene to take what it shares.
    lines: Lines,
    /// The state glyph: a triangle texture for playing, `None` for the two bars of paused.
    glyph: Option<Part>,
    glyph_at: Rect,
    /// The status figure after the state word: the Taktfigur, its dot conducting the beats.
    figure: Option<(Rc<FigureArt>, Rect)>,
    /// The idle dancer beside the cover: the same figure, drawn for the idle scale.
    idle_figure: Option<Rc<FigureArt>>,
    /// The caption under the idle cover after a track change: title, artist. Their rectangles are
    /// offsets from the cover's bottom centre, because a caption is moved with the group but never
    /// scaled or turned.
    caption: Vec<Part>,
    acc: [u8; 3],
    pri: [u8; 3],
    /// The palette's text colour, for the figure's stroke.
    text_colour: [u8; 3],
    track: bool,
    /// The hit ring's halo around the cover and the treble's sheen over it.
    halo: Option<Part>,
    sheen: Option<Part>,
}

/// Where the idle dancer goes, in the scene's own coordinates: seen at the idle scale it is
/// `idle::FIGURE` px square, `idle::FIGURE_GAP` px left of the cover and centred on it.
fn idle_figure_area() -> Rect {
    let side = crate::idle::FIGURE / crate::idle::SCALE;
    Rect {
        x: COVER_X - crate::idle::FIGURE_GAP / crate::idle::SCALE - side,
        y: COVER_Y + (COVER - side) / 2.0,
        w: side,
        h: side,
    }
}

/// Where the caption hangs: the cover's bottom centre as the idle block moves it.
fn caption_anchor(block: Option<Block>) -> (f32, f32) {
    let point = Rect {
        x: COVER_X + COVER / 2.0,
        y: COVER_Y + COVER,
        w: 0.0,
        h: 0.0,
    };
    let at = block.map_or(point, |block| block.apply(point));
    (at.x, at.y)
}

/// The caption's width: that of the idle cover.
pub(crate) fn caption_width() -> i32 {
    (COVER * crate::idle::SCALE) as i32
}

/// The caption's lines sit this far under the cover and this far apart.
const CAPTION_GAP: f32 = 24.0;
const CAPTION_LINE_GAP: f32 = 6.0;

/// Where the status figure goes: `FIGURE` px square, `FIGURE_GAP` after the state word, centred on
/// its line.
fn figure_area(word: Rect) -> Rect {
    Rect {
        x: word.x + word.w + FIGURE_GAP,
        y: word.y + (word.h - FIGURE as f32) / 2.0,
        w: FIGURE as f32,
        h: FIGURE as f32,
    }
}

/// The figure's stroke (the text colour, quiet) and its dot (the accent).
fn figure_look(text: [u8; 3], acc: [u8; 3]) -> ([f32; 4], [f32; 4]) {
    let unit = |c: [u8; 3], alpha: f32| {
        [
            f32::from(c[0]) / 255.0,
            f32::from(c[1]) / 255.0,
            f32::from(c[2]) / 255.0,
            alpha,
        ]
    };
    (unit(text, FIGURE_STROKE), unit(acc, 1.0))
}

impl Scene {
    pub fn build(
        renderer: &Renderer,
        fonts: &Fonts,
        fixed: &Fixed,
        view: &View,
    ) -> Result<Self, String> {
        match view.mode {
            Mode::Brand(kind) => Self::brand(renderer, fonts, view, kind),
            Mode::Playing | Mode::Paused | Mode::Offline => {
                // Made here, on the calling thread: the loop prefers `from_plan` with a plan a
                // worker made.
                let spec = Spec::of(view).ok_or("not a playing view")?;
                let plan = plan::make(fonts, &spec, &HashSet::new())?;
                Self::from_plan(renderer, fixed, &spec, plan, &Lines::new())
            }
        }
    }

    fn empty(clear: [u8; 3]) -> Self {
        Self {
            clear,
            room: None,
            room_tint: ROOM_TINT,
            vignette: false,
            brand: None,
            tint: clear,
            paused: false,
            offline: false,
            shadow: false,
            cover: Vec::new(),
            texts: Vec::new(),
            lines: Lines::new(),
            glyph: None,
            glyph_at: Rect {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
            },
            figure: None,
            idle_figure: None,
            caption: Vec::new(),
            halo: None,
            sheen: None,
            acc: clear,
            pri: clear,
            text_colour: clear,
            track: false,
        }
    }

    /// Takt's own background and the centre column of one empty screen.
    fn brand(renderer: &Renderer, fonts: &Fonts, view: &View, kind: Empty) -> Result<Self, String> {
        let mut scene = Self::empty(NIGHT);
        scene.room = Some(renderer.upload(&art::brand_room(ROOM_W, ROOM_H)));
        scene.room_tint = 0.0;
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
        scene.brand = Some(Brand {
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
        });
        Ok(scene)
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

    /// The scene of a playing track from its prepared pictures; the GL work (the uploads) only.
    /// The lines the plan did not rasterise are taken from `lines`, those of the scene on screen.
    pub fn from_plan(
        renderer: &Renderer,
        fixed: &Fixed,
        spec: &Spec,
        plan: Plan,
        lines: &Lines,
    ) -> Result<Self, String> {
        Self::playing(renderer, fixed, spec, plan, lines)
    }

    fn playing(
        renderer: &Renderer,
        fixed: &Fixed,
        spec: &Spec,
        plan: Plan,
        lines: &Lines,
    ) -> Result<Self, String> {
        let p = &spec.palette;
        let mut scene = Self::empty(p.bg);
        scene.paused = spec.paused;
        scene.offline = spec.offline;
        scene.track = true;
        scene.acc = p.acc;
        scene.pri = p.pri;
        scene.text_colour = p.text;
        scene.vignette = true;
        scene.shadow = true;
        if !scene.offline {
            scene.idle_figure = Some(fixed.figure(renderer, idle_side()));
        }
        let mut y = CAPTION_GAP;
        for line in &plan.caption {
            let texture = scene.line(renderer, lines, line)?;
            let (w, h) = (texture.width as f32, texture.height as f32);
            let rect = Rect {
                x: -w / 2.0,
                y,
                w,
                h,
            };
            y += h + CAPTION_LINE_GAP;
            scene.caption.push(Part {
                texture,
                rect,
                color: line.color,
            });
        }
        let cover_rect = Rect {
            x: COVER_X,
            y: COVER_Y,
            w: COVER,
            h: COVER,
        };

        scene.room = plan.room.as_ref().map(|room| renderer.upload(room));
        match (&spec.cover, plan.cover.as_slice()) {
            (Cover::Sleeve, [base, triangle]) => {
                scene.sleeve(renderer, base, (triangle, p.acc), cover_rect);
            }
            (_, [square]) => scene.cover.push(Part {
                texture: renderer.upload(square).into(),
                rect: cover_rect,
                color: PLAIN,
            }),
            _ => return Err("the plan does not match its cover".into()),
        }

        let margin = HALO_MARGIN;
        scene.halo = Some(Part {
            texture: fixed.halo(renderer, margin as u32),
            rect: Rect {
                x: COVER_X - margin,
                y: COVER_Y - margin,
                w: COVER + 2.0 * margin,
                h: COVER + 2.0 * margin,
            },
            color: PLAIN,
        });
        scene.sheen = Some(Part {
            texture: fixed.sheen(renderer),
            rect: cover_rect,
            color: PLAIN,
        });
        scene.column(renderer, fixed, plan, lines)?;
        Ok(scene)
    }

    /// The texture of a line of text, kept for the next scene to take.
    fn line(
        &mut self,
        renderer: &Renderer,
        lines: &Lines,
        text: &Text,
    ) -> Result<Rc<Texture>, String> {
        let texture = texture_of(renderer, lines, text)?;
        self.lines.insert(text.line.clone(), Rc::clone(&texture));
        Ok(texture)
    }

    /// The sleeve: a palette-tinted gradient and a play triangle in `color`, no text.
    fn sleeve(
        &mut self,
        renderer: &Renderer,
        base: &Rgba,
        (triangle, color): (&Rgba, [u8; 3]),
        rect: Rect,
    ) {
        self.cover.push(Part {
            texture: renderer.upload(base).into(),
            rect,
            color: PLAIN,
        });
        let triangle = renderer.upload(triangle);
        self.cover.push(Part {
            rect: Rect {
                x: rect.x + 452.0,
                y: rect.y + 470.0,
                w: triangle.width as f32,
                h: triangle.height as f32,
            },
            texture: triangle.into(),
            color,
        });
    }

    /// State line, title, artist and album, stacked upward from the bottom of the column.
    fn column(
        &mut self,
        renderer: &Renderer,
        fixed: &Fixed,
        plan: Plan,
        lines: &Lines,
    ) -> Result<(), String> {
        let slot = plan.slot;
        let count = plan.title.len();
        let mut y = COLUMN_BOTTOM;
        let mut place = |scene: &mut Self, group: usize, text: Option<Text>, x: f32, gap: f32| {
            let Some(text) = text else { return Ok(()) };
            let texture = scene.line(renderer, lines, &text)?;
            y -= texture.height as f32;
            let rect = Rect {
                x,
                y,
                w: texture.width as f32,
                h: texture.height as f32,
            };
            scene.texts.push((
                group,
                Part {
                    texture,
                    rect,
                    color: text.color,
                },
            ));
            y -= gap;
            Ok::<(), String>(())
        };
        place(self, 3, plan.album, COLUMN_X, 6.0)?;
        place(self, 2, plan.artist, COLUMN_X, GAP)?;

        y -= slot * count as f32;
        let top = y;
        for (i, text) in plan.title.iter().enumerate() {
            let Some(text) = text else { continue };
            let texture = self.line(renderer, lines, text)?;
            let rect = Rect {
                x: COLUMN_X,
                y: top + slot * i as f32 + (slot - texture.height as f32) / 2.0,
                w: texture.width as f32,
                h: texture.height as f32,
            };
            self.texts.push((
                1,
                Part {
                    texture,
                    rect,
                    color: text.color,
                },
            ));
        }
        y -= GAP;

        // The state line: a glyph, then the word.
        let glyph_w = 26.0;
        if let Some(text) = plan.state {
            let texture = self.line(renderer, lines, &text)?;
            y -= texture.height as f32;
            self.glyph_at = Rect {
                x: COLUMN_X,
                y: y + (texture.height as f32 - 26.0) / 2.0,
                w: glyph_w,
                h: 26.0,
            };
            let rect = Rect {
                x: COLUMN_X + glyph_w + 14.0,
                y,
                w: texture.width as f32,
                h: texture.height as f32,
            };
            if !self.offline && !self.paused {
                self.figure = Some((fixed.figure(renderer, FIGURE), figure_area(rect)));
            }
            self.texts.push((
                0,
                Part {
                    texture,
                    rect,
                    color: text.color,
                },
            ));
            if self.offline {
                let mut dot = shapes::disc(18);
                for pixel in dot.data.as_chunks_mut::<4>().0 {
                    pixel[..3].copy_from_slice(&DANGER);
                }
                self.glyph = Some(Part {
                    texture: renderer.upload(&dot).into(),
                    rect: Rect {
                        x: self.glyph_at.x + 4.0,
                        y: self.glyph_at.y + 4.0,
                        w: 18.0,
                        h: 18.0,
                    },
                    color: PLAIN,
                });
            } else if !self.paused {
                self.glyph = Some(Part {
                    texture: renderer.upload(&art::triangle(26, 26)).into(),
                    rect: self.glyph_at,
                    color: self.acc,
                });
            }
        }
        Ok(())
    }

    /// The room: the cover blurred, tinted, with the vignette. `base` clears the frame first;
    /// without it the room is laid over what is there at `alpha`.
    pub fn room(
        &self,
        renderer: &Renderer,
        alpha: f32,
        base: bool,
        level: Level,
        block: Option<Block>,
        lights: Lights,
    ) {
        if !renderer.layer(Layer::Room) {
            if base {
                renderer.clear(self.clear);
            }
            return;
        }
        let (shadow_box, shadow_alpha) = crate::shadow::placed(block);
        let lights = if renderer.layer(Layer::Lights) {
            lights
        } else {
            Lights::OFF
        };
        let look = RoomLook {
            // Without a picture the room is its clear colour alone.
            tint: if self.room.is_some() {
                self.tint.map(|c| f32::from(c) / 255.0)
            } else {
                self.clear.map(|c| f32::from(c) / 255.0)
            },
            tint_amount: if self.room.is_some() {
                self.room_tint
            } else {
                1.0
            },
            vignette: if self.vignette && renderer.layer(Layer::Vignette) {
                1.0
            } else {
                0.0
            },
            dim: level.dim,
            alpha: if base { 1.0 } else { alpha },
            shadow: if self.shadow && renderer.layer(Layer::Shadow) {
                level.cover * shadow_alpha
            } else {
                0.0
            },
            shadow_box,
            lights,
        };
        if base {
            renderer.clear(self.clear);
        }
        renderer.room(self.room.as_ref().unwrap_or_else(|| renderer.white()), look);
    }

    /// The glow, the light and the lift of the music on this scene's room: only a screen with a
    /// track has them.
    fn lights(&self, react: &Reaction, block: Option<Block>) -> Lights {
        if !self.track {
            return Lights::OFF;
        }
        let rgb = |c: [u8; 3]| c.map(|v| f32::from(v) / 255.0);
        crate::stage::lights(react, rgb(self.pri), rgb(self.acc), block)
    }

    /// The state word this scene shows.
    fn word(&self) -> &'static str {
        match (self.offline, self.paused) {
            (true, _) => "OFFLINE · RECONNECTING",
            (_, true) => "PAUSED",
            _ => "PLAYING",
        }
    }

    /// Where the cover and the dimmer are heading for this scene's state.
    fn level(&self) -> Level {
        if self.offline {
            Level {
                cover: OFFLINE_COVER,
                dim: OFFLINE_DIM,
            }
        } else if self.paused {
            Level {
                cover: PAUSED_COVER,
                dim: PAUSED_DIM,
            }
        } else {
            Level::PLAYING
        }
    }

    /// The cover and what is drawn on a sleeve, moved and scaled as one about the cover's centre.
    pub fn cover(&self, renderer: &Renderer, pose: Pose, level: Level) {
        self.cover_tilted(renderer, pose, level, 0.0);
    }

    /// Draws `part` the way the cover is drawn (posed, tilted about the cover's base), scaled a
    /// further `grow` about the cover's centre, in `colour` at `alpha`.
    fn posed(
        &self,
        renderer: &Renderer,
        part: &Part,
        pose: Pose,
        tilt: f32,
        grow: f32,
        tint: [f32; 4],
    ) {
        let pivot = (COVER_X + COVER / 2.0, COVER_Y + COVER / 2.0);
        let scale = pose.scale * grow;
        let rect = Rect {
            x: pivot.0 + (part.rect.x - pivot.0) * scale + pose.dx,
            y: pivot.1 + (part.rect.y - pivot.1) * scale + pose.dy,
            w: part.rect.w * scale,
            h: part.rect.h * scale,
        };
        let base = (
            pivot.0 + pose.dx,
            pivot.1 + (COVER_Y + COVER - pivot.1) * pose.scale + pose.dy,
        );
        renderer.draw_tilted(&part.texture, rect, (base, tilt), tint);
    }

    /// The hit ring behind the cover: the halo in the accent at `alpha`, grown by `grow`.
    pub fn ring(&self, renderer: &Renderer, pose: Pose, level: Level, tilt: f32, hit: (f32, f32)) {
        if !renderer.layer(Layer::Ring) {
            return;
        }
        let (alpha, grow) = hit;
        let Some(halo) = &self.halo else { return };
        let alpha = alpha * level.cover * pose.alpha;
        if alpha <= 0.0 {
            return;
        }
        let [r, g, b] = self.acc.map(|c| f32::from(c) / 255.0);
        self.posed(renderer, halo, pose, tilt, grow, [r, g, b, alpha]);
    }

    /// The treble's sheen over the cover, at `alpha`.
    pub fn sheen(&self, renderer: &Renderer, pose: Pose, level: Level, tilt: f32, alpha: f32) {
        if !renderer.layer(Layer::Sheen) {
            return;
        }
        let Some(sheen) = &self.sheen else { return };
        let alpha = alpha * level.cover * pose.alpha;
        if alpha <= 0.0 {
            return;
        }
        self.posed(renderer, sheen, pose, tilt, 1.0, [1.0, 1.0, 1.0, alpha]);
    }

    /// The cover and its extras, turned clockwise by `tilt` degrees about the bottom centre of the
    /// cover: it rocks on its base. The shadow stays where it is.
    pub fn cover_tilted(&self, renderer: &Renderer, pose: Pose, level: Level, tilt: f32) {
        if !renderer.layer(Layer::Cover) {
            return;
        }
        let pivot = (COVER_X + COVER / 2.0, COVER_Y + COVER / 2.0);
        let alpha = level.cover * pose.alpha;
        if alpha <= 0.0 {
            return;
        }
        for part in &self.cover {
            let rect = Rect {
                x: pivot.0 + (part.rect.x - pivot.0) * pose.scale + pose.dx,
                y: pivot.1 + (part.rect.y - pivot.1) * pose.scale + pose.dy,
                w: part.rect.w * pose.scale,
                h: part.rect.h * pose.scale,
            };
            let tint = tint(part.color, alpha);
            if tilt == 0.0 {
                renderer.draw(&part.texture, rect, tint);
            } else {
                let base = (
                    pivot.0 + pose.dx,
                    pivot.1 + (COVER_Y + COVER - pivot.1) * pose.scale + pose.dy,
                );
                renderer.draw_tilted(&part.texture, rect, (base, tilt), tint);
            }
        }
    }

    /// Text, with one pose per group (state line, title, artist, album).
    pub fn texts(&self, renderer: &Renderer, poses: &[Pose; 4]) {
        if !renderer.layer(Layer::Texts) {
            return;
        }
        let poses = poses.map(|pose| Pose {
            alpha: pose.alpha * renderer.text(),
            ..pose
        });
        for (group, part) in &self.texts {
            let pose = poses[*group];
            if pose.alpha <= 0.0 {
                continue;
            }
            let rect = Rect {
                y: part.rect.y + pose.dy,
                ..part.rect
            };
            renderer.draw(&part.texture, rect, tint(part.color, pose.alpha));
        }
        let pose = poses[0];
        let [r, g, b] = self.acc.map(|c| f32::from(c) / 255.0);
        if let Some(glyph) = &self.glyph {
            let rect = Rect {
                y: glyph.rect.y + pose.dy,
                ..glyph.rect
            };
            renderer.draw(&glyph.texture, rect, tint(glyph.color, pose.alpha));
        } else if self.paused && self.track {
            let bar = Rect {
                w: 8.0,
                y: self.glyph_at.y + pose.dy,
                ..self.glyph_at
            };
            renderer.fill(bar, [r, g, b, pose.alpha]);
            renderer.fill(
                Rect {
                    x: bar.x + 15.0,
                    ..bar
                },
                [r, g, b, pose.alpha],
            );
        }
    }

    /// Where the status figure is (left, top, side) and the colours it settles into (the text
    /// colour, the accent): the intro's big figure flies there.
    pub fn status_figure_target(&self) -> Option<FigureTarget> {
        if let Some(brand) = &self.brand {
            // An empty screen's logo is the same figure: the intro's one lands on it.
            let rect = brand.symbol.rect;
            return Some(((rect.x, rect.y, rect.w), CREAM, NEON, 1.0));
        }
        let (_, area) = self.figure.as_ref()?;
        Some(((area.x, area.y, area.w), self.text_colour, self.acc, 0.35))
    }

    /// The status figure: the stroke quiet in the text colour, the dot in the accent walking the
    /// path with the beats (`react.conduct`) and popping on each (`react.pop`); it rests on beat 1
    /// without beats.
    pub fn status_figure(&self, renderer: &Renderer, react: &Reaction) {
        if !renderer.layer(Layer::Figure) {
            return;
        }
        let Some((art, area)) = &self.figure else {
            return;
        };
        let beats = Dot::beats(react);
        // It belongs to the text: it goes with it when the screen idles.
        let (mut stroke, mut dot) = figure_look(self.text_colour, self.acc);
        stroke[3] *= renderer.text();
        dot[3] *= renderer.text();
        art.draw(
            renderer,
            *area,
            beats.phase,
            beats.pop,
            (stroke, dot),
            &beats.trail,
        );
    }

    /// The idle dancer: the status figure grown to sit left of the cover while the screen idles. It
    /// takes the beats like the status figure (`react.conduct`, `react.pop`); `alpha` is how
    /// visible it is (`renderer.idle_figure()`).
    pub fn idle_figure(&self, renderer: &Renderer, react: &Reaction) {
        if !renderer.layer(Layer::Figure) {
            return;
        }
        let alpha = renderer.idle_figure();
        let Some(art) = &self.idle_figure else {
            return;
        };
        if alpha <= 0.0 {
            return;
        }
        let beats = Dot::beats(react);
        let (mut stroke, mut dot) = figure_look(self.text_colour, self.acc);
        stroke[3] = IDLE_FIGURE_STROKE * alpha;
        dot[3] = alpha;
        art.draw(
            renderer,
            idle_figure_area(),
            beats.phase,
            beats.pop,
            (stroke, dot),
            &beats.trail,
        );
    }

    /// The caption under the idle cover at `alpha`, moved with `block` but drawn at the screen's
    /// own scale.
    pub fn caption(&self, renderer: &Renderer, block: Option<Block>, alpha: f32) {
        if !renderer.layer(Layer::Caption) {
            return;
        }
        if alpha <= 0.0 || self.caption.is_empty() {
            return;
        }
        let (x, y) = caption_anchor(block);
        renderer.set_block(None);
        for part in &self.caption {
            let rect = Rect {
                x: x + part.rect.x,
                y: y + part.rect.y,
                ..part.rect
            };
            renderer.draw(&part.texture, rect, tint(part.color, alpha));
        }
        renderer.set_block(block);
    }

    /// The progress line, the one thing that moves between rebuilds.
    pub fn progress(
        &self,
        renderer: &Renderer,
        progress: f32,
        (alpha, fill, grow): (f32, f32, f32),
    ) {
        if !renderer.layer(Layer::Progress) {
            return;
        }
        if !self.track || alpha <= 0.0 {
            return;
        }
        let [r, g, b] = self.acc.map(|c| f32::from(c) / 255.0);
        // The track draws from the left while it grows in (the hand-over).
        let track = Rect {
            w: PROGRESS.w * grow,
            ..PROGRESS
        };
        renderer.fill(track, [1.0, 1.0, 1.0, 0.14 * alpha]);
        let done = Rect {
            w: PROGRESS.w * progress.clamp(0.0, 1.0),
            ..PROGRESS
        };
        renderer.fill_to(done, [r, g, b, alpha * fill]);
    }
}

/// A scene that is leaving: when it started and the poses it had then.
struct Leaving {
    scene: Scene,
    /// When it started to leave, and how: the kind of the change that sent it out.
    since: Instant,
    kind: Kind,
    from: motion::Exit,
    /// When it had appeared, for the dots of an empty screen that go on pulsing while it fades.
    born: Instant,
    /// The id of its cover: the same as the entering one means the picture stays where it is.
    cover_id: u64,
}

impl Leaving {
    fn ms(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.since).as_secs_f32() * 1000.0
    }

    /// A swap fades the scene's content in place.
    fn fading(&self, now: Instant) -> Option<Pose> {
        motion::swap_ms(self.kind)?;
        Some(Pose {
            alpha: motion::swap_out(self.kind, self.from.alpha, self.ms(now)),
            ..Pose::REST
        })
    }

    fn cover(&self, now: Instant) -> Pose {
        self.fading(now)
            .unwrap_or_else(|| motion::cover_exit(self.from.cover, self.ms(now)))
    }

    fn texts(&self, now: Instant) -> [Pose; 4] {
        if let Some(fading) = self.fading(now) {
            return [fading; 4];
        }
        let ms = self.ms(now);
        [0, 1, 2, 3].map(|g| motion::text_exit(self.from.texts[g], g, ms))
    }
}

/// Leaving scenes kept besides the shown one.
const MAX_LEAVING: usize = 2;

struct Entry {
    revision: u64,
    id: Shown,
    scene: Scene,
    since: Instant,
    kind: Kind,
    /// The cover is the same picture the leaving scene had (the new track's art is still awaited):
    /// it stays where it is while the text slides.
    held_cover: bool,
    /// The scene this one replaced in place when the art came during the slide, and when: its
    /// cover and room fade out over [`motion::ART_FADE_MS`].
    prev: Option<(Scene, Instant)>,
}

/// Whether the state word crossfades: the same track, a cut, and a different word.
fn word_crossfades(kind: Kind, old: Shown, old_word: &str, new: Shown, new_word: &str) -> bool {
    kind == Kind::Cut
        && old.playing
        && new.playing
        && old.track == new.track
        && old_word != new_word
}

/// The scene on screen and, during a change, the one leaving it.
pub struct Stage {
    shown: Option<Entry>,
    /// Scenes on their way out, oldest first: the shown one's predecessor, and one more when a
    /// change interrupted a change (so at most three covers exist at once).
    leaving: Vec<Leaving>,
    cover: Tween,
    dim: Tween,
    /// The previous scene's state word and glyph while they fade out over the new ones, and how far
    /// the new ones have faded in.
    word: Option<(Scene, Tween)>,
    /// The status figure is not drawn while the intro's big figure flies to its place.
    hold_figure: bool,
    /// When the hand-over from the intro began (see `handover`); `None` in steady playback.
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

impl Default for Stage {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            shown: None,
            leaving: Vec::new(),
            word: None,
            hold_figure: false,
            hand_over: None,
            art: std::cell::OnceCell::new(),
            cover: Tween::new(1.0, COVER_SPAN, now),
            dim: Tween::new(0.0, DIM_SPAN, now),
        }
    }
}

impl Stage {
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

    /// The lines of text of the shown scene: a plan does not rasterise them again, and the scene
    /// made from it takes their textures.
    pub fn lines(&self) -> Lines {
        self.shown
            .as_ref()
            .map_or_else(Lines::new, |e| e.scene.lines.clone())
    }

    /// Whether the shown scene is not the one `view` asks for.
    pub fn stale(&self, view: &View) -> bool {
        self.shown
            .as_ref()
            .is_none_or(|e| e.revision != view.revision)
    }

    /// Builds a scene for `view` when it differs from the shown one and starts the transition.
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
        let id = Shown {
            playing: match view.mode {
                Mode::Playing | Mode::Paused | Mode::Offline => true,
                Mode::Brand(_) => false,
            },
            track: view.track,
            cover_id: view.cover_id,
            brand: match view.mode {
                Mode::Brand(kind) => 1 + kind as u8,
                Mode::Playing | Mode::Paused | Mode::Offline => 0,
            },
        };
        let scene = build()?;
        self.change(view.revision, id, scene, now);
        Ok(())
    }

    /// Shows `scene`: a cut, a fade or a slide, or in place of the running slide it belongs to.
    fn change(&mut self, revision: u64, id: Shown, scene: Scene, now: Instant) {
        if let Some(entry) = &mut self.shown {
            if motion::joins(entry.id, id, entry.kind, Self::elapsed(entry, now)) {
                let swapped = entry.id.cover_id != id.cover_id;
                let before = std::mem::replace(&mut entry.scene, scene);
                if swapped {
                    // The art came during the slide: the picture crossfades instead of popping.
                    entry.prev = Some((before, now));
                }
                (entry.revision, entry.id) = (revision, id);
                return;
            }
        }
        let old = self.shown.take();
        if old.is_none() {
            self.seed(&scene, now);
        }
        let kind = motion::kind(old.as_ref().map(|e| e.id), id);
        // The same track with another state (playing, paused, offline): the state word and glyph
        // crossfade over 200 ms instead of swapping.
        let crossfade = old
            .as_ref()
            .is_some_and(|e| word_crossfades(kind, e.id, e.scene.word(), id, scene.word()));
        if crossfade {
            let mut fade = Tween::new(0.0, 1.0, now);
            fade.set(now, 1.0, WORD_FADE_MS, Curve::InOut);
            self.word = old.map(|e| (e.scene, fade));
            self.leaving.clear();
        } else {
            // A later cut on the same track (a palette, the same word) lets a running fade finish.
            let same_track = old
                .as_ref()
                .is_some_and(|e| e.id.playing && id.playing && e.id.track == id.track);
            if kind != Kind::Cut || !same_track {
                self.word = None;
            }
            match (kind, old) {
                (Kind::Cut, _) | (_, None) => self.leaving.clear(),
                (Kind::Slide | Kind::Swap | Kind::EmptySwap, Some(old)) => {
                    // A scene still arriving leaves from where it is; the ones already leaving go on.
                    let ms = Self::elapsed(&old, now);
                    let from = match old.kind {
                        Kind::Slide if ms < motion::DONE_MS => motion::entering(ms),
                        Kind::Fade if ms < motion::DONE_MS => motion::fading_in(ms),
                        Kind::Swap | Kind::EmptySwap if ms < motion::DONE_MS => {
                            motion::swapping_in(old.kind, ms)
                        }
                        _ => motion::Exit::REST,
                    };
                    self.leaving.push(Leaving {
                        scene: old.scene,
                        since: now,
                        kind,
                        from,
                        born: old.since,
                        cover_id: old.id.cover_id,
                    });
                    let extra = self.leaving.len().saturating_sub(MAX_LEAVING);
                    self.leaving.drain(..extra);
                }
                (Kind::Fade, Some(old)) => {
                    self.leaving = vec![Leaving {
                        scene: old.scene,
                        since: now,
                        kind,
                        from: motion::Exit::REST,
                        born: old.since,
                        cover_id: old.id.cover_id,
                    }];
                }
            }
        }
        let held_cover = kind == Kind::Slide
            && !self.leaving.is_empty()
            && self.leaving.iter().all(|l| l.cover_id == id.cover_id);
        self.shown = Some(Entry {
            revision,
            id,
            scene,
            since: now,
            kind,
            held_cover,
            prev: None,
        });
    }

    fn since(at: Instant, now: Instant) -> f32 {
        now.saturating_duration_since(at).as_secs_f32() * 1000.0
    }

    fn elapsed(entry: &Entry, now: Instant) -> f32 {
        now.saturating_duration_since(entry.since).as_secs_f32() * 1000.0
    }

    /// Drops the leaving scene once the transition is over.
    pub fn advance(&mut self, now: Instant) {
        if self.word.as_ref().is_some_and(|(_, f)| f.value(now) >= 1.0) {
            self.word = None;
        }
        // The cover and the dimmer ease toward the shown state: 700 ms and 1400 ms.
        let aim = self
            .shown
            .as_ref()
            .map_or(Level::PLAYING, |e| e.scene.level());
        self.cover.set(now, aim.cover, 700.0, Curve::InOut);
        self.dim.set(now, aim.dim, 1400.0, Curve::InOut);
        if let Some(entry) = &mut self.shown {
            if entry
                .prev
                .as_ref()
                .is_some_and(|(_, at)| motion::art_fade(Self::since(*at, now)) >= 1.0)
            {
                entry.prev = None;
            }
        }
        if let Some(entry) = &self.shown {
            if Self::elapsed(entry, now) >= motion::DONE_MS {
                self.leaving.clear();
            }
        }
    }

    /// The first screen starts at its own level: an app opened on a paused or offline daemon does
    /// not first show a bright cover that then dims.
    fn seed(&mut self, scene: &Scene, now: Instant) {
        let aim = scene.level();
        self.cover = Tween::new(aim.cover, COVER_SPAN, now);
        self.dim = Tween::new(aim.dim, DIM_SPAN, now);
    }

    /// The cover and dimmer as they are now.
    pub fn level(&self, now: Instant) -> Level {
        Level {
            cover: self.cover.value(now),
            dim: self.dim.value(now),
        }
    }

    pub fn in_transition(&self) -> bool {
        !self.leaving.is_empty()
    }

    /// Starts the hand-over from the intro at `at`: the room blooms from the dot and the layers come
    /// in on their own tweens (see `handover`).
    pub fn start_hand_over(&mut self, at: Instant) {
        self.hand_over = Some(at);
        // Whatever the first scene replaced (the empty screen shown while it was built) was never
        // seen: it must not fade out under the bloom or after it.
        self.leaving.clear();
        self.word = None;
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

    /// Hides or shows the status figure, and where it is (see `Scene::status_figure_target`).
    pub fn hold_figure(&mut self, hold: bool) {
        self.hold_figure = hold;
    }

    pub fn status_figure_target(&self) -> Option<FigureTarget> {
        self.shown.as_ref()?.scene.status_figure_target()
    }

    /// When the running transition started.
    pub fn started(&self) -> Option<Instant> {
        self.shown.as_ref().map(|e| e.since)
    }

    /// What the steady screen draws over the cover and the text and the transitions used to leave
    /// out until they ended (so it popped in): the sheen, the status figure, the idle figure and the
    /// caption of the entering scene, at the strength of its cover and its first text line.
    fn extras(
        &self,
        renderer: &Renderer,
        scene: &Scene,
        (cover, text): (Pose, f32),
        (level, block): (Level, Option<Block>),
        react: &Reaction,
        ms: f32,
    ) {
        scene.sheen(
            renderer,
            cover,
            level,
            0.0,
            crate::stage::sheen(react.treble, react.gate, react.lively) * react.on,
        );
        if !self.hold_figure {
            let kept = renderer.text();
            renderer.set_text(kept * text);
            scene.status_figure(renderer, react);
            renderer.set_text(kept);
        }
        scene.idle_figure(renderer, react);
        scene.caption(
            renderer,
            block,
            motion::caption_alpha(ms) * renderer.idle_figure(),
        );
    }

    /// `line` is how visible the thin progress line is (the dock has its own bar) and `fill` how
    /// visible its fill is (a change of track fades it).
    pub fn draw(
        &self,
        renderer: &Renderer,
        progress: f32,
        (line, fill): (f32, f32),
        now: Instant,
        block: Option<Block>,
        react: &Reaction,
    ) {
        let Some(entry) = &self.shown else { return };
        let ms = Self::elapsed(entry, now);
        let scene = &entry.scene;
        let level = self.level(now);
        let lights = scene.lights(react, block);
        let rest = [Pose::REST; 4];
        if let Some(h) = self.hand_over_ms(now) {
            self.draw_hand_over(renderer, entry, h, (progress, line, fill), now, react);
            return;
        }
        match (self.leaving.as_slice(), entry.kind) {
            (leaving @ [_, ..], Kind::Slide) => {
                // The oldest room is the opaque base; each later one lies over it at the strength it
                // had when it started to leave, and the new one fades in over all.
                for (i, old) in leaving.iter().enumerate() {
                    let (alpha, base) = if i == 0 {
                        (1.0, true)
                    } else {
                        (old.from.room, false)
                    };
                    old.scene.room(
                        renderer,
                        alpha,
                        base,
                        level,
                        block,
                        old.scene.lights(react, block),
                    );
                }
                // The art that came during the slide crossfades over the picture it replaces.
                let art = entry
                    .prev
                    .as_ref()
                    .map(|(prev, at)| (prev, motion::art_fade(Self::since(*at, now))));
                let room = motion::room_alpha(ms);
                match art {
                    Some((prev, f)) => {
                        prev.room(
                            renderer,
                            room * (1.0 - f),
                            false,
                            level,
                            block,
                            prev.lights(react, block),
                        );
                        scene.room(renderer, room * f, false, level, block, lights);
                    }
                    None => scene.room(renderer, room, false, level, block, lights),
                }
                renderer.set_block(block);
                // While the screen idles the cover crossfades in place: no slide, no scale.
                let calm = renderer.idle_figure() > 0.0;
                let idle = motion::idle_fade(ms);
                if !entry.held_cover {
                    for old in leaving {
                        let pose = if calm {
                            Pose {
                                alpha: 1.0 - idle,
                                ..Pose::REST
                            }
                        } else {
                            old.cover(now)
                        };
                        old.scene.cover(renderer, pose, level);
                    }
                }
                let pose = if entry.held_cover {
                    Pose::REST
                } else if calm {
                    Pose {
                        alpha: idle,
                        ..Pose::REST
                    }
                } else {
                    motion::cover_in(ms)
                };
                scene.ring(renderer, pose, level, 0.0, crate::stage::ring_now(react));
                match art {
                    Some((prev, f)) => {
                        prev.cover(renderer, pose, level);
                        let over = Pose {
                            alpha: pose.alpha * f,
                            ..pose
                        };
                        scene.cover(renderer, over, level);
                    }
                    None => scene.cover(renderer, pose, level),
                }
                for old in leaving {
                    old.scene.texts(renderer, &old.texts(now));
                }
                scene.texts(renderer, &[0, 1, 2, 3].map(|g| motion::text_in(g, ms)));
                self.extras(
                    renderer,
                    scene,
                    (pose, motion::text_in(0, ms).alpha),
                    (level, block),
                    react,
                    ms,
                );
            }
            (leaving @ [_, ..], Kind::Swap | Kind::EmptySwap) => {
                if entry.kind == Kind::Swap {
                    for (i, old) in leaving.iter().enumerate() {
                        let alpha = if i == 0 { 1.0 } else { old.from.room };
                        old.scene.room(
                            renderer,
                            alpha,
                            i == 0,
                            level,
                            block,
                            old.scene.lights(react, block),
                        );
                    }
                    scene.room(
                        renderer,
                        motion::swap_room(entry.kind, ms),
                        false,
                        level,
                        block,
                        lights,
                    );
                } else {
                    scene.room(renderer, 1.0, true, level, block, lights);
                }
                renderer.set_block(block);
                let own = Pose {
                    alpha: motion::swap_in(entry.kind, ms),
                    ..Pose::REST
                };
                for old in leaving {
                    old.scene.cover(renderer, old.cover(now), level);
                }
                scene.cover(renderer, own, level);
                for old in leaving {
                    old.scene.texts(renderer, &old.texts(now));
                }
                scene.texts(renderer, &[own; 4]);
            }
            ([old, ..], Kind::Fade) => {
                old.scene.room(
                    renderer,
                    1.0,
                    true,
                    level,
                    block,
                    old.scene.lights(react, block),
                );
                scene.room(
                    renderer,
                    motion::room_alpha(ms),
                    false,
                    level,
                    block,
                    lights,
                );
                renderer.set_block(block);
                let fade = |alpha| Pose {
                    alpha,
                    ..Pose::REST
                };
                old.scene
                    .cover(renderer, fade(motion::cover_fade_out(ms)), level);
                scene.ring(
                    renderer,
                    fade(motion::cover_fade_in(ms)),
                    level,
                    0.0,
                    crate::stage::ring_now(react),
                );
                scene.cover(renderer, fade(motion::cover_fade_in(ms)), level);
                scene.texts(renderer, &rest);
                self.extras(
                    renderer,
                    scene,
                    (fade(motion::cover_fade_in(ms)), 1.0),
                    (level, block),
                    react,
                    ms,
                );
            }
            _ => {
                scene.room(renderer, 1.0, true, level, block, lights);
                renderer.set_block(block);
                let nod = Pose {
                    scale: 1.0 + NOD_SCALE * react.nod,
                    ..Pose::REST
                };
                scene.ring(
                    renderer,
                    nod,
                    level,
                    react.sway,
                    crate::stage::ring_now(react),
                );
                scene.cover_tilted(renderer, nod, level, react.sway);
                scene.sheen(
                    renderer,
                    nod,
                    level,
                    react.sway,
                    crate::stage::sheen(react.treble, react.gate, react.lively) * react.on,
                );
                match &self.word {
                    Some((old, fade)) => {
                        let f = fade.value(now);
                        let gone = Pose {
                            alpha: 0.0,
                            ..Pose::REST
                        };
                        let with = |alpha| Pose {
                            alpha,
                            ..Pose::REST
                        };
                        old.texts(renderer, &[with(1.0 - f), gone, gone, gone]);
                        scene.texts(renderer, &[with(f), Pose::REST, Pose::REST, Pose::REST]);
                    }
                    None => scene.texts(renderer, &rest),
                }
                if !self.hold_figure {
                    scene.status_figure(renderer, react);
                }
                scene.idle_figure(renderer, react);
                scene.caption(
                    renderer,
                    block,
                    motion::caption_alpha(ms) * renderer.idle_figure(),
                );
            }
        }
        renderer.set_block(None);
        scene.progress(renderer, progress, (line, fill, 1.0));
        renderer.set_block(block);
        for old in &self.leaving {
            if let Some(fading) = old.fading(now) {
                let born = now.saturating_duration_since(old.born).as_secs_f32() * 1000.0;
                let symbol = if old.kind == Kind::EmptySwap {
                    0.0
                } else {
                    motion::swap_out(old.kind, old.from.symbol, old.ms(now))
                };
                old.scene.brand_column(renderer, born, fading.alpha, symbol);
            }
        }
        let alpha = match entry.kind {
            Kind::Swap | Kind::EmptySwap => motion::swap_in(entry.kind, ms),
            _ => (ms / 600.0).clamp(0.0, 1.0),
        };
        let symbol = if entry.kind == Kind::EmptySwap {
            1.0
        } else {
            alpha
        };
        scene.brand_column(renderer, ms, alpha, symbol);
        renderer.set_block(None);
    }
}

impl Stage {
    /// The first screen after the intro: the dot turns the room on (see `handover`).
    fn draw_hand_over(
        &self,
        renderer: &Renderer,
        entry: &Entry,
        h: f32,
        (progress, line, fill): (f32, f32, f32),
        now: Instant,
        react: &Reaction,
    ) {
        let scene = &entry.scene;
        let art = self.art.get_or_init(|| HandOverArt::new(renderer));
        let level = self.level(now);
        // The paused dim rises with the bloom.
        let (rise, tilt) = crate::handover::cover(h);
        // The shadow lies under the cover only as far as the cover is there.
        let dimmed = Level {
            cover: level.cover * rise.alpha,
            dim: level.dim * crate::handover::bloom(h),
        };
        let lights = scene.lights(react, None);
        renderer.set_block(Some(Block {
            scale: crate::handover::exhale(h),
            dx: 0.0,
            dy: 0.0,
            alpha: 1.0,
        }));
        scene.room(renderer, 1.0, true, dimmed, None, lights);
        renderer.set_block(None);
        art.veil(renderer, h);
        let (radius, alpha) = crate::handover::dot_light(h);
        art.light(renderer, alpha, radius);

        // The reactions come in through one gain; glow and bands are live from the start.
        let gain = crate::handover::reactions(h);
        let felt = Reaction {
            nod: react.nod * gain,
            ring: react.ring * gain,
            sway: react.sway * gain,
            on: react.on * gain,
            ..*react
        };
        let pose = Pose {
            scale: rise.scale * (1.0 + NOD_SCALE * felt.nod),
            ..rise
        };
        let lean = tilt + felt.sway;
        scene.ring(renderer, pose, level, lean, crate::stage::ring_now(&felt));
        scene.cover_tilted(renderer, pose, level, lean);
        scene.sheen(
            renderer,
            pose,
            level,
            lean,
            crate::stage::sheen(felt.treble, felt.gate, felt.lively) * felt.on,
        );
        scene.texts(renderer, &[0, 1, 2, 3].map(|i| crate::handover::text(i, h)));
        if !self.hold_figure {
            scene.status_figure(renderer, &felt);
        }
        renderer.set_block(None);
        let (grow, filled) = crate::handover::progress(h);
        scene.progress(renderer, progress, (line, fill * filled, grow));
        // An empty screen: its column comes in with the title's line, and its logo shows where the
        // intro's figure has landed on it.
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
    use std::time::Duration;

    fn stage_showing(paused: bool, offline: bool, now: Instant) -> Stage {
        let mut scene = Scene::empty([10, 10, 10]);
        scene.paused = paused;
        scene.offline = offline;
        Stage {
            shown: Some(Entry {
                revision: 1,
                id: Shown {
                    playing: true,
                    track: 1,
                    cover_id: 1,
                    brand: 0,
                },
                scene,
                since: now,
                kind: Kind::Cut,
                held_cover: false,
                prev: None,
            }),
            ..Stage::default()
        }
    }

    fn shown_track(track: u64) -> Shown {
        Shown {
            playing: true,
            track,
            cover_id: track,
            brand: 0,
        }
    }

    #[test]
    fn a_second_change_midway_sends_the_arriving_scene_out_from_where_it_is() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut stage = Stage::default();
        stage.change(1, shown_track(1), Scene::empty([1, 1, 1]), t0);
        stage.change(2, shown_track(2), Scene::empty([2, 2, 2]), ms(2000));
        stage.change(3, shown_track(3), Scene::empty([3, 3, 3]), ms(2300));
        assert_eq!(stage.leaving.len(), 2, "the first one is still leaving too");
        let want = motion::entering(300.0);
        let newest = &stage.leaving[1];
        assert_eq!(newest.cover(ms(2300)), want.cover, "no snap");
        assert_eq!(newest.texts(ms(2300)), want.texts, "no snap");
        assert!((newest.from.room - want.room).abs() < 1e-6);
        // The older one went on from its own start.
        assert_eq!(stage.leaving[0].cover(ms(2300)), motion::cover_out(300.0));
    }

    #[test]
    fn a_slide_interrupting_a_cover_fade_leaves_the_cover_from_its_alpha() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut stage = Stage::default();
        let same_track = |cover_id| Shown {
            playing: true,
            track: 1,
            cover_id,
            brand: 0,
        };
        stage.change(1, same_track(1), Scene::empty([1, 1, 1]), t0);
        stage.change(2, same_track(2), Scene::empty([2, 2, 2]), ms(2000));
        stage.change(3, shown_track(2), Scene::empty([3, 3, 3]), ms(2300));
        let newest = stage.leaving.last().unwrap();
        assert!((newest.cover(ms(2300)).alpha - motion::cover_fade_in(300.0)).abs() < 1e-6);
        assert!(newest.cover(ms(2300)).alpha < 1.0, "it was still fading in");
    }

    fn empty_screen(brand: u8) -> Shown {
        Shown {
            playing: false,
            track: 0,
            cover_id: 0,
            brand,
        }
    }

    #[test]
    fn a_track_and_an_empty_screen_swap_by_alpha_in_both_directions() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut stage = Stage::default();
        stage.change(1, shown_track(1), Scene::empty([1, 1, 1]), t0);
        stage.change(2, empty_screen(1), Scene::empty([2, 2, 2]), ms(5_000));
        assert_eq!(stage.shown.as_ref().map(|e| e.kind), Some(Kind::Swap));
        assert_eq!(stage.leaving.len(), 1);
        let leaving = &stage.leaving[0];
        assert!((leaving.cover(ms(5_300)).alpha - 0.5).abs() < 1e-3);
        assert_eq!(leaving.cover(ms(5_600)).alpha, 0.0);
        assert!((leaving.texts(ms(5_300))[2].alpha - 0.5).abs() < 1e-3);
        assert_eq!(leaving.cover(ms(5_300)).dx, 0.0, "it fades in place");
        stage.advance(ms(9_000));
        assert!(stage.leaving.is_empty(), "a finished swap is dropped");
        stage.change(3, shown_track(2), Scene::empty([3, 3, 3]), ms(9_000));
        assert_eq!(stage.shown.as_ref().map(|e| e.kind), Some(Kind::Swap));
        assert_eq!(stage.leaving.len(), 1, "the one before is not kept");
    }

    #[test]
    fn two_kinds_of_empty_screen_crossfade_and_the_same_one_does_not() {
        let t0 = Instant::now();
        let mut stage = Stage::default();
        stage.change(1, empty_screen(1), Scene::empty([1, 1, 1]), t0);
        stage.change(2, empty_screen(2), Scene::empty([2, 2, 2]), t0);
        assert_eq!(stage.shown.as_ref().map(|e| e.kind), Some(Kind::EmptySwap));
        assert_eq!(stage.leaving.len(), 1);
        stage.change(3, empty_screen(2), Scene::empty([3, 3, 3]), t0);
        assert!(stage.leaving.is_empty(), "the same screen is a cut");
    }

    #[test]
    fn a_slide_interrupting_a_swap_sends_the_arriving_track_out_from_its_alpha() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut stage = Stage::default();
        stage.change(1, empty_screen(1), Scene::empty([1, 1, 1]), t0);
        stage.change(2, shown_track(1), Scene::empty([2, 2, 2]), ms(5_000));
        stage.change(3, shown_track(2), Scene::empty([3, 3, 3]), ms(5_300));
        let newest = stage.leaving.last().unwrap();
        assert!(
            (newest.cover(ms(5_300)).alpha - 0.5).abs() < 1e-3,
            "no jump"
        );
        assert!(
            (newest.texts(ms(5_300))[1].alpha - 0.5).abs() < 1e-3,
            "no jump"
        );
        assert!(newest.cover(ms(5_500)).alpha < 0.5, "and on out");
    }

    #[test]
    fn a_swap_interrupted_by_another_leaves_from_its_current_alpha() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut stage = Stage::default();
        stage.change(1, shown_track(1), Scene::empty([1, 1, 1]), t0);
        stage.change(2, empty_screen(1), Scene::empty([2, 2, 2]), ms(5_000));
        stage.change(3, shown_track(1), Scene::empty([3, 3, 3]), ms(5_300));
        assert_eq!(
            stage.leaving.len(),
            2,
            "the first goes on, the empty one joins"
        );
        let newest = stage.leaving.last().unwrap();
        assert!(
            (newest.from.alpha - 0.5).abs() < 1e-3,
            "it was half in: {}",
            newest.from.alpha
        );
        assert!(
            (newest.cover(ms(5_300)).alpha - 0.5).abs() < 1e-3,
            "no jump"
        );
        assert!((stage.leaving[0].cover(ms(5_300)).alpha - 0.5).abs() < 1e-3);
        assert_eq!(
            stage.leaving[0].cover(ms(5_600)).alpha,
            0.0,
            "it keeps its own pace"
        );
    }

    #[test]
    fn a_change_after_a_finished_slide_leaves_from_rest() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut stage = Stage::default();
        stage.change(1, shown_track(1), Scene::empty([1, 1, 1]), t0);
        stage.change(2, shown_track(2), Scene::empty([2, 2, 2]), ms(2000));
        stage.advance(ms(2000 + motion::DONE_MS as u64 + 10));
        assert!(!stage.in_transition());
        stage.change(3, shown_track(3), Scene::empty([3, 3, 3]), ms(5000));
        assert_eq!(stage.leaving.len(), 1);
        assert_eq!(stage.leaving[0].from, motion::Exit::REST);
    }

    #[test]
    fn at_most_three_covers_exist_at_once() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut stage = Stage::default();
        stage.change(1, shown_track(1), Scene::empty([1, 1, 1]), t0);
        for track in 2..8 {
            stage.change(
                track,
                shown_track(track),
                Scene::empty([9, 9, 9]),
                ms(2000 + 100 * track),
            );
        }
        assert_eq!(stage.leaving.len(), 2, "the shown scene and two leaving");
    }

    #[test]
    fn pausing_eases_the_cover_and_the_dimmer_instead_of_jumping() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut stage = stage_showing(true, false, t0);
        stage.advance(t0);
        assert_eq!(
            stage.level(t0),
            Level::PLAYING,
            "nothing jumps at the instant"
        );
        // Playing to paused takes the full 700 ms and 1400 ms.
        assert!(stage.level(ms(650)).cover > PAUSED_COVER + 0.001);
        assert!(stage.level(ms(1300)).dim < PAUSED_DIM - 0.001);
        let mid = stage.level(ms(350));
        assert!(mid.cover < 1.0 && mid.cover > PAUSED_COVER, "{mid:?}");
        assert!(mid.dim > 0.0 && mid.dim < PAUSED_DIM, "{mid:?}");
        let end = stage.level(ms(1400));
        assert!((end.cover - PAUSED_COVER).abs() < 1e-4 && (end.dim - PAUSED_DIM).abs() < 1e-4);
    }

    #[test]
    fn playing_again_midway_returns_from_where_it_is() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut stage = stage_showing(true, false, t0);
        stage.advance(t0);
        let before = stage.level(ms(300));
        if let Some(e) = &mut stage.shown {
            e.scene.paused = false;
        }
        stage.advance(ms(300));
        let after = stage.level(ms(300));
        assert_eq!(before, after, "no snap on the change of mind");
        assert!(stage.level(ms(900)).cover > after.cover);
    }

    #[test]
    fn offline_goes_further_than_paused() {
        let t0 = Instant::now();
        let mut stage = stage_showing(false, true, t0);
        stage.advance(t0);
        let end = stage.level(t0 + Duration::from_secs(2));
        assert!((end.cover - OFFLINE_COVER).abs() < 1e-4);
        assert!((end.dim - OFFLINE_DIM).abs() < 1e-4);
    }

    #[test]
    fn the_first_screen_starts_at_its_own_level() {
        let t0 = Instant::now();
        let mut stage = Stage::default();
        let mut scene = Scene::empty([10, 10, 10]);
        scene.paused = true;
        stage.seed(&scene, t0);
        let level = stage.level(t0);
        assert!((level.cover - PAUSED_COVER).abs() < 1e-4);
        assert!((level.dim - PAUSED_DIM).abs() < 1e-4);
    }

    #[test]
    fn the_state_word_crossfades_only_for_the_same_track_on_a_cut() {
        let shown = |track| Shown {
            playing: true,
            track,
            cover_id: 1,
            brand: 0,
        };
        assert!(word_crossfades(
            Kind::Cut,
            shown(1),
            "PLAYING",
            shown(1),
            "PAUSED"
        ));
        assert!(!word_crossfades(
            Kind::Cut,
            shown(1),
            "PAUSED",
            shown(1),
            "PAUSED"
        ));
        assert!(!word_crossfades(
            Kind::Cut,
            shown(1),
            "PLAYING",
            shown(2),
            "PAUSED"
        ));
        assert!(!word_crossfades(
            Kind::Slide,
            shown(1),
            "PLAYING",
            shown(1),
            "PAUSED"
        ));
        let empty = Shown {
            playing: false,
            ..shown(1)
        };
        assert!(!word_crossfades(
            Kind::Cut,
            empty,
            "PLAYING",
            shown(1),
            "PAUSED"
        ));
    }

    #[test]
    fn the_caption_hangs_from_the_covers_bottom_centre_and_moves_with_the_block() {
        assert_eq!(caption_anchor(None), (450.0, 790.0));
        let block = crate::draw::Block {
            scale: 0.5,
            dx: 100.0,
            dy: -50.0,
            alpha: 1.0,
        };
        let (x, y) = caption_anchor(Some(block));
        assert!((x - (960.0 + (450.0 - 960.0) * 0.5 + 100.0)).abs() < 1e-3);
        assert!((y - (540.0 + (790.0 - 540.0) * 0.5 - 50.0)).abs() < 1e-3);
        assert_eq!(caption_width(), 372, "the idle cover's width");
    }

    #[test]
    fn the_idle_dancer_is_160_px_on_screen_48_px_left_of_the_cover_and_centred_on_it() {
        let block = crate::draw::Block {
            scale: crate::idle::SCALE,
            dx: 0.0,
            dy: 0.0,
            alpha: 1.0,
        };
        let seen = block.apply(idle_figure_area());
        let cover = block.apply(Rect {
            x: COVER_X,
            y: COVER_Y,
            w: COVER,
            h: COVER,
        });
        assert!((seen.w - 160.0).abs() < 0.01 && (seen.h - 160.0).abs() < 0.01);
        assert!((cover.x - (seen.x + seen.w) - 48.0).abs() < 0.01);
        assert!(((seen.y + seen.h / 2.0) - (cover.y + cover.h / 2.0)).abs() < 0.01);
    }

    #[test]
    fn the_status_figure_sits_20_px_after_the_state_word_centred_on_its_line() {
        let word = Rect {
            x: 100.0,
            y: 400.0,
            w: 120.0,
            h: 40.0,
        };
        let area = figure_area(word);
        assert_eq!((area.x, area.y, area.w, area.h), (240.0, 404.0, 32.0, 32.0));
    }

    #[test]
    fn the_status_figure_is_the_text_colour_at_035_with_an_accent_dot() {
        let (stroke, dot) = figure_look([200, 100, 0], [0, 255, 51]);
        assert_eq!(stroke, [200.0 / 255.0, 100.0 / 255.0, 0.0, 0.35]);
        assert_eq!(dot, [0.0, 1.0, 51.0 / 255.0, 1.0]);
    }
}
