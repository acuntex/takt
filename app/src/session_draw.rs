//! Draws a still or a series of a recorded session (see `session` and the `TAKT_SESSION`
//! switches in `still`): the recording is played on its own clock, step by step, and the frames of
//! the span are saved as they are drawn. No daemon, no worker thread: the run may wait for a scene,
//! the clock does not.

use std::io::Write;
use std::path::Path;
use std::time::Instant;

use crate::dock::{Dock, Playing};
use crate::draw::Renderer;
use crate::frame_draw::{Art, Moment};
use crate::pixels;
use crate::plane::stage::make;
use crate::session::{Player, Session, Span};
use crate::settings::Settings;
use crate::still::Still;
use crate::text::Fonts;

/// Plays the recording in `dir` up to the end of `span` and saves each of its frames where
/// `still` says (a file each, or raw RGBA on stdout), each before the next is drawn.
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
    let player = Player::open(dir, Instant::now())?;
    span.within(player.seconds())?;
    let mut session = Session::new(player, span, still.splash());
    let mut out = std::io::stdout().lock();
    // No input in a session: the dock and Settings stay closed (they are not drawn at 0).
    let (dock, settings) = (Dock::new(), Settings::default());
    for (ms, frame) in span.steps() {
        // No worker: the pictures are made here, the clock waits for them.
        let view = session.advance(ms, |plane, view| {
            if let Some(content) = plane.wants(view) {
                plane.take(renderer, make(fonts, content)?);
            }
            Ok(())
        })?;
        let now = session.player.at(ms);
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
            dock: (&dock, 0.0),
            settings: (&settings, 0.0),
            hint: None,
            volume: None,
        };
        art.draw(renderer, fonts, &moment, &mut session.plane)?;
        let picture = renderer.read_frame();
        if still.piped() {
            out.write_all(&picture.data)
                .map_err(|e| format!("cannot write a frame: {e}"))?;
        } else {
            pixels::save_png(&picture, &still.frame_path(n))?;
        }
    }
    out.flush()
        .map_err(|e| format!("cannot write a frame: {e}"))
}
