//! Takt's native TV screen: the playing screen, following the daemon. Back closes it.

mod anim;
mod art;
mod client;
mod control;
mod dock;
mod dock_draw;
mod draw;
mod empty;
mod event;
mod ffi;
mod http;
mod idle;
mod motion;
mod palette;
mod pixels;
mod scene;
mod screen;
mod shapes;
mod status;
mod text;
mod wrap;

use std::ffi::{c_void, CStr};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use client::Event;
use control::Control;
use dock::{Do, Dock, Playing};
use dock_draw::{DockArt, Show};
use draw::Renderer;
use scene::{Scene, Stage};
use screen::{Mode, Screen};
use text::Fonts;

const DAEMON: &str = "127.0.0.1:3927";
/// A floor for one frame, so the loop cannot spin where the swap does not wait for the display.
const FRAME: Duration = Duration::from_millis(16);
/// How often a hidden window looks for events: nothing is drawn meanwhile.
const HIDDEN_POLL: Duration = Duration::from_millis(100);
/// The dock's slide in, and out at 0.7 times that (the motion guide).
const DOCK_IN_MS: f32 = 450.0;
const DOCK_OUT_MS: f32 = 315.0;
/// How long a screenshot waits for the daemon's artwork before it takes what it has.
const SHOT_WAIT: Duration = Duration::from_secs(3);

const SDL_INIT_VIDEO: u32 = 0x20;
const SDL_GL_CONTEXT_MAJOR_VERSION: i32 = 17;
const SDL_GL_CONTEXT_MINOR_VERSION: i32 = 18;
const SDL_GL_CONTEXT_PROFILE_MASK: i32 = 21;
const SDL_GL_CONTEXT_PROFILE_ES: i32 = 4;
const SDL_WINDOWPOS_CENTERED: i32 = 0x2FFF_0000;
const SDL_WINDOW_FULLSCREEN_OPENGL: u32 = 0x1 | 0x2;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("takt-app: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let sdl = ffi::Sdl::load()?;
    let ttf = ffi::Ttf::load()?;
    let gl = ffi::Gl::load()?;

    // SAFETY: SDL and GL are called from this thread only, with live arguments.
    let window = unsafe {
        let failed = |what: &str| {
            let error = CStr::from_ptr((sdl.SDL_GetError)()).to_string_lossy();
            format!("{what}: {error}")
        };
        // Without this hint webOS keeps the Back key to itself.
        (sdl.SDL_SetHint)(
            c"SDL_WEBOS_ACCESS_POLICY_KEYS_BACK".as_ptr(),
            c"true".as_ptr(),
        );
        if (sdl.SDL_Init)(SDL_INIT_VIDEO) != 0 {
            return Err(failed("SDL_Init"));
        }
        (sdl.SDL_GL_SetAttribute)(SDL_GL_CONTEXT_PROFILE_MASK, SDL_GL_CONTEXT_PROFILE_ES);
        (sdl.SDL_GL_SetAttribute)(SDL_GL_CONTEXT_MAJOR_VERSION, 2);
        // Desktop SDL defaults to 2.1, which GLX refuses for ES.
        (sdl.SDL_GL_SetAttribute)(SDL_GL_CONTEXT_MINOR_VERSION, 0);
        let window = (sdl.SDL_CreateWindow)(
            c"Takt".as_ptr(),
            SDL_WINDOWPOS_CENTERED,
            SDL_WINDOWPOS_CENTERED,
            draw::WIDTH as i32,
            draw::HEIGHT as i32,
            SDL_WINDOW_FULLSCREEN_OPENGL,
        );
        if window.is_null() {
            return Err(failed("window"));
        }
        if (sdl.SDL_GL_CreateContext)(window).is_null() {
            return Err(failed("GL context"));
        }
        (sdl.SDL_GL_SetSwapInterval)(1);
        window
    };

    let result = show(sdl, ttf, gl, window);
    // SAFETY: `show` has returned, so no texture outlives the context.
    unsafe { (sdl.SDL_Quit)() };
    result
}

