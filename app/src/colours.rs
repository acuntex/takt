//! Every constant colour of the app, except black, white and its tints, the grey floor of the
//! dither and what the shaders write themselves.

/// The logo's light: the figure's stroke, light text on the brand screens, and the brand's text
/// and light surface when the server sends no colours.
pub const CREAM: [u8; 3] = [253, 240, 185];
/// The neon: the figure's dot and its light, the brand's accent, the connected dot.
pub const NEON: [u8; 3] = [184, 53, 192];
/// A lost link, and nothing else.
pub const DANGER: [u8; 3] = [232, 84, 75];
/// The dark on light: the Settings panel and the text on it, and the brand's ink on a light
/// surface. [`SETTINGS_SAND`] on it is about 9:1.
pub const INK: [u8; 3] = [23, 22, 28];
/// The quiet text of the brand screens. This is the sand the new design uses.
pub const SAND: [u8; 3] = [182, 172, 163];
/// The quiet text on the Settings panel: one ink, one sand.
pub const SETTINGS_SAND: [u8; 3] = [184, 176, 160];

/// The room's colour before any light: the screen of the OS splash and of the first frame.
pub const SPLASH: [u8; 3] = [8, 8, 12];
/// What a brand screen is cleared to.
pub const NIGHT: [u8; 3] = [6, 13, 39];
/// The brand's dark ground, when the server sends no colours.
pub const BRAND_BG: [u8; 3] = [37, 16, 58];
/// The Plane screen's brand ground: what its colour rule starts from when a track has no palette.
pub const BRAND_DUSK: [u8; 3] = [30, 20, 46];
/// The brand's primary, when the server sends no colours.
pub const BRAND_PRI: [u8; 3] = [65, 95, 206];

/// The empty screens' room, from 0 to 255: the night ([`NIGHT`]), its violet-deep glow and its
/// indigo one ([`BRAND_PRI`]).
pub const ROOM_NIGHT: [f32; 3] = [6.0, 13.0, 39.0];
pub const ROOM_VIOLET: [f32; 3] = [53.0, 0.0, 86.0];
pub const ROOM_INDIGO: [f32; 3] = [65.0, 95.0, 206.0];

/// The ends of the test gradient of the TV check, #0b0d12 and #17161c, from 0 to 255.
pub const GRADIENT_FROM: [f32; 3] = [11.0, 13.0, 18.0];
pub const GRADIENT_TO: [f32; 3] = [23.0, 22.0, 28.0];
