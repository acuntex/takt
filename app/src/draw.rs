//! Textured quads, the only thing the screen is made of.

use std::ffi::{c_char, c_int, c_void, CStr};

use crate::ffi::Gl;
use crate::pixels::{self, Rgba};

pub const WIDTH: u32 = 1920;
pub const HEIGHT: u32 = 1080;

const GL_TRIANGLE_STRIP: u32 = 5;
const GL_ONE: u32 = 1;
const GL_SRC_ALPHA: u32 = 0x0302;
const GL_ONE_MINUS_SRC_ALPHA: u32 = 0x0303;
const GL_BLEND: u32 = 0x0BE2;
const GL_TEXTURE_2D: u32 = 0x0DE1;
const GL_UNSIGNED_BYTE: u32 = 0x1401;
const GL_FLOAT: u32 = 0x1406;
const GL_RGBA: u32 = 0x1908;
const GL_LINEAR: c_int = 0x2601;
const GL_TEXTURE_MAG_FILTER: u32 = 0x2800;
const GL_TEXTURE_MIN_FILTER: u32 = 0x2801;
const GL_TEXTURE_WRAP_S: u32 = 0x2802;
const GL_TEXTURE_WRAP_T: u32 = 0x2803;
const GL_COLOR_BUFFER_BIT: u32 = 0x4000;
const GL_CLAMP_TO_EDGE: c_int = 0x812F;
const GL_FRAGMENT_SHADER: u32 = 0x8B30;
const GL_VERTEX_SHADER: u32 = 0x8B31;
const GL_COMPILE_STATUS: u32 = 0x8B81;
const GL_LINK_STATUS: u32 = 0x8B82;

const VERTEX: &CStr = c"attribute vec2 position; attribute vec2 uv; varying vec2 v;
void main() { v = uv; gl_Position = vec4(position, 0.0, 1.0); }";
const FRAGMENT: &CStr = c"precision mediump float; varying vec2 v;
uniform sampler2D image; uniform vec4 tint;
void main() { gl_FragColor = texture2D(image, v) * tint; }";

/// A rectangle in screen pixels, from the top left.
#[derive(Debug, Clone, Copy)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Four corners of a triangle strip: clip position, then texture coordinate.
pub fn vertices(r: Rect) -> [f32; 16] {
    let x = |px: f32| px / (WIDTH as f32 / 2.0) - 1.0;
    let y = |px: f32| 1.0 - px / (HEIGHT as f32 / 2.0);
    let (x0, x1, y0, y1) = (x(r.x), x(r.x + r.w), y(r.y), y(r.y + r.h));
    #[rustfmt::skip]
    let corners = [
        x0, y0, 0.0, 0.0,   x1, y0, 1.0, 0.0,
        x0, y1, 0.0, 1.0,   x1, y1, 1.0, 1.0,
    ];
    corners
}

/// A texture on the GPU, deleted when dropped. It must not outlive the GL context.
pub struct Texture {
    id: u32,
    pub width: u32,
    pub height: u32,
    delete: unsafe extern "C" fn(c_int, *const u32),
}

impl Drop for Texture {
    fn drop(&mut self) {
        // SAFETY: the id came from glGenTextures on this thread.
        unsafe { (self.delete)(1, &self.id) }
    }
}

/// A transform for what is drawn while it is set: scale about the centre of the screen, then a
/// move, and an opacity. The idle look uses it for the cover and text block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Block {
    pub scale: f32,
    pub dx: f32,
    pub dy: f32,
    pub alpha: f32,
}

impl Block {
    pub fn apply(self, r: Rect) -> Rect {
        let (cx, cy) = (WIDTH as f32 / 2.0, HEIGHT as f32 / 2.0);
        Rect {
            x: cx + (r.x - cx) * self.scale + self.dx,
            y: cy + (r.y - cy) * self.scale + self.dy,
            w: r.w * self.scale,
            h: r.h * self.scale,
        }
    }
}

pub struct Renderer {
    gl: Gl,
    tint: c_int,
    white: Texture,
    block: std::cell::Cell<Option<Block>>,
}

