//! Draws one frame, for the loop and for a still alike: the art that is built on first use, and
//! the order of the layers. What a frame shows comes in as a [`Moment`].

use std::time::Instant;

use crate::about_draw::AboutArt;
use crate::colours::{CREAM, NEON, SPLASH};
use crate::dock::{Dock, Playing};
use crate::dock_draw::{DockArt, Show};
use crate::draw::{self, Renderer, Texture};
use crate::figure_draw::{self, FigureArt};
use crate::plane::stage::{Content, Stage as Plane};
use crate::restart_draw::HintArt;
use crate::scene::{self, Stage};
use crate::screen;
use crate::settings::{self, Settings};
use crate::settings_draw::{self, SettingsArt};
use crate::text::Fonts;
use crate::volume_draw::VolumeArt;
use crate::{anim, figure, handover, idle, intro, react, restart, stage};

/// What is built when it is first shown. Owns the intro's figure and the test gradient too.
pub struct Art {
    figure: FigureArt,
    dock: Option<DockArt>,
    // The Settings panel's art and the About card's, built when first shown.
    layer: (Option<SettingsArt>, Option<AboutArt>),
    hint: Option<HintArt>,
    volume: Option<VolumeArt>,
    gradient: Option<Texture>,
}

/// Where the start stands in this frame.
#[derive(Clone, Copy)]
pub enum Opening {
    /// No screen yet: the figure conducts, this many ms after the landing.
    Waiting {
        since: f32,
    },
    /// The figure flies into the screen: ms since the hand-over began, and when that was after the
    /// landing.
    Flight {
        ms: f32,
        at: f32,
    },
    Done,
}

