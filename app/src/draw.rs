//! Textured quads and batches of flat shapes, what the screen is made of.

use std::ffi::{c_char, c_int, c_void, CStr};

use crate::batch::{Batch, Circle, Ink, Vertex};
use crate::ffi::Gl;
use crate::pixels::{self, Rgba};

pub const WIDTH: u32 = 1920;
pub const HEIGHT: u32 = 1080;

const GL_TRIANGLES: u32 = 4;
const GL_TRIANGLE_STRIP: u32 = 5;
const GL_ZERO: u32 = 0;
const GL_ONE: u32 = 1;
const GL_DST_COLOR: u32 = 0x0306;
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
/// The share of the new colour at this pixel, by the track change's circle (`batch::Circle`): the
/// head of every program that takes a scene colour, so that all of them cut at the same pixel.
/// `circle` is its centre in screen pixels from the top left and its radius; radius 0 is no
/// circle. The distance runs to two thousand pixels, which a half float cannot hold squared (it
/// stops at 256), so its maths is `highp` by name: a driver may compile `highp` without announcing
/// it by `GL_FRAGMENT_PRECISION_HIGH`, and the default of the rest then stays `mediump`.
macro_rules! circle_glsl {
    () => {
        "#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
uniform highp vec3 circle;
float inside() {
  highp vec2 p = vec2(gl_FragCoord.x, 1080.0 - gl_FragCoord.y);
  highp float d = length(p - circle.xy);
  return clamp(circle.z + 0.5 - d, 0.0, 1.0) * clamp(2.0 * circle.z, 0.0, 1.0);
}
"
    };
}