impl Renderer {
    /// Needs a current GL context; it and every texture stay on this thread.
    pub fn new(gl: Gl) -> Result<Self, String> {
        // SAFETY: the caller made a context current; all pointers are live for their call.
        let tint = unsafe {
            let program = (gl.glCreateProgram)();
            (gl.glAttachShader)(program, shader(&gl, GL_VERTEX_SHADER, VERTEX)?);
            (gl.glAttachShader)(program, shader(&gl, GL_FRAGMENT_SHADER, FRAGMENT)?);
            (gl.glBindAttribLocation)(program, 0, c"position".as_ptr());
            (gl.glBindAttribLocation)(program, 1, c"uv".as_ptr());
            (gl.glLinkProgram)(program);
            let mut linked = 0;
            (gl.glGetProgramiv)(program, GL_LINK_STATUS, &mut linked);
            if linked == 0 {
                let mut log = [0 as c_char; 512];
                (gl.glGetProgramInfoLog)(program, 512, std::ptr::null_mut(), log.as_mut_ptr());
                let log = CStr::from_ptr(log.as_ptr()).to_string_lossy();
                return Err(format!("shader link: {log}"));
            }
            (gl.glUseProgram)(program);
            (gl.glEnableVertexAttribArray)(0);
            (gl.glEnableVertexAttribArray)(1);
            (gl.glEnable)(GL_BLEND);
            // The frame stays opaque: a compositor would show through a translucent one.
            (gl.glBlendFuncSeparate)(
                GL_SRC_ALPHA,
                GL_ONE_MINUS_SRC_ALPHA,
                GL_ONE,
                GL_ONE_MINUS_SRC_ALPHA,
            );
            (gl.glGetUniformLocation)(program, c"tint".as_ptr())
        };
        let white = upload(
            &gl,
            &Rgba {
                width: 1,
                height: 1,
                data: vec![255; 4],
            },
        );
        Ok(Self {
            gl,
            tint,
            white,
            block: std::cell::Cell::new(None),
        })
    }

    pub fn upload(&self, image: &Rgba) -> Texture {
        upload(&self.gl, image)
    }

    pub fn clear(&self, [r, g, b]: [u8; 3]) {
        let channel = |value: u8| f32::from(value) / 255.0;
        // SAFETY: plain GL state calls on the context's thread.
        unsafe {
            (self.gl.glClearColor)(channel(r), channel(g), channel(b), 1.0);
            (self.gl.glClear)(GL_COLOR_BUFFER_BIT);
        }
    }

    /// Draws the texture into `rect`, multiplied by `tint` (RGBA, 0 to 1).
    pub fn draw(&self, texture: &Texture, rect: Rect, [r, g, b, a]: [f32; 4]) {
        let (rect, a) = match self.block.get() {
            Some(block) => (block.apply(rect), a * block.alpha),
            None => (rect, a),
        };
        let corners = vertices(rect);
        let stride = 4 * std::mem::size_of::<f32>() as c_int;
        // SAFETY: `corners` lives until glDrawArrays has read it.
        unsafe {
            (self.gl.glBindTexture)(GL_TEXTURE_2D, texture.id);
            (self.gl.glUniform4f)(self.tint, r, g, b, a);
            let position: *const c_void = corners.as_ptr().cast();
            let uv: *const c_void = corners[2..].as_ptr().cast();
            (self.gl.glVertexAttribPointer)(0, 2, GL_FLOAT, 0, stride, position);
            (self.gl.glVertexAttribPointer)(1, 2, GL_FLOAT, 0, stride, uv);
            (self.gl.glDrawArrays)(GL_TRIANGLE_STRIP, 0, 4);
        }
    }

    /// Transforms everything drawn from now on, until `None`.
    pub fn set_block(&self, block: Option<Block>) {
        self.block.set(block);
    }

    pub fn fill(&self, rect: Rect, color: [f32; 4]) {
        self.draw(&self.white, rect, color);
    }