/// Everything one frame shows.
#[derive(Clone, Copy)]
pub struct Moment<'a> {
    pub now: Instant,
    pub view: &'a screen::View,
    pub playing: &'a Playing,
    pub stage: &'a Stage,
    pub idle: &'a idle::Idle,
    pub reaction: &'a react::Reaction,
    pub opening: Opening,
    pub beats_heard: bool,
    /// The dock and how far it is in (0 to 1).
    pub dock: (&'a Dock, f32),
    /// Settings and how far the panel is up (0 to 1).
    pub settings: (&'a Settings, f32),
    /// The restart hint and how far its buttons are in; `None` draws none.
    pub hint: Option<(restart::View, f32)>,
    /// The volume chip's level and mute, and how far it is in; `None` draws none.
    pub volume: Option<((u8, bool), f32)>,
}

impl Art {
    pub fn new(figure: FigureArt, gradient: Option<Texture>) -> Self {
        Self {
            figure,
            dock: None,
            layer: (None, None),
            hint: None,
            volume: None,
            gradient,
        }
    }

    /// The frame: the scene (or the waiting figure), the flight, the dock, Settings with About, the
    /// restart hint, the volume chip, the layer's dimmer and the test gradient, in that order. A
    /// screen with a track is `plane`'s stage; the empty screens are the old scene's.
    pub fn draw(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        moment: &Moment,
        plane: &mut Plane,
    ) -> Result<(), String> {
        let Moment {
            now,
            view,
            stage,
            idle,
            reaction,
            opening,
            beats_heard,
            volume,
            ..
        } = *moment;
        let (dock_amount, (settings, behind)) = (moment.dock.1, moment.settings);
        if let Opening::Waiting { since } = opening {
            // No screen yet: the splash colour with the figure, conducting.
            draw_waiting(renderer, &self.figure, stage, since, beats_heard, reaction);
        } else {
            let track = Content::of(view).is_some();
            let flying = matches!(opening, Opening::Flight { ms, .. } if ms < intro::FLIGHT_MS);
            if track {
                plane.draw(renderer, fonts, view, !flying)?;
            } else {
                draw_scene(
                    stage,
                    renderer,
                    idle,
                    view,
                    (1.0 - dock_amount, behind),
                    now,
                    reaction,
                );
            }
            if let Opening::Flight { ms, at } = opening {
                let target = if track {
                    Some(plane.flight_target(view))
                } else {
                    stage.status_figure_target()
                };
                draw_flight(
                    renderer,
                    &self.figure,
                    ms,
                    at,
                    target,
                    beats_heard,
                    reaction,
                );
            }
        }
        self.settle(renderer, fonts, moment)?;
        if let Some((shown, amount)) = volume {
            let art = self
                .volume
                .get_or_insert_with(|| VolumeArt::build(renderer));
            art.draw(renderer, fonts, shown, amount, &view.palette)?;
        }
        draw_layer_dimmer(renderer, stage, idle, view, settings.dim(now), now);
        if let Some(strip) = &self.gradient {
            draw_gradient_test(renderer, strip);
        }
        Ok(())
    }

    /// Only dock, Settings and hint, so that their focus tweens have run by a later still.
    pub fn settle(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        moment: &Moment,
    ) -> Result<(), String> {
        let (dock, dock_amount) = moment.dock;
        let (settings, behind) = moment.settings;
        draw_dock(
            &mut self.dock,
            renderer,
            fonts,
            dock,
            dock_amount,
            moment.view,
            moment.playing,
            moment.now,
        )?;
        draw_settings(
            &mut self.layer,
            renderer,
            fonts,
            settings,
            moment.view,
            behind,
            moment.now,
        )?;
        if let Some((shown, amount)) = moment.hint {
            let art = self.hint.get_or_insert_with(|| HintArt::build(renderer));
            art.draw(renderer, fonts, shown, amount, moment.now)?;
        }
        Ok(())
    }
}

/// Where the intro stands while the first screen is not ready: the splash colour, the figure and
/// its dot conducting on (`since` ms after the landing), the dot's light breathing on each beat.
fn draw_waiting(
    renderer: &Renderer,
    figure: &figure_draw::FigureArt,
    stage: &Stage,
    since: f32,
    heard: bool,
    react: &react::Reaction,
) {
    let dot = handover::dot(since, heard, react);
    renderer.clear(SPLASH);
    stage.waiting_light(renderer, dot.breath, 160.0);
    let (left, top, side) = intro::BOX;
    let colour = |[r, g, b]: [u8; 3]| [r, g, b, 255].map(|c| f32::from(c) / 255.0);
    figure.draw(
        renderer,
        draw::Rect {
            x: left,
            y: top,
            w: side,
            h: side,
        },
        dot.phase,
        dot.pop,
        (colour(CREAM), colour(NEON)),
        &dot.trail,
    );
}

/// The figure `ms` after the hand-over began (`at` ms after the landing, on a beat point), on its way into the
/// figure of the first screen: the target's box and the colours it settles into. A screen without
/// a figure (paused, offline) lets it fade out where it is.
fn draw_flight(
    renderer: &Renderer,
    figure: &figure_draw::FigureArt,
    ms: f32,
    at: f32,
    target: Option<scene::FigureTarget>,
    heard: bool,
    react: &react::Reaction,
) {
    if ms >= intro::FLIGHT_MS {
        return;
    }
    let progress = intro::flight(ms);
    let (rect, colours) = match target {
        Some((target, text, acc, end)) => {
            let (left, top, side) = intro::flight_box(progress, target);
            (
                (left, top, side),
                intro::flight_colours(progress, text, acc, end),
            )
        }
        None => {
            let (mut stroke, mut dot) = intro::flight_colours(0.0, [0; 3], [0; 3], 1.0);
            let fade = 1.0 - anim::Curve::Out.at((ms / 400.0).clamp(0.0, 1.0));
            stroke[3] *= fade;
            dot[3] *= fade;
            (intro::BOX, (stroke, dot))
        }
    };
    // With beats the dot is the status figure's own, so nothing jumps where the flight ends.
    let dot = figure::Dot::follow(heard, react, || figure::Dot {
        phase: handover::arrival_phase(handover::conduct_phase(at), progress),
        pop: handover::conduct_pop(at + ms),
        trail: handover::conduct_trail(at + ms),
        breath: 0.0,
    });
    figure.draw(
        renderer,
        draw::Rect {
            x: rect.0,
            y: rect.1,
            w: rect.2,
            h: rect.2,
        },
        dot.phase,
        dot.pop,
        colours,
        &dot.trail,
    );
}

/// The start intro: the room's colour with the figure, its dot at `phase`, popped by `pop` and
/// followed by `trail` (no room pass and no dither, so the first frame equals the OS splash).
pub fn draw_intro(renderer: &Renderer, figure: &figure_draw::FigureArt, dot: (f32, f32, &[f32])) {
    renderer.clear(SPLASH);
    let (left, top, side) = intro::BOX;
    let colour = |[r, g, b]: [u8; 3]| [r, g, b, 255].map(|c| f32::from(c) / 255.0);
    let (phase, pop, trail) = dot;
    figure.draw(
        renderer,
        draw::Rect {
            x: left,
            y: top,
            w: side,
            h: side,
        },
        phase,
        pop,
        (colour(CREAM), colour(NEON)),
        trail,
    );
}

/// The scene with the idle look: the cover and text block shrunk and drifting along the dance
/// path, the progress line gone, and the screen dimmed to at least the idle level. `(line,
/// behind)` are how visible the progress line is and how far the Settings panel sits in front.
fn draw_scene(
    stage: &Stage,
    renderer: &draw::Renderer,
    idle: &idle::Idle,
    view: &screen::View,
    (line, behind): (f32, f32),
    now: Instant,
    react: &react::Reaction,
) {
    let look = idle.look(now, idle::Kind::of(view));
    // The idle dimmer is a veil inside every draw of the scene (and in the room pass before its
    // dither), not a black fill over the finished frame, which would round the frame again.
    renderer.set_veil(look.overlay(stage.level(now).dim));
    renderer.set_text(look.text);
    renderer.set_idle_figure(look.figure);
    let block = (look != idle::Look::REST)
        .then_some(draw::Block {
            scale: look.scale,
            dx: look.dx,
            dy: look.dy,
            alpha: look.alpha,
        })
        // Behind the Settings panel the cover and text group sits back: 0.94 and 0.22.
        .or_else(|| {
            (behind > 0.0).then_some(draw::Block {
                scale: 1.0 - 0.06 * behind,
                dx: 0.0,
                dy: 0.0,
                alpha: 1.0 - 0.78 * behind,
            })
        });
    // Only the cover turns (with its ring and sheen): the figure, the text and the caption move
    // but never rotate, a rotated text shimmers.
    let leaning = react::Reaction {
        sway: idle::cover_sway(react.sway, look.lean, react.on),
        ..*react
    };
    stage.draw(
        renderer,
        view.progress,
        (line * look.chrome, view.fill),
        now,
        block,
        &leaning,
    );
    renderer.set_veil(0.0);
    renderer.set_text(1.0);
    renderer.set_idle_figure(0.0);
}

/// The layer's full-screen dimmer, above the panel: it adds only what idle's own dimmer has not
/// darkened yet, so the hand-over to idle never dips.
fn draw_layer_dimmer(
    renderer: &Renderer,
    stage: &Stage,
    idle: &idle::Idle,
    view: &screen::View,
    layer_dim: f32,
    now: Instant,
) {
    if layer_dim <= 0.0 {
        return;
    }
    let look = idle.look(now, idle::Kind::of(view));
    let alpha = idle::extra_overlay(layer_dim, &look, stage.level(now).dim);
    if alpha > 0.0 {
        let full = draw::Rect {
            x: 0.0,
            y: 0.0,
            w: draw::WIDTH as f32,
            h: draw::HEIGHT as f32,
        };
        renderer.fill(full, [0.0, 0.0, 0.0, alpha]);
    }
}

/// Draws the Settings panel at `amount` (0 closed, 1 open).
fn draw_settings(
    art: &mut (Option<SettingsArt>, Option<AboutArt>),
    renderer: &Renderer,
    fonts: &Fonts,
    settings: &Settings,
    view: &screen::View,
    amount: f32,
    now: Instant,
) -> Result<(), String> {
    if amount <= 0.0 {
        return Ok(());
    }
    let (panel, about) = art;
    let art = panel.get_or_insert_with(|| SettingsArt::build(renderer, now));
    art.draw(
        renderer,
        fonts,
        &settings_draw::Show {
            now,
            amount,
            focus: settings.focus(),
            pressed: settings.pressed(),
            pin: settings.shown_pin(),
            revealed: settings.revealed(),
            server: &view.server,
            link: view.mode.link(),
            player: &view.player,
            draft: settings.draft(),
            saved: settings.saved_note(now),
            delay_ms: settings.delay(),
            reaction: settings.reaction(),
            version: env!("CARGO_PKG_VERSION"),
            palette: &view.palette,
        },
    )?;
    let card = settings.about_amount(now);
    if card > 0.0 {
        about
            .get_or_insert_with(|| AboutArt::build(renderer))
            .draw(
                renderer,
                fonts,
                card,
                &view.palette,
                env!("CARGO_PKG_VERSION"),
                settings.pressed() == Some(settings::Row::Close),
            )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments, reason = "one call site per frame")]
fn draw_dock(
    art: &mut Option<DockArt>,
    renderer: &Renderer,
    fonts: &Fonts,
    dock: &Dock,
    amount: f32,
    view: &screen::View,
    playing: &Playing,
    now: Instant,
) -> Result<(), String> {
    if amount <= 0.0 {
        return Ok(());
    }
    let art = art.get_or_insert_with(|| DockArt::build(renderer, now));
    art.draw(
        renderer,
        fonts,
        &Show {
            amount,
            now,
            active: view.mode.has_track(),
            focus: dock.focus(),
            pressed: dock.pressed(),
            pending: dock.pending(),
            playing: playing.playing,
            position_ms: playing.position_ms,
            duration_ms: playing.duration_ms,
            seek_ms: dock.seek_target(),
            palette: &view.palette,
        },
    )
}

/// The test pattern: the same dark gradient (#0b0d12 to #17161c) over the top half through the
/// room's dithered pass and over the bottom half plainly, so the two show what the dither does.
fn draw_gradient_test(renderer: &Renderer, strip: &draw::Texture) {
    renderer.room(
        strip,
        draw::RoomLook {
            tint: [0.0; 3],
            tint_amount: 0.0,
            vignette: 0.0,
            dim: 0.0,
            alpha: 1.0,
            shadow: 0.0,
            shadow_box: [0.0, 0.0, 1.0, 1.0],
            lights: stage::Lights::OFF,
        },
    );
    renderer.draw(
        strip,
        draw::Rect {
            x: 0.0,
            y: draw::HEIGHT as f32 / 2.0,
            w: draw::WIDTH as f32,
            h: draw::HEIGHT as f32 / 2.0,
        },
        [1.0; 4],
    );
}
