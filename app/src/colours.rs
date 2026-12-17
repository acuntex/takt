//! Every constant colour of the app, except black, white and its tints, and what the shaders write
//! themselves.

/// The logo's light: the figure's stroke, light text on the brand screens, and the brand's text
/// and light surface.
pub const CREAM: [u8; 3] = [253, 240, 185];
/// The neon: the figure's dot and its light, the brand's accent, the connected dot.
pub const NEON: [u8; 3] = [184, 53, 192];
/// A lost link, and nothing else.
pub const DANGER: [u8; 3] = [232, 84, 75];
/// The dark on light: the settings sheet and the text on it, and the brand's ink on a light
/// surface.
pub const INK: [u8; 3] = [23, 22, 28];
/// The quiet text of the brand screens. This is the sand the new design uses.
pub const SAND: [u8; 3] = [182, 172, 163];
/// The dark before any light: the screen of the OS splash and of the first frame.
pub const SPLASH: [u8; 3] = [8, 8, 12];
/// The Plane screen's brand ground: what its colour rule starts from when a track has no palette.
pub const BRAND_DUSK: [u8; 3] = [30, 20, 46];
/// The resting dots of the sky without a track.
pub const EMPTY_DOTS: [u8; 3] = [40, 28, 62];
/// The shape sheet's blue.
pub const BRAND_PRI: [u8; 3] = [65, 95, 206];

/// About's field: the sheet in cream, a little greyer than the buttons' cream.
pub const ABOUT_FIELD: [u8; 3] = [240, 232, 204];
