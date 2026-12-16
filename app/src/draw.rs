//! Textured quads and batches of flat shapes, what the screen is made of.

use std::ffi::{c_char, c_int, c_void, CStr};

use crate::batch::{Batch, Circle, Ink, Vertex};
use crate::ffi::Gl;
use crate::pixels::{self, Rgba};

pub const WIDTH: u32 = 1920;
pub const HEIGHT: u32 = 1080;

const GL_TRIANGLES: u32 = 4;
const GL_TRIANGLE_STRIP: u32 = 5;
const GL_ONE: u32 = 1;
const GL_SRC_ALPHA: u32 = 0x0302;
const GL_ONE_MINUS_SRC_ALPHA: u32 = 0x0303;
const GL_BLEND: u32 = 0x0BE2;
const GL_TEXTURE_2D: u32 = 0x0DE1;
const GL_UNSIGNED_BYTE: u32 = 0x1401;
const GL_FLOAT: u32 = 0x1406;
const GL_RGBA: u32 = 0x1908;
const GL_NEAREST: c_int = 0x2600;
const GL_LINEAR: c_int = 0x2601;
const GL_REPEAT: c_int = 0x2901;
const GL_TEXTURE0: u32 = 0x84C0;
const GL_TEXTURE1: u32 = 0x84C1;
const GL_FRAMEBUFFER: u32 = 0x8D40;
const GL_COLOR_ATTACHMENT0: u32 = 0x8CE0;
const GL_FRAMEBUFFER_COMPLETE: u32 = 0x8CD5;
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
/// The room's vertex shader: the spectrum's weights depend on the row only, and are linear between
/// the bands' rows, so they are worked out at the strips' corners and interpolated.
const ROOM_VERTEX: &CStr =
    c"attribute vec2 position; attribute vec2 uv; varying vec2 v; varying vec2 bw; varying float vig;
uniform float bands[16];
void main() {
  v = uv;
  vec2 d = vec2((uv.x - 0.4) / 0.8, (uv.y - 0.45) / 0.75);
  vig = 0.7 * exp2(1.8 * log2(max(length(d), 0.0001)));
  float row = clamp((1.0 - uv.y) * 16.0 - 0.5, 0.0, 15.0);
  vec2 acc = vec2(0.0);
  for (int i = 0; i < 16; i++) {
    float w = max(0.0, 1.0 - abs(row - float(i))) * bands[i];
    float along = float(i) / 15.0;
    acc += vec2(w * (1.0 - along), w * along);
  }
  bw = acc;
  gl_Position = vec4(position, 0.0, 1.0);
}";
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

/// The room's field in one pass at a fraction of the frame (`field::Size`): the picture, the tint,
/// the vignette and the dim, then the floor under the darkest colour (`dither::floor`, gone as the
/// dim reaches black), then a fixed noise of `dither` levels from the noise texture (triangular,
/// from two of its independent channels, so that its power does not pulse with the level), one
/// texel of noise to one texel of the field, so that no gradient steps in whole levels. The noise
/// is a function of the texel only: it never moves, so nothing shimmers. `shade` is the vignette
/// strength, the dim and the alpha of the pass. The vignette is `art::vignette_alpha`.
const ROOM: &CStr = c"#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
varying vec2 v; varying vec2 bw; varying float vig;
uniform sampler2D image; uniform sampler2D noise; uniform vec4 mixc; uniform vec3 shade;
uniform vec4 box; uniform float depth;
uniform vec4 glow; uniform vec3 glow_c; uniform vec4 light; uniform vec3 light_c; uniform float lift;
uniform vec3 band_hi; uniform float band_k; uniform float dither;
void main() {
  vec3 c = mix(texture2D(image, v).rgb, mixc.rgb, mixc.a);
  c *= (1.0 - vig * shade.x) * (1.0 - shade.y);
  vec2 px = v * vec2(1920.0, 1080.0);
  if (glow.w + light.w > 0.0) {
    float g = glow.w * clamp(1.0 - length(px - glow.xy) / max(glow.z, 1.0), 0.0, 1.0);
    float l = light.w * clamp(1.0 - length(px - light.xy) / max(light.z, 1.0), 0.0, 1.0);
    c = 1.0 - (1.0 - c) * (1.0 - glow_c * g) * (1.0 - light_c * l);
  }
  c *= 1.0 + lift;
  c = c * (1.0 - (bw.x + bw.y) * band_k) + (glow_c * bw.x + band_hi * bw.y) * band_k;
  vec2 s = (v - box.xy) / box.zw;
  vec2 e = smoothstep(0.0, 0.25, min(s, 1.0 - s));
  c *= 1.0 - depth * e.x * e.y;
  float m = max(c.r, max(c.g, c.b)) * 255.0;
  float g = m <= 12.0 ? 16.0 : (m < 20.0 ? m + (20.0 - m) * (20.0 - m) / 16.0 : m);
  vec3 lifted = m > 0.001 ? c * (g / m) : vec3(16.0 / 255.0);
  c = mix(c, lifted, 1.0 - smoothstep(0.9, 1.0, shade.y));
  vec4 n = texture2D(noise, gl_FragCoord.xy / 64.0);
  gl_FragColor = vec4(c + (n.r + n.g - 1.0) * dither / 255.0, shade.z);
}";

