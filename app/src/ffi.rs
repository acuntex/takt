//! The SDL2 and GLES2 functions the app uses, opened at runtime: the build needs no SDK.

use std::ffi::{c_char, c_int, c_void};

macro_rules! api {
    ($name:ident, $so:literal, $($f:ident($($a:ty),*) $(-> $r:ty)?;)*) => {
        #[allow(non_snake_case)]
        #[derive(Clone, Copy)]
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

/// The leading fields of `SDL_Surface`.
#[repr(C)]
pub struct Surface {
    pub flags: u32,
    pub format: *mut c_void,
    pub w: c_int,
    pub h: c_int,
    pub pitch: c_int,
    pub pixels: *mut c_void,
}

/// `SDL_Color`, passed by value.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Color(pub [u8; 4]);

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
    SDL_StartTextInput();
    SDL_StopTextInput();
    SDL_RWFromConstMem(*const c_void, c_int) -> *mut c_void;
    SDL_ConvertSurfaceFormat(*mut Surface, u32, u32) -> *mut Surface;
    SDL_FreeSurface(*mut Surface);
);

api!(Ttf, "libSDL2_ttf-2.0.so.0",
    TTF_Init() -> c_int;
    TTF_OpenFont(*const c_char, c_int) -> *mut c_void;
    TTF_OpenFontRW(*mut c_void, c_int, c_int) -> *mut c_void;
    TTF_CloseFont(*mut c_void);
    TTF_SizeUTF8(*mut c_void, *const c_char, *mut c_int, *mut c_int) -> c_int;
    TTF_FontAscent(*mut c_void) -> c_int;
    TTF_RenderUTF8_Blended(*mut c_void, *const c_char, Color) -> *mut Surface;
);

api!(Gl, "libGLESv2.so.2",
    glClearColor(f32, f32, f32, f32);
    glClear(u32);
    glGetIntegerv(u32, *mut c_int);
    glGetString(u32) -> *const c_char;
    glCreateShader(u32) -> u32;
    glShaderSource(u32, c_int, *const *const c_char, *const c_int);
    glCompileShader(u32);
    glGetShaderiv(u32, u32, *mut c_int);
    glGetShaderInfoLog(u32, c_int, *mut c_int, *mut c_char);
    glCreateProgram() -> u32;
    glAttachShader(u32, u32);
    glBindAttribLocation(u32, u32, *const c_char);
    glLinkProgram(u32);
    glGetProgramiv(u32, u32, *mut c_int);
    glGetProgramInfoLog(u32, c_int, *mut c_int, *mut c_char);
    glUseProgram(u32);
    glGetUniformLocation(u32, *const c_char) -> c_int;
    glUniform1f(c_int, f32);
    glUniform1fv(c_int, c_int, *const f32);
    glUniform2f(c_int, f32, f32);
    glUniform3f(c_int, f32, f32, f32);
    glUniform4f(c_int, f32, f32, f32, f32);
    glVertexAttribPointer(u32, c_int, u32, u8, c_int, *const c_void);
    glEnableVertexAttribArray(u32);
    glDisableVertexAttribArray(u32);
    glDrawArrays(u32, c_int, c_int);
    glGenTextures(c_int, *mut u32);
    glBindTexture(u32, u32);
    glTexParameteri(u32, u32, c_int);
    glTexImage2D(u32, c_int, c_int, c_int, c_int, c_int, u32, u32, *const c_void);
    glDeleteTextures(c_int, *const u32);
    glEnable(u32);
    glBlendFuncSeparate(u32, u32, u32, u32);
    glReadPixels(c_int, c_int, c_int, c_int, u32, u32, *mut c_void);
    glActiveTexture(u32);
    glUniform1i(c_int, c_int);
    glViewport(c_int, c_int, c_int, c_int);
    glGenFramebuffers(c_int, *mut u32);
    glBindFramebuffer(u32, u32);
    glFramebufferTexture2D(u32, u32, u32, u32, c_int);
    glCheckFramebufferStatus(u32) -> u32;
    glDeleteFramebuffers(c_int, *const u32);
);

/// The webOS SDL's `SDL_webOSCursorVisibility(visible)`: shows or hides the Magic Remote's
/// cursor. `None` on an SDL without it (a desktop), where there is no such cursor.
pub fn webos_cursor() -> Option<unsafe extern "C" fn(c_int) -> c_int> {
    // SAFETY: the signature is the webOS SDL's (SDL_bool in, SDL_bool out); the library is already
    // loaded by `Sdl::load`, and leaked so the pointer stays valid.
    unsafe {
        let library = Box::leak(Box::new(libloading::Library::new("libSDL2-2.0.so.0").ok()?));
        Some(*library.get(b"SDL_webOSCursorVisibility").ok()?)
    }
}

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