/// Draws until a quit event, or once into `TAKT_SHOT` when that names a file.
fn show(sdl: ffi::Sdl, ttf: ffi::Ttf, gl: ffi::Gl, window: *mut c_void) -> Result<(), String> {
    let shot = std::env::var_os("TAKT_SHOT").map(PathBuf::from);
    let renderer = Renderer::new(gl)?;
    let fonts = Fonts::open(sdl, ttf)?;
    let daemon = std::env::var("TAKT_DAEMON").unwrap_or_else(|_| DAEMON.to_owned());
    let events = client::spawn(daemon.clone());
    let mut control = Control::spawn(daemon);
    let mut screen = Screen::new();
    let mut dock = Dock::new();
    let mut dock_art: Option<DockArt> = None;
    let mut dock_amount = 0.0_f32;
    let mut dock_tween = anim::Tween::new(0.0, 1.0, Instant::now());
    let mut last_track = 0;
    let mut stage = Stage::default();
    let mut raw = [0_u64; event::EVENT_SIZE / 8];
    let mut first = true;
    let began = Instant::now();
    let shot_at: Option<u64> = std::env::var("TAKT_SHOT_AT_MS")
        .ok()
        .and_then(|v| v.parse().ok());
    // A change in the fake daemon's cycle comes after a few seconds.
    let shot_wait = if shot_at.is_some() {
        Duration::from_secs(15)
    } else {
        Duration::ZERO
    };
    let mut heard = false;
    let mut idle = idle::Idle::new(Instant::now());
    // The window is hidden or minimised: events are still read, nothing is drawn.
    let mut hidden = false;
    loop {
        let started = Instant::now();
        while let Ok(event) = events.try_recv() {
            heard |= matches!(event, Event::Artwork { .. });
            screen.apply(event, started);
        }
        screen.tick(started);
        let view = screen.view(started);
        // The dock controls a track; without one only Back means something.
        let track = matches!(view.mode, Mode::Playing | Mode::Paused);
        let playing = Playing {
            active: track,
            playing: view.playing,
            position_ms: view.position_ms,
            duration_ms: view.duration_ms,
        };
        idle.update(started, view.playing);
        if idle.is_idle() {
            dock.close();
        }
        if std::mem::replace(&mut last_track, view.track) != view.track {
            dock.new_track();
        }
        // SAFETY: the buffer is as large as an SDL_Event and aligned for it.
        unsafe {
            while (sdl.SDL_PollEvent)(raw.as_mut_ptr().cast()) != 0 {
                let bytes: &[u8; event::EVENT_SIZE] = &*raw.as_ptr().cast();
                let input = event::decode(bytes, event::SCANCODE_AT);
                if input.is_some_and(event::quits) {
                    return Ok(());
                }
                // Activity restarts the idle timer; the input that wakes an idle screen may have
                // nothing else to do (OK, Back, a click).
                if let Some(passes) = input.and_then(event::wakes) {
                    if idle.touch(started, view.playing) && !passes {
                        continue;
                    }
                }
                match input {
                    Some(event::Input::Window(change)) => match change {
                        event::Window::Hidden => hidden = true,
                        event::Window::Shown => {
                            hidden = false;
                            idle.touch(started, view.playing);
                        }
                        // Home or an overlay took the focus: no dock, no focus look, the music and
                        // the picture go on.
                        event::Window::FocusLost => dock.close(),
                        event::Window::FocusGained => {}
                    },
                    Some(event::Input::Motion { x, y }) => {
                        dock.pointer_moved(dock_draw::hit(x as f32, y as f32), &playing, started);
                    }
                    Some(event::Input::Press { x, y }) => {
                        let hit = dock_draw::hit(x as f32, y as f32);
                        dock.pointer_pressed(hit, &playing, started);
                    }
                    Some(event::Input::Release { x, y }) => {
                        let hit = dock_draw::hit(x as f32, y as f32);
                        if act_on(
                            dock.pointer_released(hit, &playing, started),
                            &mut control,
                            started,
                        ) {
                            return Ok(());
                        }
                    }
                    _ => {}
                }
                if let Some(event::Input::Key(code)) = input {
                    if let Some(key) = event::key(code) {
                        control.press(key, started);
                        let act = dock.key(key, &playing, started);
                        if act_on(act, &mut control, started) {
                            return Ok(());
                        }
                    }
                }
            }
        }
        if hidden {
            std::thread::sleep(HIDDEN_POLL);
            continue;
        }
        dock.sync(&playing);
        if act_on(dock.tick(started), &mut control, started) {
            return Ok(());
        }
        stage.update(&view, || Scene::build(&renderer, &fonts, &view), started)?;
        stage.advance(started);

        if let Some(path) = &shot {
            // A screenshot waits for what the daemon has to say, but not forever; with
            // TAKT_SHOT_AT_MS it waits for a track change and shows the frame that long into it.
            let waited = began.elapsed();
            let shot_min = Duration::from_millis(
                std::env::var("TAKT_SHOT_MIN_MS")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0),
            );
            let at = match shot_at {
                Some(ms) => stage
                    .started()
                    .filter(|_| stage.in_transition())
                    .map(|since| since + Duration::from_millis(ms)),
                // TAKT_SHOT_MIN_MS keeps the shot back, e.g. until a lost link shows as offline.
                None => (heard && !stage.in_transition() && waited >= shot_min).then_some(started),
            };
            let Some(at) = at
                .or_else(|| (waited >= SHOT_WAIT.max(shot_wait).max(shot_min)).then_some(started))
            else {
                std::thread::sleep(FRAME);
                continue;
            };
            if let Ok(focus) = std::env::var("TAKT_DOCK") {
                show_dock_for_shot(&mut dock, &focus, &playing, started);
                dock_amount = 1.0;
            }
            // TAKT_POINTER=x,y puts the pointer there, as a hover would.
            if let Some((x, y)) = std::env::var("TAKT_POINTER")
                .ok()
                .and_then(|v| v.split_once(',').map(|(x, y)| (x.to_owned(), y.to_owned())))
                .and_then(|(x, y)| {
                    Some((x.trim().parse::<f32>().ok()?, y.trim().parse::<f32>().ok()?))
                })
                .filter(|_| track)
            {
                dock.pointer_moved(dock_draw::hit(x, y), &playing, started);
                dock_amount = 1.0;
            }
            // TAKT_SHOT_AFTER_MS shows the animations that far in (the empty screens fade in).
            let after = std::env::var("TAKT_SHOT_AFTER_MS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            let at = at + Duration::from_millis(after);
            // TAKT_SHOT_IDLE_S=n shows the screen n seconds without input (idle after 30 or 15).
            if let Some(secs) = std::env::var("TAKT_SHOT_IDLE_S")
                .ok()
                .and_then(|v| v.parse::<f32>().ok())
            {
                idle = idle::Idle::new(at - Duration::from_secs_f32(secs));
                idle.update(at, view.playing);
            }
            // A still frame has no history: draw the dock once earlier, so its focus and press
            // tweens have run their course by the frame that is saved (the scene redraws over it).
            draw_dock(
                &mut dock_art,
                &renderer,
                &fonts,
                &dock,
                dock_amount,
                &view,
                &playing,
                at - Duration::from_millis(600),
            )?;
            draw_scene(&stage, &renderer, &idle, &view, 1.0 - dock_amount, at);
            draw_dock(
                &mut dock_art,
                &renderer,
                &fonts,
                &dock,
                dock_amount,
                &view,
                &playing,
                at,
            )?;
            return pixels::save_png(&renderer.read_frame(), path);
        }
        // The dock comes in softly and leaves shorter and accelerating; a key during the exit
        // reverses it from where it is.
        if dock.visible() {
            dock_tween.set(started, 1.0, DOCK_IN_MS, anim::Curve::Out);
        } else {
            dock_tween.set(started, 0.0, DOCK_OUT_MS, anim::Curve::CoverOut);
        }
        dock_amount = dock_tween.value(started);
        draw_scene(&stage, &renderer, &idle, &view, 1.0 - dock_amount, started);
        draw_dock(
            &mut dock_art,
            &renderer,
            &fonts,
            &dock,
            dock_amount,
            &view,
            &playing,
            started,
        )?;
        // SAFETY: the window and its context are alive.
        unsafe { (sdl.SDL_GL_SwapWindow)(window) };
        if std::mem::take(&mut first) {
            eprintln!("takt-app: first frame");
        }
        std::thread::sleep(FRAME.saturating_sub(started.elapsed()));
    }
}

