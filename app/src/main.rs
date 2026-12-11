//! Takt's native TV screen. So far: a window on the brand background that Back closes.

mod event;
mod ffi;

use std::ffi::{CStr, CString};
use std::process::ExitCode;
use std::time::{Duration, Instant};

const WIDTH: i32 = 1920;
const HEIGHT: i32 = 1080;
const BACKGROUND: [u8; 3] = [37, 16, 58];
/// A floor for one frame, so the loop cannot spin where the swap does not wait for the display.
const FRAME: Duration = Duration::from_millis(16);

const SDL_INIT_VIDEO: u32 = 0x20;
const SDL_GL_CONTEXT_MAJOR_VERSION: i32 = 17;
const SDL_GL_CONTEXT_MINOR_VERSION: i32 = 18;
const SDL_GL_CONTEXT_PROFILE_MASK: i32 = 21;
const SDL_GL_CONTEXT_PROFILE_ES: i32 = 4;
const SDL_WINDOWPOS_CENTERED: i32 = 0x2FFF_0000;
const SDL_WINDOW_FULLSCREEN_OPENGL: u32 = 0x1 | 0x2;
const GL_COLOR_BUFFER_BIT: u32 = 0x4000;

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
    let gl = ffi::Gl::load()?;
    let title = CString::new("Takt").expect("no NUL in the title");

    // SAFETY: SDL and GL are called from this thread only, with live arguments.
    unsafe {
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
            title.as_ptr(),
            SDL_WINDOWPOS_CENTERED,
            SDL_WINDOWPOS_CENTERED,
            WIDTH,
            HEIGHT,
            SDL_WINDOW_FULLSCREEN_OPENGL,
        );
        if window.is_null() {
            return Err(failed("window"));
        }
        if (sdl.SDL_GL_CreateContext)(window).is_null() {
            return Err(failed("GL context"));
        }
        (sdl.SDL_GL_SetSwapInterval)(1);

        let [r, g, b] = BACKGROUND.map(|channel| f32::from(channel) / 255.0);
        let mut raw = [0_u64; event::EVENT_SIZE / 8];
        let mut first = true;
        loop {
            let started = Instant::now();
            while (sdl.SDL_PollEvent)(raw.as_mut_ptr().cast()) != 0 {
                let bytes: &[u8; event::EVENT_SIZE] = &*raw.as_ptr().cast();
                if event::decode(bytes, event::SCANCODE_AT).is_some_and(event::quits) {
                    (sdl.SDL_Quit)();
                    return Ok(());
                }
            }
            (gl.glClearColor)(r, g, b, 1.0);
            (gl.glClear)(GL_COLOR_BUFFER_BIT);
            (sdl.SDL_GL_SwapWindow)(window);
            if std::mem::take(&mut first) {
                eprintln!("takt-app: first frame");
            }
            std::thread::sleep(FRAME.saturating_sub(started.elapsed()));
        }
    }
}
