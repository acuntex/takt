//! Takt's native TV screen. So far: a sample scene on the brand background that Back closes.

mod client;
mod draw;
mod event;
mod ffi;
mod http;
mod pixels;
mod status;
mod text;

use std::ffi::{c_void, CStr};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use client::Event;
use draw::{Rect, Renderer, Texture};
use text::{Face, Fonts};

const BACKGROUND: [u8; 3] = [37, 16, 58];
const LIGHT: [u8; 4] = [253, 240, 185, 255];
const SAND: [u8; 4] = [182, 172, 163, 255];
const DAEMON: &str = "127.0.0.1:3927";
const ICON: &[u8] = include_bytes!("../../packaging/largeIcon.png");
/// A floor for one frame, so the loop cannot spin where the swap does not wait for the display.
const FRAME: Duration = Duration::from_millis(16);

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
    let scene = sample_scene(&renderer, &Fonts::open(sdl, ttf)?)?;
    let daemon = std::env::var("TAKT_DAEMON").unwrap_or_else(|_| DAEMON.to_owned());
    let events = client::spawn(daemon);
    let mut shown = None;
    let mut raw = [0_u64; event::EVENT_SIZE / 8];
    let mut first = true;
    loop {
        let started = Instant::now();
        // SAFETY: the buffer is as large as an SDL_Event and aligned for it.
        unsafe {
            while (sdl.SDL_PollEvent)(raw.as_mut_ptr().cast()) != 0 {
                let bytes: &[u8; event::EVENT_SIZE] = &*raw.as_ptr().cast();
                if event::decode(bytes, event::SCANCODE_AT).is_some_and(event::quits) {
                    return Ok(());
                }
            }
        }

        while let Ok(event) = events.try_recv() {
            log_event(&event, &mut shown);
        }

        renderer.clear(BACKGROUND);
        for (texture, rect) in &scene {
            renderer.draw(texture, *rect, [1.0; 4]);
        }
        let track = Rect {
            x: 870.0,
            y: 748.0,
            w: 954.0,
            h: 6.0,
        };
        renderer.fill(track, [1.0, 1.0, 1.0, 0.14]);

        if let Some(path) = &shot {
            return pixels::save_png(&renderer.read_frame(), path);
        }
        // SAFETY: the window and its context are alive.
        unsafe { (sdl.SDL_GL_SwapWindow)(window) };
        if std::mem::take(&mut first) {
            eprintln!("takt-app: first frame");
        }
        std::thread::sleep(FRAME.saturating_sub(started.elapsed()));
    }
}

/// A placeholder until the playing screen exists: the icon where the cover will sit, and two lines.
fn sample_scene(renderer: &Renderer, fonts: &Fonts) -> Result<Vec<(Texture, Rect)>, String> {
    let icon = renderer.upload(&pixels::decode(ICON)?);
    let cover = Rect {
        x: 150.0,
        y: 190.0,
        w: 600.0,
        h: 600.0,
    };
    let mut scene = vec![(icon, cover)];
    for (face, size, line, color, y) in [
        (Face::Display, 124, "TAKT", LIGHT, 420.0),
        (Face::Sans, 46, "Native screen · drawing test", SAND, 600.0),
    ] {
        if let Some(image) = fonts.line(face, size, line, color)? {
            let texture = renderer.upload(&image);
            let rect = Rect {
                x: 870.0,
                y,
                w: texture.width as f32,
                h: texture.height as f32,
            };
            scene.push((texture, rect));
        }
    }
    Ok(scene)
}

/// Until the playing screen exists, what the daemon reports goes to stderr.
fn log_event(event: &Event, shown: &mut Option<(status::State, Option<String>)>) {
    match event {
        Event::Online => eprintln!("takt-app: daemon online"),
        Event::Offline => eprintln!("takt-app: daemon offline"),
        Event::Status(status) => {
            let now = (status.state, status.title.clone());
            if shown.as_ref() != Some(&now) {
                eprintln!("takt-app: status {:?} {:?}", now.0, now.1);
                *shown = Some(now);
            }
        }
        Event::Artwork { revision, image } => {
            let size = image.as_ref().map(Vec::len);
            eprintln!("takt-app: artwork revision {revision}, bytes {size:?}");
        }
    }
}
