//! Draws a still or a series of a recorded session (see `session` and the `TAKT_SESSION`
//! switches in `still`): the recording is played on its own clock, step by step, and the frames of
//! the span are saved as they are drawn. No daemon, no worker thread: the run may wait for a scene,
//! the clock does not.

use std::path::Path;
use std::time::Instant;

use crate::dock::{Dock, Playing};
use crate::draw::Renderer;
use crate::frame_draw::{Art, Moment, Opening};
use crate::pixels;
use crate::plane::stage::{make, Content, Stage as Plane};
use crate::scene::{Fixed, Scene, Stage};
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
    let fixed = Fixed::new();
    let mut stage = Stage::default();
    // The drift counts from the recording's start, so a still is the same each time.
    let mut plane = Plane::new(player.at(0.0));
    // No input in a session: the dock and Settings stay closed (they are not drawn at 0).
    let (dock, settings) = (Dock::new(), Settings::default());
    for (ms, frame) in span.steps() {
        let now = player.at(ms);
        let view = player.view(now)?;
        if Content::of(&view).is_some() {
            // No worker: the pictures are made here, the clock waits for them.
            if let Some(content) = plane.wants(&view) {
                plane.take(renderer, make(fonts, content)?);
            }
        } else {
            stage.update(&view, || Scene::build(renderer, fonts, &fixed, &view), now)?;
        }
        stage.advance(now);
        let reaction = player.react(now, view.playing, stage.in_transition());
        plane.step(now, &view, player.facts());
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
        art.draw(renderer, fonts, &moment, &mut plane)?;
        pixels::save_png(&renderer.read_frame(), &still.frame_path(n))?;
    }
    Ok(())
}
