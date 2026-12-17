//! Draws a still or a series of a recorded session (see `session` and the `TAKT_SESSION`
//! switches in `still`): the recording is played on its own clock, step by step, and the frames of
//! the span are saved as they are drawn. No daemon, no worker thread: the run may wait for a scene,
//! the clock does not.

use std::path::Path;
use std::time::Instant;

use crate::batch::Batch;
use crate::dock::{Dock, Playing};
use crate::draw::{tint, Rect, Renderer, HEIGHT, WIDTH};
use crate::frame_draw::{Art, Moment, Opening};
use crate::pixels;
use crate::plane::figure::{Field, Figure, Pose};
use crate::scene::{Fixed, Scene, Stage};
use crate::screen::Mode;
use crate::session::{Player, Span};
use crate::settings::Settings;
use crate::still::Still;
use crate::text::Fonts;

/// Plays the recording in `dir` up to the end of `span` and saves each of its frames where
/// `still` says, each before the next is drawn.
pub fn shoot(
    renderer: &Renderer,
    fonts: &Fonts,
    art: &mut Art,
    still: &Still,
    dir: &Path,
    span: Span,
) -> Result<(), String> {
    // The recording's start: every time after it is counted from here, so where it lies on the
    // host's clock does not matter.
    let mut player = Player::open(dir, Instant::now())?;
    span.within(player.seconds())?;
    if still.figure() {
        return shoot_figure(renderer, &mut player, still, span);
    }
    let fixed = Fixed::new();
    let mut stage = Stage::default();
    // No input in a session: the dock and Settings stay closed (they are not drawn at 0).
    let (dock, settings) = (Dock::new(), Settings::default());
    for (ms, frame) in span.steps() {
        let now = player.at(ms);
        let view = player.view(now)?;
        stage.update(&view, || Scene::build(renderer, fonts, &fixed, &view), now)?;
        stage.advance(now);
        let reaction = player.react(now, view.playing, stage.in_transition());
        let Some(n) = frame else {
            continue;
        };
        let playing = Playing {
            active: view.mode.has_track(),
            playing: view.playing,
            position_ms: view.position_ms,
            duration_ms: view.duration_ms,
        };
        let moment = Moment {
            now,
            view: &view,
            playing: &playing,
            stage: &stage,
            idle: player.idle(),
            reaction: &reaction,
            opening: Opening::Done,
            beats_heard: false,
            dock: (&dock, 0.0),
            settings: (&settings, 0.0),
            hint: None,
            volume: None,
        };
        art.draw(renderer, fonts, &moment)?;
        pixels::save_png(&renderer.read_frame(), &still.frame_path(n))?;
    }
    Ok(())
}

/// Where the figure stands on the new screen: the middle, the plane, and 560 px for the 138 units
/// of its field.
const FIGURE: Field = Field {
    x: 960.0,
    plane: 600.0,
    unit: 560.0 / 138.0,
};

/// The figure of the new screen alone between sky and floor, at each frame of the span.
fn shoot_figure(
    renderer: &Renderer,
    player: &mut Player,
    still: &Still,
    span: Span,
) -> Result<(), String> {
    let mut figure = Figure::new();
    let mut batch = Batch::default();
    for (ms, frame) in span.steps() {
        let now = player.at(ms);
        let view = player.view(now)?;
        player.react(now, view.playing, false);
        let Some((facts, place)) = player.facts() else {
            continue;
        };
        let pose = match view.mode {
            Mode::Playing => Pose::Live,
            Mode::Paused | Mode::Offline => Pose::Rest,
            Mode::Brand(_) => Pose::Logo,
        };
        figure.step(now, &facts, place, view.beat_reaction.gain(), pose);
        let Some(n) = frame else {
            continue;
        };
        let scene = player.scene();
        batch.clear();
        let floor = Rect {
            x: 0.0,
            y: FIGURE.plane,
            w: WIDTH as f32,
            h: HEIGHT as f32 - FIGURE.plane,
        };
        batch.rect(floor, 0.0, tint(scene.floor, 1.0));
        figure.draw(&mut batch, FIGURE, &scene);
        renderer.clear(scene.sky);
        renderer.batch(&batch);
        pixels::save_png(&renderer.read_frame(), &still.frame_path(n))?;
    }
    Ok(())
}