/// Flat shapes of a `Batch` (see `batch`), in screen pixels: moved by the block (`move` is its
/// scale and offset about the screen's centre) and handed their own coordinates.
const SHAPE_VERTEX: &CStr = c"attribute vec2 pos; attribute vec2 local; attribute vec3 shape;
attribute vec4 ink_old; attribute vec4 ink_new; uniform vec3 move;
varying vec2 l; varying vec3 s; varying vec4 c_old; varying vec4 c_new;
void main() {
  l = local; s = shape; c_old = ink_old; c_new = ink_new;
  vec2 p = vec2(960.0, 540.0) + (pos - vec2(960.0, 540.0)) * move.x + move.yz;
  gl_Position = vec4(p.x / 960.0 - 1.0, 1.0 - p.y / 540.0, 0.0, 1.0);
}";
/// The distance from the pixel to the outline of its shape's rounded box (half size `s.xy`,
/// corner radius `s.z`), in screen pixels (times the block's scale, `fade.x`), covers it from full
/// half a pixel inside to nothing half a pixel outside. Only the alpha takes the coverage, the
/// block's alpha (`fade.y`) and nothing of the veil, which darkens the colour (`fade.z` is what it
/// keeps). A shape thinner than a pixel covers only that share of it (`thin`), so a shape that
/// shrinks to nothing fades with it. The colour is the old one outside the circle, the new one
/// inside (`circle_glsl`, which also sets the precision: `l` runs to a thousand pixels).
const SHAPE: &CStr = shader_text(concat!(
    circle_glsl!(),
    "varying vec2 l; varying vec3 s; varying vec4 c_old; varying vec4 c_new; uniform vec3 fade;
void main() {
  vec2 q = abs(l) - (s.xy - s.z);
  float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - s.z;
  float thin = clamp(2.0 * min(s.x, s.y) * fade.x, 0.0, 1.0);
  vec4 c = mix(c_old, c_new, inside());
  gl_FragColor = vec4(c.rgb * fade.z, c.a * fade.y * thin * clamp(0.5 - d * fade.x, 0.0, 1.0));
}\0"
));

/// The field stretched over the frame: the field as it is (its texels are the blocks of the
/// dither, which is all in the field: noise added here to a value already rounded could not
/// dither it) and the room's alpha (`shade`). The field is stored upside down (a texture drawn
/// into starts at the bottom), hence the flip. The precision is high where there is one, so that
/// the coordinate meets its texel exactly.
const COMPOSE: &CStr = c"#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
varying vec2 v;
uniform sampler2D image; uniform float shade;
void main() {
  gl_FragColor = vec4(texture2D(image, vec2(v.x, 1.0 - v.y)).rgb, shade);
}";

/// A rectangle in screen pixels, from the top left.
#[derive(Debug, Clone, Copy)]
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