/// A shader's text with the nul its C string needs, checked when the program is compiled.
const fn shader_text(text: &'static str) -> &'static CStr {
    match CStr::from_bytes_with_nul(text.as_bytes()) {
        Ok(text) => text,
        Err(_) => panic!("a shader's text holds a nul or lacks its last one"),
    }
}

/// A picture times its ink: `tint` outside the circle, `tint_new` inside it.
const FRAGMENT: &CStr = shader_text(concat!(
    circle_glsl!(),
    "varying vec2 v;
uniform sampler2D image; uniform vec4 tint; uniform vec4 tint_new;
void main() { gl_FragColor = texture2D(image, v) * mix(tint, tint_new, inside()); }\0"
));

/// A picture turned about a point: like `FRAGMENT`, with the rectangle's own edge faded over a
/// pixel in the picture's local coordinates (`v` runs past 0 and 1 in the quad's padding), so a
/// turned edge is not jagged. Only the alpha takes the coverage: the blend multiplies the colour
/// by it already. `half` is half the rectangle's size in pixels. Its ink as in `FRAGMENT`.
const TILT: &CStr = shader_text(concat!(
    circle_glsl!(),
    "varying vec2 v;
uniform sampler2D image; uniform vec4 tint; uniform vec4 tint_new; uniform vec2 extent;
void main() {
  vec2 q = abs((v - 0.5) * 2.0 * extent) - extent;
  float covered = clamp(0.5 - max(q.x, q.y), 0.0, 1.0);
  vec4 c = texture2D(image, clamp(v, 0.0, 1.0)) * mix(tint, tint_new, inside());
  gl_FragColor = vec4(c.rgb, c.a * covered);
}\0"
));

/// Flat shapes of a `Batch` (see `batch`), in screen pixels and handed their own coordinates.
const SHAPE_VERTEX: &CStr = c"attribute vec2 pos; attribute vec2 local; attribute vec3 shape;
attribute vec4 ink_old; attribute vec4 ink_new;
varying vec2 l; varying vec3 s; varying vec4 c_old; varying vec4 c_new;
void main() {
  l = local; s = shape; c_old = ink_old; c_new = ink_new;
  gl_Position = vec4(pos.x / 960.0 - 1.0, 1.0 - pos.y / 540.0, 0.0, 1.0);
}";
/// The distance from the pixel to the outline of its shape's rounded box (half size `s.xy`,
/// corner radius `s.z`), in screen pixels, covers it from full half a pixel inside to nothing
/// half a pixel outside. Only the alpha takes the coverage; the veil darkens the colour (`keep` is
/// what it leaves). A shape thinner than a pixel covers only that share of it (`thin`), so a shape that
/// shrinks to nothing fades with it. The colour is the old one outside the circle, the new one
/// inside (`circle_glsl`, which also sets the precision: `l` runs to a thousand pixels).
const SHAPE: &CStr = shader_text(concat!(
    circle_glsl!(),
    "varying vec2 l; varying vec3 s; varying vec4 c_old; varying vec4 c_new; uniform float keep;
void main() {
  vec2 q = abs(l) - (s.xy - s.z);
  float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - s.z;
  float thin = clamp(2.0 * min(s.x, s.y), 0.0, 1.0);
  vec4 c = mix(c_old, c_new, inside());
  gl_FragColor = vec4(c.rgb * keep, c.a * thin * clamp(0.5 - d, 0.0, 1.0));
}\0"
));

/// A rectangle in screen pixels, from the top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// A colour at `alpha`, as the shaders take it.
pub fn tint([r, g, b]: [u8; 3], alpha: f32) -> [f32; 4] {
    [
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        alpha,
    ]
}

impl Rect {
    /// Whether the point is on it: the left and top edges are in, the right and bottom ones out.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    /// The same centre, both sides times `s`.
    pub fn scaled(&self, s: f32) -> Rect {
        Rect {
            x: self.x - self.w * (s - 1.0) / 2.0,
            y: self.y - self.h * (s - 1.0) / 2.0,
            w: self.w * s,
            h: self.h * s,
        }
    }
}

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

pub struct Renderer {
    gl: Gl,
    /// A black veil over everything drawn from now on, 0 to 1, applied inside each draw instead
    /// of as a last black fill: no layer rounds the frame to 8 bits one more time.
    veil: std::cell::Cell<f32>,
    program: u32,
    tint: Tint,
    /// The track change's circle over everything drawn from now on (see `batch::Circle`).
    circle: std::cell::Cell<Circle>,
    tilt: TiltProgram,
    shape: ShapeProgram,
    /// The layers left out by the start-up switch, read once at start.
    layers: crate::layers::Layers,
    white: Texture,
}

impl Renderer {
    /// Needs a current GL context; it and every texture stay on this thread.
    pub fn new(gl: Gl) -> Result<Self, String> {
        // SAFETY: the caller made a context current; all pointers are live for their call.
        let (program, tint, tilt, shape) = unsafe {
            let tilt_program = link(&gl, TILT)?;
            let tilt = TiltProgram {
                id: tilt_program,
                tint: Tint::of(&gl, tilt_program),
                half: (gl.glGetUniformLocation)(tilt_program, c"extent".as_ptr()),
            };
            let shape_program = link_with(&gl, SHAPE_VERTEX, SHAPE, &SHAPE_ATTRIBUTES)?;
            let shape = ShapeProgram {
                id: shape_program,
                keep: (gl.glGetUniformLocation)(shape_program, c"keep".as_ptr()),
                circle: (gl.glGetUniformLocation)(shape_program, c"circle".as_ptr()),
            };
            let program = link(&gl, FRAGMENT)?;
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
            (program, Tint::of(&gl, program), tilt, shape)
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
            veil: std::cell::Cell::new(0.0),
            program,
            tint,
            circle: std::cell::Cell::new(Circle::default()),
            tilt,
            shape,
            layers: crate::layers::Layers::read(),
            white,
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

    /// Darkens everything drawn from now on by `veil` (0 to 1), until it is set back to 0.
    pub fn set_veil(&self, veil: f32) {
        self.veil.set(veil.clamp(0.0, 1.0));
    }

    /// Cuts every ink drawn from now on by `circle` (see `batch::Circle`); `Circle::default()` is
    /// none, and each ink shows its old colour.
    pub fn set_circle(&self, circle: Circle) {
        self.circle.set(circle);
    }

    /// Draws the texture into `rect`, multiplied by `tint` (RGBA, 0 to 1; old and new about the
    /// circle).
    pub fn draw(&self, texture: &Texture, rect: Rect, tint: impl Into<Ink>) {
        let tint = tint.into();
        let ink = tint.scaled(1.0 - self.veil.get(), 1.0);
        let corners = vertices(rect);
        let stride = 4 * std::mem::size_of::<f32>() as c_int;
        // SAFETY: `corners` lives until glDrawArrays has read it.
        unsafe {
            (self.gl.glBindTexture)(GL_TEXTURE_2D, texture.id);
            self.tint.set(&self.gl, ink, self.circle.get());
            let position: *const c_void = corners.as_ptr().cast();
            let uv: *const c_void = corners[2..].as_ptr().cast();
            (self.gl.glVertexAttribPointer)(0, 2, GL_FLOAT, 0, stride, position);
            (self.gl.glVertexAttribPointer)(1, 2, GL_FLOAT, 0, stride, uv);
            (self.gl.glDrawArrays)(GL_TRIANGLE_STRIP, 0, 4);
        }
    }

    /// Like `draw`, with the picture turned clockwise by `degrees` about `pivot` (screen pixels).
    pub fn draw_tilted(
        &self,
        texture: &Texture,
        rect: Rect,
        (pivot, degrees): ((f32, f32), f32),
        tint: impl Into<Ink>,
    ) {
        let ink = tint.into().scaled(1.0 - self.veil.get(), 1.0);
        let quad = crate::tilt::quad(rect, pivot, degrees, crate::tilt::PAD);
        let mut corners = [0.0_f32; 16];
        for (i, [x, y, u, v]) in quad.into_iter().enumerate() {
            corners[i * 4] = x / (WIDTH as f32 / 2.0) - 1.0;
            corners[i * 4 + 1] = 1.0 - y / (HEIGHT as f32 / 2.0);
            corners[i * 4 + 2] = u;
            corners[i * 4 + 3] = v;
        }
        let stride = 4 * std::mem::size_of::<f32>() as c_int;
        // SAFETY: `corners` lives until glDrawArrays has read it; the other program is put back.
        unsafe {
            (self.gl.glUseProgram)(self.tilt.id);
            (self.gl.glBindTexture)(GL_TEXTURE_2D, texture.id);
            self.tilt.tint.set(&self.gl, ink, self.circle.get());
            (self.gl.glUniform2f)(self.tilt.half, rect.w / 2.0, rect.h / 2.0);
            let position: *const c_void = corners.as_ptr().cast();
            let uv: *const c_void = corners[2..].as_ptr().cast();
            (self.gl.glVertexAttribPointer)(0, 2, GL_FLOAT, 0, stride, position);
            (self.gl.glVertexAttribPointer)(1, 2, GL_FLOAT, 0, stride, uv);
            (self.gl.glDrawArrays)(GL_TRIANGLE_STRIP, 0, 4);
            (self.gl.glUseProgram)(self.program);
        }
    }

    /// Draws `batch` so that it brightens what lies below: a pixel becomes `1 + alpha` times what
    /// is there, the alpha carrying the shape's edge, so a flat band lifts the picture under it
    /// without washing it out. The ink's colour must be white; the veil does not darken it. The
    /// usual blending is put back.
    pub fn brighten(&self, batch: &Batch) {
        let veil = self.veil.replace(0.0);
        // SAFETY: plain state calls on the current context.
        unsafe { (self.gl.glBlendFuncSeparate)(GL_DST_COLOR, GL_SRC_ALPHA, GL_ZERO, GL_ONE) };
        self.batch(batch);
        // SAFETY: as above; the blending set at the start.
        unsafe {
            (self.gl.glBlendFuncSeparate)(
                GL_SRC_ALPHA,
                GL_ONE_MINUS_SRC_ALPHA,
                GL_ONE,
                GL_ONE_MINUS_SRC_ALPHA,
            )
        };
        self.veil.set(veil);
    }

    /// Draws every shape of `batch` in one call, back to front, over what is drawn so far; the veil
    /// applies as to `draw`.
    pub fn batch(&self, batch: &Batch) {
        let vertices = batch.vertices();
        if vertices.is_empty() {
            return;
        }
        let stride = std::mem::size_of::<Vertex>() as c_int;
        let field = |offset: usize| -> *const c_void {
            vertices.as_ptr().cast::<u8>().wrapping_add(offset).cast()
        };
        // SAFETY: `vertices` lives until glDrawArrays has read it, the offsets are its fields';
        // the extra attributes are switched off and the other program is put back.
        unsafe {
            (self.gl.glUseProgram)(self.shape.id);
            (self.gl.glUniform1f)(self.shape.keep, 1.0 - self.veil.get());
            let circle = self.circle.get();
            (self.gl.glUniform3f)(
                self.shape.circle,
                circle.centre.0,
                circle.centre.1,
                circle.radius,
            );
            for attribute in SHAPE_ONLY {
                (self.gl.glEnableVertexAttribArray)(attribute);
            }
            (self.gl.glVertexAttribPointer)(
                0,
                2,
                GL_FLOAT,
                0,
                stride,
                field(std::mem::offset_of!(Vertex, pos)),
            );
            (self.gl.glVertexAttribPointer)(
                1,
                2,
                GL_FLOAT,
                0,
                stride,
                field(std::mem::offset_of!(Vertex, local)),
            );
            (self.gl.glVertexAttribPointer)(
                2,
                3,
                GL_FLOAT,
                0,
                stride,
                field(std::mem::offset_of!(Vertex, shape)),
            );
            (self.gl.glVertexAttribPointer)(
                3,
                4,
                GL_UNSIGNED_BYTE,
                1,
                stride,
                field(std::mem::offset_of!(Vertex, old)),
            );
            (self.gl.glVertexAttribPointer)(
                4,
                4,
                GL_UNSIGNED_BYTE,
                1,
                stride,
                field(std::mem::offset_of!(Vertex, new)),
            );
            (self.gl.glDrawArrays)(GL_TRIANGLES, 0, vertices.len() as c_int);
            for attribute in SHAPE_ONLY {
                (self.gl.glDisableVertexAttribArray)(attribute);
            }
            (self.gl.glUseProgram)(self.program);
        }
    }

    /// Whether the layer is drawn (see `layers`).
    pub fn layer(&self, layer: crate::layers::Layer) -> bool {
        self.layers.on(layer)
    }

    /// The 1 x 1 white picture.
    pub fn white(&self) -> &Texture {
        &self.white
    }

    pub fn fill(&self, rect: Rect, color: impl Into<Ink>) {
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

struct TiltProgram {
    id: u32,
    tint: Tint,
    half: c_int,
}

struct ShapeProgram {
    id: u32,
    keep: c_int,
    circle: c_int,
}

/// Where a textured program takes its ink and the circle.
struct Tint {
    old: c_int,
    new: c_int,
    circle: c_int,
}

impl Tint {
    /// # Safety
    /// Needs a current GL context; `program` is linked from a shader with `circle_glsl`.
    unsafe fn of(gl: &Gl, program: u32) -> Self {
        Self {
            old: (gl.glGetUniformLocation)(program, c"tint".as_ptr()),
            new: (gl.glGetUniformLocation)(program, c"tint_new".as_ptr()),
            circle: (gl.glGetUniformLocation)(program, c"circle".as_ptr()),
        }
    }

    /// Sends `ink` and `circle` to the program in use.
    ///
    /// # Safety
    /// Needs a current GL context with this tint's program in use.
    unsafe fn set(&self, gl: &Gl, ink: Ink, circle: Circle) {
        let [r, g, b, a] = ink.old;
        (gl.glUniform4f)(self.old, r, g, b, a);
        let [r, g, b, a] = ink.new;
        (gl.glUniform4f)(self.new, r, g, b, a);
        (gl.glUniform3f)(self.circle, circle.centre.0, circle.centre.1, circle.radius);
    }
}

/// The attributes of the textured programs, at locations 0 and 1, which stay switched on.
const ATTRIBUTES: [&CStr; 2] = [c"position", c"uv"];
/// The shapes' attributes: 0 and 1 as above, the others (`SHAPE_ONLY`) only switched on while a
/// batch is drawn.
const SHAPE_ATTRIBUTES: [&CStr; 5] = [c"pos", c"local", c"shape", c"ink_old", c"ink_new"];
const SHAPE_ONLY: [u32; 3] = [2, 3, 4];

/// Links the shared vertex shader with `fragment`.
///
/// # Safety
/// Needs a current GL context.
unsafe fn link(gl: &Gl, fragment: &CStr) -> Result<u32, String> {
    link_with(gl, VERTEX, fragment, &ATTRIBUTES)
}

/// Links the two shaders, the attributes at their places in `attributes`.
///
/// # Safety
/// Needs a current GL context.
unsafe fn link_with(
    gl: &Gl,
    vertex: &CStr,
    fragment: &CStr,
    attributes: &[&CStr],
) -> Result<u32, String> {
    let program = (gl.glCreateProgram)();
    (gl.glAttachShader)(program, shader(gl, GL_VERTEX_SHADER, vertex)?);
    (gl.glAttachShader)(program, shader(gl, GL_FRAGMENT_SHADER, fragment)?);
    for (location, name) in attributes.iter().enumerate() {
        (gl.glBindAttribLocation)(program, location as u32, name.as_ptr());
    }
    (gl.glLinkProgram)(program);
    let mut linked = 0;
    (gl.glGetProgramiv)(program, GL_LINK_STATUS, &mut linked);
    if linked == 0 {
        let mut log = [0 as c_char; 512];
        (gl.glGetProgramInfoLog)(program, 512, std::ptr::null_mut(), log.as_mut_ptr());
        let log = CStr::from_ptr(log.as_ptr()).to_string_lossy();
        return Err(format!("shader link: {log}"));
    }
    Ok(program)
}

fn upload(gl: &Gl, image: &Rgba) -> Texture {
    assert_eq!(
        image.data.len(),
        image.width as usize * image.height as usize * 4
    );
    // Sizes are not powers of two: ES 2 then needs clamping and no mipmaps.
    let mut id = 0;
    // SAFETY: the image holds `width * height * 4` bytes (asserted) that live through the call.
    unsafe {
        (gl.glGenTextures)(1, &mut id);
        (gl.glBindTexture)(GL_TEXTURE_2D, id);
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
    fn a_rect_holds_its_left_and_top_edge_only() {
        let r = Rect {
            x: 10.0,
            y: 20.0,
            w: 30.0,
            h: 40.0,
        };
        assert!(r.contains(10.0, 20.0), "left and top are in");
        assert!(r.contains(39.9, 59.9));
        assert!(!r.contains(40.0, 30.0), "the right edge is out");
        assert!(!r.contains(20.0, 60.0), "the bottom edge is out");
        assert!(!r.contains(9.9, 30.0));
        assert!(!r.contains(20.0, 19.9));
    }

    #[test]
    fn scaling_keeps_the_centre() {
        let r = Rect {
            x: 10.0,
            y: 20.0,
            w: 40.0,
            h: 80.0,
        };
        let out = r.scaled(1.5);
        assert_eq!((out.x, out.y, out.w, out.h), (0.0, 0.0, 60.0, 120.0));
        let out = r.scaled(0.5);
        assert_eq!((out.x, out.y, out.w, out.h), (20.0, 40.0, 20.0, 40.0));
    }

    #[test]
    fn a_tint_is_the_colour_from_0_to_1_with_the_alpha() {
        assert_eq!(tint([255, 0, 51], 0.25), [1.0, 0.0, 0.2, 0.25]);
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
