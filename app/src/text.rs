//! One line of text to pixels, with SDL2_ttf.

use std::ffi::{c_void, CStr, CString};
use std::path::Path;

use crate::ffi::{Color, Sdl, Ttf};
use crate::pixels::{self, Rgba};

/// The display face travels inside the binary (SIL OFL 1.1, `web/fonts/OFL.txt`).
const ANTON: &[u8] = include_bytes!("../../web/fonts/anton.ttf");
/// The TV's own face, then what a host has.
pub const SANS: [&str; 2] = [
    "/usr/share/fonts/LG_Display-Regular.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
];
/// Bytes in R, G, B, A order on a little-endian machine.
const SDL_PIXELFORMAT_ABGR8888: u32 = 0x1676_2004;

#[derive(Debug, Clone, Copy)]
pub enum Face {
    Display,
    Sans,
}

pub struct Fonts {
    sdl: Sdl,
    ttf: Ttf,
    sans: CString,
}

impl Fonts {
    pub fn open(sdl: Sdl, ttf: Ttf) -> Result<Self, String> {
        let sans = CString::new(sans_path(&SANS)?).map_err(|e| e.to_string())?;
        // SAFETY: TTF_Init takes no arguments and may be called once SDL is loaded.
        if unsafe { (ttf.TTF_Init)() } != 0 {
            return Err("TTF_Init failed".into());
        }
        Ok(Self { sdl, ttf, sans })
    }

    /// Rasterises one line; `None` when there is nothing to draw.
    pub fn line(
        &self,
        face: Face,
        size: i32,
        text: &str,
        color: [u8; 4],
    ) -> Result<Option<Rgba>, String> {
        let Some(text) = clean(text) else {
            return Ok(None);
        };
        // SAFETY: every pointer is checked before use and freed exactly once; the surface is
        // read within `pitch * h` bytes.
        unsafe {
            let font = match face {
                Face::Display => {
                    let memory: *const c_void = ANTON.as_ptr().cast();
                    let source = (self.sdl.SDL_RWFromConstMem)(memory, ANTON.len() as i32);
                    (self.ttf.TTF_OpenFontRW)(source, 1, size)
                }
                Face::Sans => (self.ttf.TTF_OpenFont)(self.sans.as_ptr(), size),
            };
            if font.is_null() {
                return Err(self.error("open font"));
            }
            let rendered = (self.ttf.TTF_RenderUTF8_Blended)(font, text.as_ptr(), Color(color));
            (self.ttf.TTF_CloseFont)(font);
            if rendered.is_null() {
                return Err(self.error("render text"));
            }
            let surface =
                (self.sdl.SDL_ConvertSurfaceFormat)(rendered, SDL_PIXELFORMAT_ABGR8888, 0);
            (self.sdl.SDL_FreeSurface)(rendered);
            if surface.is_null() {
                return Err(self.error("convert text"));
            }
            let (width, height) = ((*surface).w as usize, (*surface).h as usize);
            let pitch = (*surface).pitch as usize;
            let bytes = std::slice::from_raw_parts((*surface).pixels.cast::<u8>(), pitch * height);
            let image = Rgba {
                width: width as u32,
                height: height as u32,
                data: pixels::unpad(bytes, width, height, pitch),
            };
            (self.sdl.SDL_FreeSurface)(surface);
            Ok(Some(image))
        }
    }

    fn error(&self, what: &str) -> String {
        // SAFETY: SDL_GetError always returns a NUL-terminated string.
        let error = unsafe { CStr::from_ptr((self.sdl.SDL_GetError)()) };
        format!("{what}: {}", error.to_string_lossy())
    }
}

/// Metadata may carry NUL bytes, which a C string cannot.
fn clean(text: &str) -> Option<CString> {
    let text: Vec<u8> = text.bytes().filter(|&byte| byte != 0).collect();
    if text.is_empty() {
        return None;
    }
    CString::new(text).ok()
}

fn sans_path<'a>(candidates: &[&'a str]) -> Result<&'a str, String> {
    candidates
        .iter()
        .copied()
        .find(|path| Path::new(path).exists())
        .ok_or_else(|| format!("no font found at {}", candidates.join(" or ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_to_render_for_empty_text() {
        assert!(clean("").is_none());
        assert!(clean("\0").is_none());
        assert_eq!(clean("a\0b").unwrap().to_bytes(), b"ab");
    }

    #[test]
    fn a_missing_font_names_the_paths() {
        let error = sans_path(&["/takt-no-font.ttf"]).unwrap_err();
        assert!(error.contains("/takt-no-font.ttf"), "{error}");
    }
}