/// The scene with the idle look: the cover and text block shrunk and hopping, the progress line
/// gone, and the screen dimmed to at least the idle level.
fn draw_scene(
    stage: &Stage,
    renderer: &draw::Renderer,
    idle: &idle::Idle,
    view: &screen::View,
    line: f32,
    now: Instant,
) {
    let look = idle.look(now, view.playing);
    let block = (look != idle::Look::REST).then_some(draw::Block {
        scale: look.scale,
        dx: look.dx,
        dy: look.dy,
        alpha: look.alpha,
    });
    stage.draw(renderer, view.progress, line * look.chrome, now, block);
    let overlay = look.overlay(stage.level(now).dim);
    if overlay > 0.0 {
        let full = draw::Rect {
            x: 0.0,
            y: 0.0,
            w: draw::WIDTH as f32,
            h: draw::HEIGHT as f32,
        };
        renderer.fill(full, [0.0, 0.0, 0.0, overlay]);
    }
}

/// Carries out what the dock asked for; true when the app should end.
fn act_on(act: Do, control: &mut Control, now: Instant) -> bool {
    match act {
        Do::Nothing => {}
        Do::Transport(transport) => control.transport(transport, now),
        Do::SeekTo(position_ms) => control.seek(position_ms),
        Do::Quit => return true,
        Do::OpenSettings => {}
    }
    false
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
            active: matches!(view.mode, Mode::Playing | Mode::Paused),
            focus: dock.focus(),
            pressed: dock.pressed(),
            playing: playing.playing,
            position_ms: playing.position_ms,
            duration_ms: playing.duration_ms,
            seek_ms: dock.seek_target(),
            palette: &view.palette,
        },
    )
}

/// Opens the dock with the focus on `focus` for a screenshot.
fn show_dock_for_shot(dock: &mut Dock, focus: &str, playing: &Playing, now: Instant) {
    // A stray pointer event at start may have raised it already: start from a hidden dock.
    dock.close();
    use event::Key;
    dock.key(Key::Down, playing, now);
    match focus {
        "prev" => dock.key(Key::Left, playing, now),
        "next" => dock.key(Key::Right, playing, now),
        "settings" => {
            dock.key(Key::Right, playing, now);
            dock.key(Key::Right, playing, now)
        }
        "seek" => dock.key(Key::Up, playing, now),
        _ => Do::Nothing,
    };
}
