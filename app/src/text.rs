//! One line of text to pixels, with SDL2_ttf.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_void, CStr, CString};
use std::path::Path;

use crate::ffi::{Color, Sdl, Ttf};
use crate::pixels::{self, Rgba};

/// The display face travels inside the binary (SIL OFL 1.1, `assets/OFL.txt`).
const ANTON: &[u8] = include_bytes!("../assets/anton.ttf");
/// The TV's own face, then what a host has.
pub const SANS: [&str; 2] = [
    "/usr/share/fonts/LG_Display-Regular.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
];
/// Bytes in R, G, B, A order on a little-endian machine.
const SDL_PIXELFORMAT_ABGR8888: u32 = 0x1676_2004;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    Display,
    Sans,
}

/// SDL2_ttf shares one FreeType library; the scene worker and the drawing loop each have their
/// own `Fonts` and take turns with it.
static TTF_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub struct Fonts {
    sdl: Sdl,
    ttf: Ttf,
    sans: CString,
    /// Opened fonts by face and size: fitting a title measures it many times.
    open: RefCell<HashMap<(Face, i32), *mut c_void>>,
}

impl Fonts {
    pub fn open(sdl: Sdl, ttf: Ttf) -> Result<Self, String> {
        let sans = CString::new(sans_path(&SANS)?).map_err(|e| e.to_string())?;
        let _turn = TTF_LOCK.lock();
        // SAFETY: TTF_Init takes no arguments and may be called once SDL is loaded.
        if unsafe { (ttf.TTF_Init)() } != 0 {
            return Err("TTF_Init failed".into());
        }
        Ok(Self {
            sdl,
            ttf,
            sans,
            open: RefCell::default(),
        })
    }

    /// Rasterises one line in white, the letter shape in the alpha, to be tinted when it is drawn;
    /// `None` when there is nothing to draw.
    pub fn line(&self, face: Face, size: i32, text: &str) -> Result<Option<Rgba>, String> {
        let _turn = TTF_LOCK.lock();
        self.line_locked(face, size, text)
    }

    fn line_locked(&self, face: Face, size: i32, text: &str) -> Result<Option<Rgba>, String> {
        let Some(text) = clean(text) else {
            return Ok(None);
        };
        // SAFETY: every pointer is checked before use and freed exactly once; the surface is
        // read within `pitch * h` bytes.
        unsafe {
            let font = self.font(face, size)?;
            let rendered = (self.ttf.TTF_RenderUTF8_Blended)(font, text.as_ptr(), Color([255; 4]));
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

    /// Like [`Fonts::line`] with `track` extra pixels after every character (letter spacing).
    /// Each character is set alone, so kerning pairs are not applied.
    pub fn line_tracked(
        &self,
        face: Face,
        size: i32,
        text: &str,
        track: i32,
    ) -> Result<Option<Rgba>, String> {
        let _turn = TTF_LOCK.lock();
        if track == 0 {
            return self.line_locked(face, size, text);
        }
        let mut glyphs = Vec::new();
        let mut x = 0;
        for c in text.chars() {
            let one = c.to_string();
            let advance = self.width_locked(face, size, &one);
            if let Some(image) = self.line_locked(face, size, &one)? {
                glyphs.push((x, image));
            }
            x += advance + track;
        }
        let height = glyphs.iter().map(|(_, g)| g.height).max().unwrap_or(0);
        let width = glyphs
            .iter()
            .map(|(x, g)| *x as u32 + g.width)
            .max()
            .unwrap_or(0);
        if width == 0 || height == 0 {
            return Ok(None);
        }
        let mut data = vec![0u8; (width * height * 4) as usize];
        for (x, g) in &glyphs {
            for row in 0..g.height {
                for col in 0..g.width {
                    let from = ((row * g.width + col) * 4) as usize;
                    let to = ((row * width + *x as u32 + col) * 4) as usize;
                    // The stronger of the two pixels wins; glyph boxes only touch at their edges.
                    if g.data[from + 3] > data[to + 3] {
                        data[to..to + 4].copy_from_slice(&g.data[from..from + 4]);
                    }
                }
            }
        }
        Ok(Some(Rgba {
            width,
            height,
            data,
        }))
    }

    /// The width in pixels of `text` set in `face` at `size`; 0 for nothing or on failure.
    pub fn width(&self, face: Face, size: i32, text: &str) -> i32 {
        let _turn = TTF_LOCK.lock();
        self.width_locked(face, size, text)
    }

    /// How far a line's baseline lies below the top of its picture, in pixels; 0 on failure.
    pub fn ascent(&self, face: Face, size: i32) -> i32 {
        let _turn = TTF_LOCK.lock();
        // SAFETY: the font is open for the life of `self`.
        self.font(face, size)
            .map_or(0, |font| unsafe { (self.ttf.TTF_FontAscent)(font) })
    }

    fn width_locked(&self, face: Face, size: i32, text: &str) -> i32 {
        let (Some(text), Ok(font)) = (clean(text), self.font(face, size)) else {
            return 0;
        };
        let (mut w, mut h) = (0, 0);
        // SAFETY: the font is open and both out pointers are valid.
        let status = unsafe { (self.ttf.TTF_SizeUTF8)(font, text.as_ptr(), &mut w, &mut h) };
        if status == 0 {
            w
        } else {
            0
        }
    }

    fn font(&self, face: Face, size: i32) -> Result<*mut c_void, String> {
        if let Some(&font) = self.open.borrow().get(&(face, size)) {
            return Ok(font);
        }
        // SAFETY: the pointers are valid for the call; SDL_RWFromConstMem reads `ANTON`, which
        // lives for the whole program.
        let font = unsafe {
            match face {
                Face::Display => {
                    let memory: *const c_void = ANTON.as_ptr().cast();
                    let source = (self.sdl.SDL_RWFromConstMem)(memory, ANTON.len() as i32);
                    (self.ttf.TTF_OpenFontRW)(source, 1, size)
                }
                Face::Sans => (self.ttf.TTF_OpenFont)(self.sans.as_ptr(), size),
            }
        };
        if font.is_null() {
            return Err(self.error("open font"));
        }
        self.open.borrow_mut().insert((face, size), font);
        Ok(font)
    }

    fn error(&self, what: &str) -> String {
        // SAFETY: SDL_GetError always returns a NUL-terminated string.
        let error = unsafe { CStr::from_ptr((self.sdl.SDL_GetError)()) };
        format!("{what}: {}", error.to_string_lossy())
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        let _turn = TTF_LOCK.lock();
        for (_, font) in self.open.borrow_mut().drain() {
            // SAFETY: each font was opened by `font` and is closed once, here.
            unsafe { (self.ttf.TTF_CloseFont)(font) };
        }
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
