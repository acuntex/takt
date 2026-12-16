//! Draws one frame, for the loop and for a still alike: the art that is built on first use, and
//! the order of the layers. What a frame shows comes in as a [`Moment`].

use std::time::Instant;

use crate::about_draw::AboutArt;
use crate::dock::{Dock, Focus, Playing};
use crate::dock_draw::{DockArt, Show};
use crate::draw::{self, Renderer};
use crate::plane::controls;
use crate::plane::stage::Stage as Plane;
use crate::restart;
use crate::restart_draw::HintArt;
use crate::screen;
use crate::settings::{self, Settings};
use crate::settings_draw::{self, SettingsArt};
use crate::text::Fonts;
use crate::volume_draw::VolumeArt;

/// What is built when it is first shown.
#[derive(Default)]
pub struct Art {
    dock: Option<DockArt>,
    // The Settings panel's art and the About card's, built when first shown.
    layer: (Option<SettingsArt>, Option<AboutArt>),
    hint: Option<HintArt>,
    volume: Option<VolumeArt>,
}

/// Everything one frame shows.
#[derive(Clone, Copy)]
pub struct Moment<'a> {
    pub now: Instant,
    pub view: &'a screen::View,
    pub playing: &'a Playing,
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
    /// The frame: the scene, the dock, Settings with About, the
    /// restart hint, the volume chip and the layer's dimmer, in that order. The scene is
    /// `plane`'s stage.
    pub fn draw(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        moment: &Moment,
        plane: &mut Plane,
    ) -> Result<(), String> {
        let Moment {
            now, view, volume, ..
        } = *moment;
        let (settings, behind) = moment.settings;
        let hints = moment.dock.1 <= 0.0 && behind <= 0.0;
        let (dock, dock_amount) = moment.dock;
        let focused = dock.visible() && dock_amount > 0.0 && dock.focus() == Focus::Seek;
        let playing = moment.playing;
        let seek = controls::seek_of(
            (playing.position_ms, playing.duration_ms),
            focused,
            dock.seek_target(),
        )
        .filter(|_| playing.active);
        plane.draw(renderer, fonts, view, hints, seek.as_ref())?;
        self.settle(renderer, fonts, moment, plane)?;
        if let Some((shown, amount)) = volume {
            let art = self
                .volume
                .get_or_insert_with(|| VolumeArt::build(renderer));
            art.draw(renderer, fonts, shown, amount, &view.palette)?;
        }
        draw_layer_dimmer(renderer, settings.dim(now));
        Ok(())
    }

    /// Only dock, Settings and hint, so that their focus tweens have run by a later still.
    pub fn settle(
        &mut self,
        renderer: &Renderer,
        fonts: &Fonts,
        moment: &Moment,
        plane: &Plane,
    ) -> Result<(), String> {
        let (dock, dock_amount) = moment.dock;
        let (settings, behind) = moment.settings;
        draw_dock(
            &mut self.dock,
            (renderer, fonts),
            (dock, dock_amount),
            moment,
            plane,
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
            let art = self.hint.get_or_insert_with(HintArt::build);
            art.draw(renderer, fonts, (shown, plane.layout()), amount, moment.now)?;
        }
        Ok(())
    }
}

/// The layer's full-screen dimmer, above the panel.
fn draw_layer_dimmer(renderer: &Renderer, layer_dim: f32) {
    if layer_dim <= 0.0 {
        return;
    }
    let full = draw::Rect {
        x: 0.0,
        y: 0.0,
        w: draw::WIDTH as f32,
        h: draw::HEIGHT as f32,
    };
    renderer.fill(full, [0.0, 0.0, 0.0, layer_dim]);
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

/// The controls at `amount` (0 hidden, 1 shown) and the disc on the cover after a command.
fn draw_dock(
    art: &mut Option<DockArt>,
    (renderer, fonts): (&Renderer, &Fonts),
    (dock, amount): (&Dock, f32),
    moment: &Moment,
    plane: &Plane,
) -> Result<(), String> {
    let (now, playing) = (moment.now, moment.playing);
    let sent = dock.last_sent();
    let disc = sent.is_some_and(|(_, at)| {
        now.saturating_duration_since(at).as_secs_f32() * 1000.0 < controls::DISC_MS
    });
    if amount <= 0.0 && !disc {
        return Ok(());
    }
    let art = art.get_or_insert_with(|| DockArt::build(now));
    art.draw(
        renderer,
        fonts,
        &Show {
            amount,
            now,
            active: moment.view.mode.has_track(),
            seekable: playing.position_ms.is_some() && playing.duration_ms.is_some(),
            focus: dock.focus(),
            pressed: dock.pressed(),
            playing: playing.playing,
            sent,
            floor: plane.ground(moment.view),
            layout: plane.layout(),
        },
    )
}
