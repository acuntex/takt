//! The SDL2 and GLES2 functions the app uses, opened at runtime: the build needs no SDK.

use std::ffi::{c_char, c_int, c_void};

macro_rules! api {
    ($name:ident, $so:literal, $($f:ident($($a:ty),*) $(-> $r:ty)?;)*) => {
        #[allow(non_snake_case)]
        pub struct $name {
            $(pub $f: unsafe extern "C" fn($($a),*) $(-> $r)?,)*
        }

        impl $name {
            pub fn load() -> Result<Self, String> {
                let error = |e: libloading::Error| format!("{}: {e}", $so);
                // SAFETY: the signatures below are those of the C headers. The library is leaked,
                // so the copied function pointers stay valid for the life of the process.
                unsafe {
                    let library = libloading::Library::new($so).map_err(error)?;
                    let library = Box::leak(Box::new(library));
                    Ok(Self {
                        $($f: *library.get(stringify!($f).as_bytes()).map_err(error)?,)*
                    })
                }
            }
        }
    };
}

api!(Sdl, "libSDL2-2.0.so.0",
    SDL_Init(u32) -> c_int;
    SDL_Quit();
    SDL_GetError() -> *const c_char;
    SDL_SetHint(*const c_char, *const c_char) -> c_int;
    SDL_GL_SetAttribute(c_int, c_int) -> c_int;
    SDL_CreateWindow(*const c_char, c_int, c_int, c_int, c_int, u32) -> *mut c_void;
    SDL_GL_CreateContext(*mut c_void) -> *mut c_void;
    SDL_GL_SetSwapInterval(c_int) -> c_int;
    SDL_GL_SwapWindow(*mut c_void);
    SDL_PollEvent(*mut c_void) -> c_int;
);

api!(Gl, "libGLESv2.so.2",
    glClearColor(f32, f32, f32, f32);
    glClear(u32);
);

#[cfg(test)]
mod tests {
    // The instance exists only to fail loading.
    #![allow(dead_code)]

    api!(Missing, "libtakt-missing.so", missing_symbol(););

    #[test]
    fn a_missing_library_is_named() {
        let error = Missing::load().err().expect("the library does not exist");
        assert!(error.contains("libtakt-missing.so"), "{error}");
    }
}