/// Four corners of a triangle strip: clip position, then texture coordinate.
/// A width split into its whole pixels and the share of the next one it covers.
pub fn edge(width: f32) -> (f32, f32) {
    let whole = width.max(0.0).floor();
    (whole, width.max(0.0) - whole)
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

/// The room is drawn as this many rows of strips: the bands' rows lie on every second edge.
const ROWS: usize = 32;
/// ... each cut into this many columns.
const COLUMNS: usize = 24;
/// The corners of one row's strip: a pair (this edge, the next) per column edge.
const ROW_VERTICES: usize = (COLUMNS + 1) * 2;

/// `vertices` as a mesh of `ROWS` triangle strips of `ROW_VERTICES` corners each, one after the
/// other. The spectrum and the vignette are worked out at the corners and interpolated.
fn mesh(r: Rect) -> Vec<f32> {
    let [x0, y0, _, _, x1, _, _, _, _, y1, _, _, _, _, _, _] = vertices(r);
    let mut out = Vec::with_capacity(ROWS * ROW_VERTICES * 4);
    for row in 0..ROWS {
        for column in 0..=COLUMNS {
            let u = column as f32 / COLUMNS as f32;
            for edge in [row, row + 1] {
                let v = edge as f32 / ROWS as f32;
                out.extend_from_slice(&[x0 + (x1 - x0) * u, y0 + (y1 - y0) * v, u, v]);
            }
        }
    }
    out
}

static TEXTURES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A texture on the GPU, deleted when dropped. It must not outlive the GL context.
pub struct Texture {
    id: u32,
    /// Which picture this is: unlike the GL name, which is reused, it is never given twice.
    serial: u64,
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

/// Whether `rect` has an edge between two pixels (more than float noise off the grid).
fn between_pixels(rect: Rect) -> bool {
    let off = |v: f32| (v - v.round()).abs() > 0.001;
    off(rect.x) || off(rect.y) || off(rect.w) || off(rect.h)
}

/// How the room is composed; see [`ROOM`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoomLook {
    /// This colour is mixed over the picture by `tint_amount`.
    pub tint: [f32; 3],
    pub tint_amount: f32,
    /// 0 or 1: whether the vignette darkens.
    pub vignette: f32,
    /// A black dim over the whole room, 0 to 1.
    pub dim: f32,
    /// The alpha of the whole pass.
    pub alpha: f32,
    /// How much of the cover's shadow lies on the room, 0 to 1 (see `shadow`).
    pub shadow: f32,
    /// Where the shadow's box lies in uv (left, top, width, height), see `shadow::placed`.
    pub shadow_box: [f32; 4],
    /// The glow, the light and the lift of the music (see `stage`).
    pub lights: crate::stage::Lights,
}

pub struct Renderer {
    gl: Gl,
    /// A black veil over everything drawn from now on, 0 to 1, applied inside each draw instead
    /// of as a last black fill: the room's dither then comes after the veil, and no layer rounds
    /// the frame to 8 bits one more time.
    veil: std::cell::Cell<f32>,
    /// How visible the scene's text is, 0 to 1: it multiplies the opacity of `Scene::texts`.
    text: std::cell::Cell<f32>,
    /// How visible the idle dancer is, 0 to 1 (0 outside idle).
    idle_figure: std::cell::Cell<f32>,
    program: u32,
    tint: Tint,
    /// The track change's circle over everything drawn from now on (see `batch::Circle`).
    circle: std::cell::Cell<Circle>,
    room: RoomProgram,
    compose: ComposeProgram,
    /// The room's field and the inputs it was last worked out from: it is drawn again only when
    /// they change.
    field: Field,
    field_key: std::cell::Cell<Option<RoomKey>>,
    /// The noise the dither reads, on texture unit 1 for good.
    _noise: Texture,
    tilt: TiltProgram,
    shape: ShapeProgram,
    /// How the room's noise is laid, read once at start.
    dither: crate::dither::Mode,
    /// The layers left out by the start-up switch, read once at start.
    layers: crate::layers::Layers,
    white: Texture,
    block: std::cell::Cell<Option<Block>>,
}

impl Renderer {
    /// Needs a current GL context; it and every texture stay on this thread.
    pub fn new(gl: Gl) -> Result<Self, String> {
        // SAFETY: the caller made a context current; all pointers are live for their call.
        let (program, tint, room, compose, tilt, shape) = unsafe {
            let tilt_program = link(&gl, TILT)?;
            let tilt = TiltProgram {
                id: tilt_program,
                tint: Tint::of(&gl, tilt_program),
                half: (gl.glGetUniformLocation)(tilt_program, c"extent".as_ptr()),
            };
            let shape_program = link_with(&gl, SHAPE_VERTEX, SHAPE, &SHAPE_ATTRIBUTES)?;
            let shape = ShapeProgram {
                id: shape_program,
                place: (gl.glGetUniformLocation)(shape_program, c"move".as_ptr()),
                fade: (gl.glGetUniformLocation)(shape_program, c"fade".as_ptr()),
                circle: (gl.glGetUniformLocation)(shape_program, c"circle".as_ptr()),
            };
            let room_program = link_with(&gl, ROOM_VERTEX, ROOM, &ATTRIBUTES)?;
            let room = RoomProgram {
                id: room_program,
                mixc: (gl.glGetUniformLocation)(room_program, c"mixc".as_ptr()),
                shade: (gl.glGetUniformLocation)(room_program, c"shade".as_ptr()),
                shadow_box: (gl.glGetUniformLocation)(room_program, c"box".as_ptr()),
                depth: (gl.glGetUniformLocation)(room_program, c"depth".as_ptr()),
                glow: (gl.glGetUniformLocation)(room_program, c"glow".as_ptr()),
                glow_colour: (gl.glGetUniformLocation)(room_program, c"glow_c".as_ptr()),
                light: (gl.glGetUniformLocation)(room_program, c"light".as_ptr()),
                light_colour: (gl.glGetUniformLocation)(room_program, c"light_c".as_ptr()),
                lift: (gl.glGetUniformLocation)(room_program, c"lift".as_ptr()),
                bands: (gl.glGetUniformLocation)(room_program, c"bands".as_ptr()),
                band_high: (gl.glGetUniformLocation)(room_program, c"band_hi".as_ptr()),
                band_alpha: (gl.glGetUniformLocation)(room_program, c"band_k".as_ptr()),
                dither: (gl.glGetUniformLocation)(room_program, c"dither".as_ptr()),
            };
            let compose_program = link(&gl, COMPOSE)?;
            let compose = ComposeProgram {
                id: compose_program,
                shade: (gl.glGetUniformLocation)(compose_program, c"shade".as_ptr()),
            };
            // The room reads the noise from texture unit 1, bound below.
            (gl.glUseProgram)(room_program);
            (gl.glUniform1i)(
                (gl.glGetUniformLocation)(room_program, c"noise".as_ptr()),
                1,
            );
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
            (program, Tint::of(&gl, program), room, compose, tilt, shape)
        };
        let white = upload(
            &gl,
            &Rgba {
                width: 1,
                height: 1,
                data: vec![255; 4],
            },
        );
        let noise = texture_with(
            &gl,
            crate::field::NOISE_SIDE as u32,
            crate::field::NOISE_SIDE as u32,
            crate::field::noise_bytes().as_ptr().cast(),
            GL_NEAREST,
            GL_REPEAT,
        );
        // SAFETY: plain GL state calls; the noise stays bound to unit 1, the rest to unit 0.
        unsafe {
            (gl.glActiveTexture)(GL_TEXTURE1);
            (gl.glBindTexture)(GL_TEXTURE_2D, noise.id);
            (gl.glActiveTexture)(GL_TEXTURE0);
        }
        let dither = crate::dither::Mode::read();
        let (field_width, field_height) = dither
            .field_size(crate::field::Size::read())
            .of(WIDTH, HEIGHT);
        let field = Field::new(&gl, field_width, field_height)?;
        Ok(Self {
            gl,
            veil: std::cell::Cell::new(0.0),
            text: std::cell::Cell::new(1.0),
            idle_figure: std::cell::Cell::new(0.0),
            program,
            tint,
            circle: std::cell::Cell::new(Circle::default()),
            room,
            compose,
            field,
            field_key: std::cell::Cell::new(None),
            _noise: noise,
            tilt,
            shape,
            dither,
            layers: crate::layers::Layers::read(),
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

    /// Darkens everything drawn from now on by `veil` (0 to 1), until it is set back to 0.
    pub fn set_veil(&self, veil: f32) {
        self.veil.set(veil.clamp(0.0, 1.0));
    }

    /// Cuts every ink drawn from now on by `circle` (see `batch::Circle`); `Circle::default()` is
    /// none, and each ink shows its old colour.
    pub fn set_circle(&self, circle: Circle) {
        self.circle.set(circle);
    }

    /// How visible the scene's text is from now on (0 to 1), until it is set back to 1.
    pub fn set_text(&self, text: f32) {
        self.text.set(text.clamp(0.0, 1.0));
    }

    pub fn text(&self) -> f32 {
        self.text.get()
    }

    pub fn set_idle_figure(&self, alpha: f32) {
        self.idle_figure.set(alpha.clamp(0.0, 1.0));
    }

    pub fn idle_figure(&self) -> f32 {
        self.idle_figure.get()
    }

    /// Draws the texture into `rect`, multiplied by `tint` (RGBA, 0 to 1; old and new about the
    /// circle).
    pub fn draw(&self, texture: &Texture, rect: Rect, tint: impl Into<Ink>) {
        let tint = tint.into();
        // A rectangle off the pixel grid (the drifting idle block) is drawn with its edge faded
        // over a pixel: a hard edge moves in whole-pixel jumps, which at 14 to 48 px/s on a 50 Hz
        // screen is a stutter. On the grid nothing changes.
        if let Some(block) = self.block.get() {
            if between_pixels(block.apply(rect)) {
                return self.draw_tilted(texture, rect, ((0.0, 0.0), 0.0), tint);
            }
        }
        let keep = 1.0 - self.veil.get();
        let (rect, ink) = match self.block.get() {
            Some(block) => (block.apply(rect), tint.scaled(keep, block.alpha)),
            None => (rect, tint.scaled(keep, 1.0)),
        };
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
        let keep = 1.0 - self.veil.get();
        let tint = tint.into();
        let (rect, pivot, ink) = match self.block.get() {
            Some(block) => {
                let at = block.apply(Rect {
                    x: pivot.0,
                    y: pivot.1,
                    w: 0.0,
                    h: 0.0,
                });
                (
                    block.apply(rect),
                    (at.x, at.y),
                    tint.scaled(keep, block.alpha),
                )
            }
            None => (rect, pivot, tint.scaled(keep, 1.0)),
        };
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

    /// Draws every shape of `batch` in one call, back to front, over what is drawn so far; the veil
    /// and the block apply as to `draw`.
    pub fn batch(&self, batch: &Batch) {
        let vertices = batch.vertices();
        if vertices.is_empty() {
            return;
        }
        let block = self.block.get().unwrap_or(Block {
            scale: 1.0,
            dx: 0.0,
            dy: 0.0,
            alpha: 1.0,
        });
        let stride = std::mem::size_of::<Vertex>() as c_int;
        let field = |offset: usize| -> *const c_void {
            vertices.as_ptr().cast::<u8>().wrapping_add(offset).cast()
        };
        // SAFETY: `vertices` lives until glDrawArrays has read it, the offsets are its fields';
        // the extra attributes are switched off and the other program is put back.
        unsafe {
            (self.gl.glUseProgram)(self.shape.id);
            (self.gl.glUniform3f)(self.shape.place, block.scale, block.dx, block.dy);
            (self.gl.glUniform3f)(
                self.shape.fade,
                block.scale,
                block.alpha,
                1.0 - self.veil.get(),
            );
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

    /// Draws the room over the whole frame from `texture`: the field, worked out again only if
    /// something it depends on changed, stretched by one quad.
    pub fn room(&self, texture: &Texture, look: RoomLook) {
        let (rect, alpha) = match self.block.get() {
            Some(block) => (
                block.apply(Rect {
                    x: 0.0,
                    y: 0.0,
                    w: WIDTH as f32,
                    h: HEIGHT as f32,
                }),
                look.alpha * block.alpha,
            ),
            None => (
                Rect {
                    x: 0.0,
                    y: 0.0,
                    w: WIDTH as f32,
                    h: HEIGHT as f32,
                },
                look.alpha,
            ),
        };
        let key = RoomKey::new(texture.serial, look, self.veil.get());
        if self.field_key.get() != Some(key) {
            self.field_key.set(Some(key));
            self.work_out_field(texture, key.look);
        }
        let corners = vertices(rect);
        let stride = 4 * std::mem::size_of::<f32>() as c_int;
        // SAFETY: `corners` lives until glDrawArrays has read it; the other program is put back.
        unsafe {
            (self.gl.glUseProgram)(self.compose.id);
            (self.gl.glBindTexture)(GL_TEXTURE_2D, self.field.texture.id);
            (self.gl.glUniform1f)(self.compose.shade, alpha);
            let position: *const c_void = corners.as_ptr().cast();
            let uv: *const c_void = corners[2..].as_ptr().cast();
            (self.gl.glVertexAttribPointer)(0, 2, GL_FLOAT, 0, stride, position);
            (self.gl.glVertexAttribPointer)(1, 2, GL_FLOAT, 0, stride, uv);
            (self.gl.glDrawArrays)(GL_TRIANGLE_STRIP, 0, 4);
            (self.gl.glUseProgram)(self.program);
        }
    }

    /// Draws the room's field into its texture: `look` is the key's, whole and opaque, with the
    /// veil in its dim already.
    fn work_out_field(&self, texture: &Texture, look: RoomLook) {
        let corners = mesh(Rect {
            x: 0.0,
            y: 0.0,
            w: WIDTH as f32,
            h: HEIGHT as f32,
        });
        let stride = 4 * std::mem::size_of::<f32>() as c_int;
        let [r, g, b] = look.tint;
        // SAFETY: `corners` lives until glDrawArrays has read it; the frame buffer, the viewport
        // and the other program are put back.
        unsafe {
            (self.gl.glBindFramebuffer)(GL_FRAMEBUFFER, self.field.fbo);
            (self.gl.glViewport)(
                0,
                0,
                self.field.texture.width as c_int,
                self.field.texture.height as c_int,
            );
            (self.gl.glUseProgram)(self.room.id);
            (self.gl.glBindTexture)(GL_TEXTURE_2D, texture.id);
            (self.gl.glUniform4f)(self.room.mixc, r, g, b, look.tint_amount);
            (self.gl.glUniform3f)(self.room.shade, look.vignette, look.dim, look.alpha);
            let [bx, by, bw, bh] = look.shadow_box;
            (self.gl.glUniform4f)(self.room.shadow_box, bx, by, bw, bh);
            (self.gl.glUniform1f)(self.room.depth, crate::shadow::DEPTH * look.shadow);
            let lights = look.lights;
            let [gx, gy, gz, gw] = lights.glow;
            (self.gl.glUniform4f)(self.room.glow, gx, gy, gz, gw);
            let [r, g, b] = lights.glow_colour;
            (self.gl.glUniform3f)(self.room.glow_colour, r, g, b);
            let [lx, ly, lz, lw] = lights.light;
            (self.gl.glUniform4f)(self.room.light, lx, ly, lz, lw);
            let [r, g, b] = lights.light_colour;
            (self.gl.glUniform3f)(self.room.light_colour, r, g, b);
            (self.gl.glUniform1f)(self.room.lift, lights.lift);
            (self.gl.glUniform1fv)(
                self.room.bands,
                lights.bands.len() as c_int,
                lights.bands.as_ptr(),
            );
            let [r, g, b] = lights.bands_high;
            (self.gl.glUniform3f)(self.room.band_high, r, g, b);
            (self.gl.glUniform1f)(self.room.band_alpha, lights.bands_alpha);
            (self.gl.glUniform1f)(self.room.dither, self.dither.field_levels());
            let position: *const c_void = corners.as_ptr().cast();
            let uv: *const c_void = corners[2..].as_ptr().cast();
            (self.gl.glVertexAttribPointer)(0, 2, GL_FLOAT, 0, stride, position);
            (self.gl.glVertexAttribPointer)(1, 2, GL_FLOAT, 0, stride, uv);
            for row in 0..ROWS {
                (self.gl.glDrawArrays)(
                    GL_TRIANGLE_STRIP,
                    (row * ROW_VERTICES) as c_int,
                    ROW_VERTICES as c_int,
                );
            }
            (self.gl.glBindFramebuffer)(GL_FRAMEBUFFER, 0);
            (self.gl.glViewport)(0, 0, WIDTH as c_int, HEIGHT as c_int);
            (self.gl.glUseProgram)(self.program);
        }
    }

    /// Whether the layer is drawn (see `layers`).
    pub fn layer(&self, layer: crate::layers::Layer) -> bool {
        self.layers.on(layer)
    }

    /// The 1 x 1 white picture, for a room that is only a colour.
    pub fn white(&self) -> &Texture {
        &self.white
    }

    /// Transforms everything drawn from now on, until `None`.
    pub fn set_block(&self, block: Option<Block>) {
        self.block.set(block);
    }

    pub fn fill(&self, rect: Rect, color: impl Into<Ink>) {
        self.draw(&self.white, rect, color);
    }

    /// Fills `rect` whose right edge may lie between two pixels: the last pixel column gets the
    /// share of it the edge covers, so a fill growing by 0.15 px a frame moves smoothly.
    pub fn fill_to(&self, rect: Rect, color: impl Into<Ink>) {
        let color = color.into();
        let (whole, coverage) = edge(rect.w);
        if whole > 0.0 {
            self.fill(Rect { w: whole, ..rect }, color);
        }
        if coverage > 0.0 {
            let column = Rect {
                x: rect.x + whole,
                w: 1.0,
                ..rect
            };
            self.fill(column, color.scaled(1.0, coverage));
        }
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

/// Two black dims one over the other: what remains of the light after both.
fn combined_dim(own: f32, veil: f32) -> f32 {
    1.0 - (1.0 - own) * (1.0 - veil)
}

struct TiltProgram {
    id: u32,
    tint: Tint,
    half: c_int,
}

struct ShapeProgram {
    id: u32,
    place: c_int,
    fade: c_int,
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

struct ComposeProgram {
    id: u32,
    shade: c_int,
}

/// What the room's field was worked out from: the picture and the look, opaque and with the veil
/// in the dim (the alpha, the block and the veil's own changes outside the dim only touch the
/// quad). Equal keys give the same field.
#[derive(Debug, Clone, Copy, PartialEq)]
struct RoomKey {
    picture: u64,
    look: RoomLook,
}

impl RoomKey {
    fn new(picture: u64, look: RoomLook, veil: f32) -> Self {
        Self {
            picture,
            look: RoomLook {
                alpha: 1.0,
                dim: combined_dim(look.dim, veil),
                ..look
            },
        }
    }
}

/// The room's field: a texture drawn into, and the frame buffer that draws into it.
struct Field {
    fbo: u32,
    texture: Texture,
    delete: unsafe extern "C" fn(c_int, *const u32),
}

impl Field {
    /// Needs a current GL context.
    fn new(gl: &Gl, width: u32, height: u32) -> Result<Self, String> {
        let texture = texture_with(
            gl,
            width,
            height,
            std::ptr::null(),
            GL_NEAREST,
            GL_CLAMP_TO_EDGE,
        );
        let mut fbo = 0;
        // SAFETY: plain GL calls on the context's thread; the texture lives as long as the field.
        let status = unsafe {
            (gl.glGenFramebuffers)(1, &mut fbo);
            (gl.glBindFramebuffer)(GL_FRAMEBUFFER, fbo);
            (gl.glFramebufferTexture2D)(
                GL_FRAMEBUFFER,
                GL_COLOR_ATTACHMENT0,
                GL_TEXTURE_2D,
                texture.id,
                0,
            );
            let status = (gl.glCheckFramebufferStatus)(GL_FRAMEBUFFER);
            (gl.glBindFramebuffer)(GL_FRAMEBUFFER, 0);
            status
        };
        if status != GL_FRAMEBUFFER_COMPLETE {
            return Err(format!(
                "the room's field {width}x{height}: frame buffer status {status:#x}"
            ));
        }
        Ok(Self {
            fbo,
            texture,
            delete: gl.glDeleteFramebuffers,
        })
    }
}

impl Drop for Field {
    fn drop(&mut self) {
        // SAFETY: the id came from glGenFramebuffers on this thread.
        unsafe { (self.delete)(1, &self.fbo) }
    }
}

struct RoomProgram {
    id: u32,
    mixc: c_int,
    shade: c_int,
    shadow_box: c_int,
    depth: c_int,
    glow: c_int,
    glow_colour: c_int,
    light: c_int,
    light_colour: c_int,
    lift: c_int,
    bands: c_int,
    band_high: c_int,
    band_alpha: c_int,
    dither: c_int,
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
    texture_with(
        gl,
        image.width,
        image.height,
        image.data.as_ptr().cast(),
        GL_LINEAR,
        GL_CLAMP_TO_EDGE,
    )
}

/// A texture of RGBA bytes read from `data` (null leaves it unwritten, to be drawn into), with
/// `filter` for both magnifying and minifying and `wrap` on both axes.
fn texture_with(
    gl: &Gl,
    width: u32,
    height: u32,
    data: *const c_void,
    filter: c_int,
    wrap: c_int,
) -> Texture {
    let mut id = 0;
    // SAFETY: the callers pass null or `width * height * 4` bytes that live through the call.
    unsafe {
        (gl.glGenTextures)(1, &mut id);
        (gl.glBindTexture)(GL_TEXTURE_2D, id);
        for (name, value) in [
            (GL_TEXTURE_MIN_FILTER, filter),
            (GL_TEXTURE_MAG_FILTER, filter),
            (GL_TEXTURE_WRAP_S, wrap),
            (GL_TEXTURE_WRAP_T, wrap),
        ] {
            (gl.glTexParameteri)(GL_TEXTURE_2D, name, value);
        }
        (gl.glTexImage2D)(
            GL_TEXTURE_2D,
            0,
            GL_RGBA as c_int,
            width as c_int,
            height as c_int,
            0,
            GL_RGBA,
            GL_UNSIGNED_BYTE,
            data,
        );
    }
    Texture {
        id,
        serial: TEXTURES.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        width,
        height,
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
    #[test]
    fn the_room_mesh_covers_the_rect_with_a_row_edge_on_every_band_row() {
        let rect = Rect {
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1080.0,
        };
        let mesh = mesh(rect);
        assert_eq!(mesh.len(), ROWS * ROW_VERTICES * 4);
        // First row, first column: the top left corner, then the edge below it.
        assert_eq!(
            &mesh[..8],
            &[-1.0, 1.0, 0.0, 0.0, -1.0, 1.0 - 2.0 / 32.0, 0.0, 1.0 / 32.0]
        );
        // The last row's last corner is the bottom right.
        assert_eq!(&mesh[mesh.len() - 4..], &[1.0, -1.0, 1.0, 1.0]);
        // The rows are evenly spaced, so every odd edge is a band's row (v = (15.5 - k) / 16).
        let v_of_edge = |edge: usize| {
            mesh[(edge.min(ROWS - 1) * ROW_VERTICES + usize::from(edge == ROWS)) * 4 + 3]
        };
        assert!((v_of_edge(1) - 0.5 / 16.0).abs() < 1e-6);
        assert!((v_of_edge(31) - 15.5 / 16.0).abs() < 1e-6);
        assert!((v_of_edge(16) - 0.5).abs() < 1e-6);
    }

    use super::*;

    #[test]
    fn an_edge_between_pixels_covers_the_share_of_the_last_one() {
        assert_eq!(edge(10.0), (10.0, 0.0));
        let (whole, coverage) = edge(10.15);
        assert_eq!(whole, 10.0);
        assert!((coverage - 0.15).abs() < 1e-4);
        assert_eq!(edge(-3.0), (0.0, 0.0));
        // Two widths 0.15 px apart differ in coverage: the line moves although no pixel does.
        assert!(edge(10.30).1 > edge(10.15).1);
    }

    fn look() -> RoomLook {
        RoomLook {
            tint: [0.2, 0.3, 0.4],
            tint_amount: 0.5,
            vignette: 1.0,
            dim: 0.25,
            alpha: 1.0,
            shadow: 0.5,
            shadow_box: [0.3, 0.3, 0.4, 0.4],
            lights: crate::stage::Lights::OFF,
        }
    }

    #[test]
    fn the_field_is_worked_out_again_only_when_what_it_is_made_of_changed() {
        let key = |serial, look, veil| Some(RoomKey::new(serial, look, veil));
        let base = key(7, look(), 0.0);
        assert_eq!(base, key(7, look(), 0.0), "the same inputs");
        // The quad's own inputs do not touch it: the alpha, and the veil where the dim is the same.
        let faded = RoomLook {
            alpha: 0.4,
            ..look()
        };
        assert_eq!(base, key(7, faded, 0.0), "the alpha is the quad's");
        let veiled = RoomLook { dim: 0.0, ..look() };
        assert_eq!(key(7, veiled, 0.25), base, "a veil is a dim");
        // Everything else does.
        assert_ne!(base, key(8, look(), 0.0), "another picture");
        assert_ne!(base, key(7, look(), 0.1), "a veil");
        assert_ne!(
            base,
            key(
                7,
                RoomLook {
                    vignette: 0.0,
                    ..look()
                },
                0.0
            )
        );
        assert_ne!(
            base,
            key(
                7,
                RoomLook {
                    shadow: 0.6,
                    ..look()
                },
                0.0
            )
        );
        let mut lights = crate::stage::Lights::OFF;
        lights.bands[3] = 0.1;
        assert_ne!(base, key(7, RoomLook { lights, ..look() }, 0.0), "a band");
        let mut lights = crate::stage::Lights::OFF;
        lights.light[0] = 1.0;
        assert_ne!(
            base,
            key(7, RoomLook { lights, ..look() }, 0.0),
            "the light"
        );
    }

    #[test]
    fn two_dims_leave_what_the_two_leave() {
        assert_eq!(combined_dim(0.0, 0.0), 0.0);
        assert_eq!(combined_dim(0.5, 0.0), 0.5);
        assert_eq!(combined_dim(0.0, 0.5), 0.5);
        assert!((combined_dim(0.5, 0.5) - 0.75).abs() < 1e-6);
        assert_eq!(combined_dim(1.0, 0.3), 1.0);
    }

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
    fn a_rect_between_pixels_needs_soft_edges_and_one_on_the_grid_does_not() {
        let on = Rect {
            x: 150.0,
            y: 190.0,
            w: 600.0,
            h: 600.0,
        };
        assert!(!between_pixels(on));
        // A drift of a third of a pixel: a hard edge would stay put, then jump.
        assert!(between_pixels(Rect { x: 150.33, ..on }));
        assert!(between_pixels(Rect { y: 189.7, ..on }));
        // The scaled block has a fractional size even where its corner sits on the grid.
        assert!(between_pixels(Rect {
            w: 372.0 + 0.4,
            ..on
        }));
        assert!(between_pixels(Rect { h: 372.4, ..on }));
        assert!(!between_pixels(Rect { x: 150.0004, ..on }), "float noise");
    }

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