    /// Reads back the frame drawn so far; call it before the swap.
    pub fn read_frame(&self) -> Rgba {
        let mut frame = Rgba {
            width: WIDTH,
            height: HEIGHT,
            data: vec![0; (WIDTH * HEIGHT * 4) as usize],
        };
        // SAFETY: the buffer holds exactly the requested RGBA pixels.
        unsafe {
            (self.gl.glReadPixels)(
                0,
                0,
                WIDTH as c_int,
                HEIGHT as c_int,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                frame.data.as_mut_ptr().cast(),
            );
        }
        pixels::flip(&mut frame);
        frame
    }
}

fn upload(gl: &Gl, image: &Rgba) -> Texture {
    assert_eq!(
        image.data.len(),
        image.width as usize * image.height as usize * 4
    );
    let mut id = 0;
    // SAFETY: the assert above guarantees GL reads inside `image.data`.
    unsafe {
        (gl.glGenTextures)(1, &mut id);
        (gl.glBindTexture)(GL_TEXTURE_2D, id);
        // Sizes are not powers of two: ES 2 then needs clamping and no mipmaps.
        for (name, value) in [
            (GL_TEXTURE_MIN_FILTER, GL_LINEAR),
            (GL_TEXTURE_MAG_FILTER, GL_LINEAR),
            (GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE),
            (GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE),
        ] {
            (gl.glTexParameteri)(GL_TEXTURE_2D, name, value);
        }
        (gl.glTexImage2D)(
            GL_TEXTURE_2D,
            0,
            GL_RGBA as c_int,
            image.width as c_int,
            image.height as c_int,
            0,
            GL_RGBA,
            GL_UNSIGNED_BYTE,
            image.data.as_ptr().cast(),
        );
    }
    Texture {
        id,
        width: image.width,
        height: image.height,
        delete: gl.glDeleteTextures,
    }
}

/// # Safety
/// Needs a current GL context.
unsafe fn shader(gl: &Gl, kind: u32, source: &CStr) -> Result<u32, String> {
    let shader = (gl.glCreateShader)(kind);
    let source = source.as_ptr();
    (gl.glShaderSource)(shader, 1, &source, std::ptr::null());
    (gl.glCompileShader)(shader);
    let mut compiled = 0;
    (gl.glGetShaderiv)(shader, GL_COMPILE_STATUS, &mut compiled);
    if compiled == 0 {
        let mut log = [0 as c_char; 512];
        (gl.glGetShaderInfoLog)(shader, 512, std::ptr::null_mut(), log.as_mut_ptr());
        let log = CStr::from_ptr(log.as_ptr()).to_string_lossy();
        return Err(format!("shader compile: {log}"));
    }
    Ok(shader)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_scales_about_the_centre_moves_and_fades() {
        let block = Block {
            scale: 0.5,
            dx: 100.0,
            dy: -50.0,
            alpha: 0.4,
        };
        // A 200 x 100 rectangle centred on the screen keeps its centre, plus the offset.
        let r = Rect {
            x: 860.0,
            y: 490.0,
            w: 200.0,
            h: 100.0,
        };
        let out = block.apply(r);
        assert_eq!((out.w, out.h), (100.0, 50.0));
        assert_eq!((out.x + out.w / 2.0, out.y + out.h / 2.0), (1060.0, 490.0));
        // A point at the left edge moves toward the centre by half.
        let edge = block.apply(Rect {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 100.0,
        });
        assert_eq!((edge.x, edge.y), (480.0 + 100.0, 270.0 - 50.0));
    }

    #[test]
    fn the_full_screen_maps_to_clip_space() {
        let full = Rect {
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1080.0,
        };
        #[rustfmt::skip]
        let expected = [
            -1.0, 1.0, 0.0, 0.0,    1.0, 1.0, 1.0, 0.0,
            -1.0, -1.0, 0.0, 1.0,   1.0, -1.0, 1.0, 1.0,
        ];
        assert_eq!(vertices(full), expected);
    }

    #[test]
    fn a_rect_maps_from_pixels() {
        let quarter = Rect {
            x: 960.0,
            y: 540.0,
            w: 480.0,
            h: 270.0,
        };
        let v = vertices(quarter);
        assert_eq!((v[0], v[1], v[12], v[13]), (0.0, 0.0, 0.5, -0.5));
    }
}
