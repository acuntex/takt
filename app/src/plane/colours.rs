//! The colour rule of the Plane screen: from the palette Music Assistant sends to every scene colour
//! that follows the track. Constant colours live in [`crate::colours`]. Pure.

use crate::batch::Ink;
use crate::colours::{BRAND_DUSK, CREAM, NEON, SAND, SPLASH};
use crate::draw::tint;
use crate::palette::{clamp_spread, hue_gap, luma, mix, scale, set_luma, spread};
use crate::status::Colors;

type Rgb = [u8; 3];

/// A smaller spread is rounding noise, not colour: near black it would give a black and white cover
/// a hue of its own.
const NOISE: f32 = 8.0;
/// Spread per brightness a field needs: for the hand, for T and for the ground.
const HAND_COLOUR: f32 = 0.15;
const T_COLOUR: f32 = 0.10;
const GROUND_COLOUR: f32 = 0.25;
/// Below this brightness a hue is not reliable: for the hand and T, and for the ground.
const MIN_Y: f32 = 40.0;
const GROUND_MIN_Y: f32 = 8.0;

/// T: its brightness and the range of its spread per brightness.
const T_Y: f32 = 212.0;
const T_SPREAD: (f32, f32) = (0.20, 0.40);

/// The hand, from low to high slow energy; beside a T of a near hue it stays lower.
const HAND_Y_LOW: f32 = 155.0;
const HAND_Y_HIGH: f32 = 205.0;
const HAND_Y_NEAR: f32 = 180.0;
const HAND_Y_GREY: f32 = 170.0;
/// Hues closer than this are near.
const NEAR_HUE: f32 = 60.0;
/// Where the extra light of a landing stops beside a near hue or a grey palette, so that T and hand
/// stay apart. [`NO_CEILING`] elsewhere.
const LANDING_CEILING: f32 = 182.0;
const NO_CEILING: f32 = 255.0;
/// The hand's colour on a known one.
const KNOWN_Y: f32 = 232.0;

/// The ground's largest spread per brightness, and its brightness role by role.
const GROUND_SPREAD: f32 = 0.9;
const SKY_Y: f32 = 30.0;
const FLOOR_Y: f32 = 40.0;
const FLOOR_PLAYED_Y: f32 = 50.0;
const RIDGE_Y: f32 = 64.0;
const MARK_Y: f32 = 25.0;

/// The texts in T's hue: brightness, and how far title and artist are dimmed from it.
pub const TEXT_Y: f32 = 218.0;
const TITLE_DIM: f32 = 0.84;
const ARTIST_DIM: f32 = 0.94;
const TICK_Y: f32 = 232.0;
const ALBUM_Y: f32 = 135.0;
const KNOWLEDGE_Y: f32 = 185.0;
const KNOWLEDGE_REST_Y: f32 = 142.0;

/// The brand's colours in the shape of a palette: what a track without one gets.
const BRAND: Colors = Colors {
    primary: Some(NEON),
    accent: Some(CREAM),
    on_dark: Some(CREAM),
    background_dark: Some(BRAND_DUSK),
    background_light: None,
    on_light: None,
};

/// The colours of the stage for one palette.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scene {
    pub sky: Rgb,
    /// The floor before the progress edge.
    pub floor: Rgb,
    pub floor_played: Rgb,
    pub ridge: Rgb,
    /// The figure's T.
    pub t: Rgb,
    /// The T's bar: the T's colour; without a track the logo's neon.
    pub bar: Rgb,
    /// The hand at low and at high energy.
    pub hand_low: Rgb,
    pub hand_high: Rgb,
    /// The brightness a landing's extra light stops at.
    pub hand_ceiling: f32,
    pub title: Rgb,
    /// Where the title goes on a beat.
    pub title_tick: Rgb,
    /// The artist, and the time.
    pub artist: Rgb,
    /// The album, and the total time.
    pub album: Rgb,
    pub knowledge: Rgb,
    pub knowledge_rest: Rgb,
    /// The earned marks.
    pub mark: Rgb,
    /// Hand, bar flash, line on the plane and mist on a known one.
    pub known: Rgb,
}

/// The colours on both sides of the track change's circle: `old` outside, `new` inside.
#[derive(Clone, Copy)]
pub struct Scenes<'a> {
    pub old: &'a Scene,
    pub new: &'a Scene,
}

impl<'a> From<&'a Scene> for Scenes<'a> {
    /// The same on both sides: no circle runs.
    fn from(scene: &'a Scene) -> Self {
        Self {
            old: scene,
            new: scene,
        }
    }
}

impl Scenes<'_> {
    /// The colour that `pick` takes from a scene, on both sides.
    pub fn ink(&self, pick: impl Fn(&Scene) -> Rgb) -> Ink {
        Ink {
            old: tint(pick(self.old), 1.0),
            new: tint(pick(self.new), 1.0),
        }
    }
}

/// The colours a track with `raw` gets. A field that is `None` is skipped; with no palette at all
/// the brand's colours go through the same rule.
pub fn derive(raw: Option<&Colors>) -> Scene {
    let c = raw.filter(|c| !c.is_empty()).unwrap_or(&BRAND);
    let figure = Figure::of(c);
    let ground = ground(c, figure.hand_low);
    let text = |y| set_luma(figure.t, y);
    Scene {
        sky: set_luma(ground, SKY_Y),
        floor: set_luma(ground, FLOOR_Y),
        floor_played: set_luma(ground, FLOOR_PLAYED_Y),
        ridge: set_luma(ground, RIDGE_Y),
        t: figure.t,
        bar: figure.t,
        hand_low: figure.hand_low,
        hand_high: figure.hand_high,
        hand_ceiling: figure.hand_ceiling,
        title: scale(text(TEXT_Y), TITLE_DIM),
        title_tick: text(TICK_Y),
        artist: scale(text(TEXT_Y), ARTIST_DIM),
        album: text(ALBUM_Y),
        knowledge: text(KNOWLEDGE_Y),
        knowledge_rest: text(KNOWLEDGE_REST_Y),
        mark: set_luma(ground, MARK_Y),
        known: set_luma(figure.hand_low, KNOWN_Y),
    }
}

/// The colours without a track: constant, the splash's sky and the logo's two, never a palette's.
pub fn without_track() -> Scene {
    Scene {
        sky: SPLASH,
        floor: BRAND_DUSK,
        floor_played: BRAND_DUSK,
        ridge: BRAND_DUSK,
        t: CREAM,
        bar: NEON,
        hand_low: NEON,
        hand_high: NEON,
        hand_ceiling: NO_CEILING,
        title: CREAM,
        title_tick: CREAM,
        artist: SAND,
        album: SAND,
        knowledge: SAND,
        knowledge_rest: SAND,
        mark: BRAND_DUSK,
        known: NEON,
    }
}

impl Scene {
    /// The hand's colour at the slow energy `energy`, 0 to 1.
    pub fn hand(&self, energy: f32) -> Rgb {
        let t = if energy.is_nan() {
            0.0
        } else {
            energy.clamp(0.0, 1.0)
        };
        mix(self.hand_low, self.hand_high, t)
    }

    /// `hand` with `extra` brightness of a landing.
    pub fn landed(&self, hand: Rgb, extra: f32) -> Rgb {
        set_luma(hand, (luma(hand) + extra).min(self.hand_ceiling))
    }
}

/// The spread per brightness, noise counted as none.
fn colour(c: Rgb) -> f32 {
    if spread(c) < NOISE {
        0.0
    } else {
        spread(c) / luma(c).max(1.0)
    }
}

struct Figure {
    t: Rgb,
    hand_low: Rgb,
    hand_high: Rgb,
    hand_ceiling: f32,
}

impl Figure {
    fn of(c: &Colors) -> Self {
        // In the order of the design; `primary` and `accent` are tried first.
        let fields = [
            c.primary,
            c.accent,
            c.on_dark,
            c.background_light,
            c.on_light,
            c.background_dark,
        ];
        let present = |n| {
            let first = fields.into_iter().take(n).enumerate();
            first.filter_map(|(i, f)| f.map(|f| (i, f)))
        };
        let hand = most_coloured(present(2))
            .or_else(|| most_coloured(present(6).filter(|&(_, f)| luma(f) >= MIN_Y)));
        let Some((field, hand)) = hand else {
            return Self::grey(c.on_dark);
        };
        // T is one of the first three fields, but not the hand's.
        let t = present(3)
            .find(|&(i, f)| i != field && colour(f) >= T_COLOUR && luma(f) >= MIN_Y)
            .map_or(hand, |(_, f)| f);
        let t = clamp_spread(set_luma(t, T_Y), T_SPREAD.0, T_SPREAD.1);
        let near = hue_gap(t, set_luma(hand, HAND_Y_HIGH)) < NEAR_HUE;
        let (high, hand_ceiling) = if near {
            (HAND_Y_NEAR, LANDING_CEILING)
        } else {
            (HAND_Y_HIGH, NO_CEILING)
        };
        Self {
            t,
            hand_low: set_luma(hand, HAND_Y_LOW),
            hand_high: set_luma(hand, high),
            hand_ceiling,
        }
    }

    /// No field has a hue: T is `on_dark` as it is, only brighter, and the hand is neutral.
    fn grey(on_dark: Option<Rgb>) -> Self {
        Self {
            t: set_luma(on_dark.unwrap_or([200; 3]), T_Y),
            hand_low: set_luma([255; 3], HAND_Y_LOW),
            hand_high: set_luma([255; 3], HAND_Y_GREY),
            hand_ceiling: LANDING_CEILING,
        }
    }
}

/// The first of the numbered fields with the most colour, if that is enough for the hand.
fn most_coloured(fields: impl Iterator<Item = (usize, Rgb)>) -> Option<(usize, Rgb)> {
    fields.filter(|&(_, f)| colour(f) >= HAND_COLOUR).fold(
        None,
        |best: Option<(usize, Rgb)>, (i, f)| match best {
            Some(b) if colour(b.1) >= colour(f) => Some(b),
            _ => Some((i, f)),
        },
    )
}

/// The hue of the floor, the sky and the marks, before each gets its brightness.
fn ground(c: &Colors, hand: Rgb) -> Rgb {
    let base = c
        .background_dark
        .filter(|&b| colour(b) >= GROUND_COLOUR && luma(b) >= GROUND_MIN_Y)
        .or(Some(hand).filter(|&h| spread(h) > 0.0))
        .or(c.on_dark)
        .unwrap_or([128; 3]);
    clamp_spread(set_luma(base, 100.0), 0.0, GROUND_SPREAD)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_track_the_colours_are_the_brand_s_own() {
        let scene = without_track();
        assert_eq!(scene.sky, SPLASH);
        assert_eq!((scene.floor, scene.floor_played), (BRAND_DUSK, BRAND_DUSK));
        assert_eq!((scene.title, scene.t), (CREAM, CREAM));
        assert_eq!(scene.hand(0.5), NEON);
    }
    use crate::palette::{hue_gap, luma, spread};

    fn close(a: Rgb, b: Rgb) -> bool {
        a.iter().zip(b).all(|(&x, y)| x.abs_diff(y) <= 1)
    }

    /// `primary`, `accent`, `on_dark`, `background_dark`.
    fn colours(p: [Option<Rgb>; 4]) -> Colors {
        Colors {
            primary: p[0],
            accent: p[1],
            on_dark: p[2],
            background_dark: p[3],
            ..Colors::default()
        }
    }

    fn of(primary: Option<Rgb>, accent: Option<Rgb>, on_dark: Option<Rgb>) -> Scene {
        derive(Some(&colours([primary, accent, on_dark, None])))
    }

    fn roles(s: &Scene) -> [Rgb; 17] {
        [
            s.sky,
            s.floor,
            s.floor_played,
            s.ridge,
            s.t,
            s.hand_low,
            s.hand_high,
            s.title,
            s.title_tick,
            s.artist,
            s.album,
            s.knowledge,
            s.knowledge_rest,
            s.mark,
            s.known,
            s.hand(0.5),
            s.landed(s.hand_high, 15.0),
        ]
    }

    /// The four test palettes of the reference and what its `palette_rule.py` makes of them.
    #[test]
    fn the_test_palettes_match_the_script() {
        let palettes = [
            (
                [
                    [236, 112, 84],
                    [64, 178, 170],
                    [236, 244, 240],
                    [14, 30, 36],
                ],
                [
                    [16, 33, 40],
                    [21, 44, 53],
                    [26, 55, 66],
                    [146, 230, 224],
                    [255, 131, 102],
                    [255, 193, 179],
                    [13, 28, 33],
                    [255, 226, 220],
                ],
            ),
            (
                [[150, 150, 150], [96, 96, 98], [236, 236, 234], [20, 20, 21]],
                [
                    [30, 30, 30],
                    [40, 40, 40],
                    [50, 50, 50],
                    [212, 212, 210],
                    [155, 155, 155],
                    [170, 170, 170],
                    [25, 25, 25],
                    [232, 232, 232],
                ],
            ),
            (
                [[58, 22, 30], [34, 40, 78], [150, 140, 146], [6, 5, 8]],
                [
                    [49, 24, 30],
                    [66, 32, 40],
                    [82, 40, 50],
                    [203, 210, 255],
                    [255, 125, 154],
                    [255, 190, 205],
                    [41, 20, 25],
                    [255, 225, 232],
                ],
            ),
            (
                [[245, 196, 48], [48, 92, 220], [250, 244, 220], [10, 16, 44]],
                [
                    [25, 29, 52],
                    [33, 39, 69],
                    [41, 49, 86],
                    [233, 212, 148],
                    [121, 155, 255],
                    [188, 205, 255],
                    [20, 24, 43],
                    [224, 232, 255],
                ],
            ),
        ];
        for (raw, want) in palettes {
            let s = derive(Some(&colours(raw.map(Some))));
            let got = [
                s.sky,
                s.floor,
                s.floor_played,
                s.t,
                s.hand_low,
                s.hand_high,
                s.mark,
                s.known,
            ];
            for (g, w) in got.into_iter().zip(want) {
                assert!(close(g, w), "{raw:?}: {g:?} instead of {w:?}");
            }
        }
    }

    #[test]
    fn the_roles_stand_at_their_brightness_in_the_right_hue() {
        let s = of(Some([236, 112, 84]), Some([64, 178, 170]), None);
        let at = |c: Rgb, y: f32| (luma(c) - y).abs() <= 1.0;
        assert!(at(s.sky, SKY_Y) && at(s.floor, FLOOR_Y));
        assert!(at(s.floor_played, FLOOR_PLAYED_Y) && at(s.ridge, RIDGE_Y));
        assert!(at(s.t, T_Y) && at(s.title_tick, TICK_Y) && at(s.album, ALBUM_Y));
        assert!(at(s.title, TEXT_Y * TITLE_DIM) && at(s.artist, TEXT_Y * ARTIST_DIM));
        assert!(at(s.knowledge, KNOWLEDGE_Y) && at(s.knowledge_rest, KNOWLEDGE_REST_Y));
        assert!(at(s.mark, MARK_Y) && at(s.known, KNOWN_Y));
        for c in [s.title, s.title_tick, s.artist, s.album, s.knowledge] {
            assert!(hue_gap(c, s.t) <= 2.0, "{c:?}");
        }
        assert!(hue_gap(s.known, s.hand_low) <= 2.0);
    }

    #[test]
    fn no_palette_is_the_brand_through_the_rule() {
        let none = derive(None);
        assert_eq!(none, derive(Some(&Colors::default())));
        assert!(close(none.sky, [36, 26, 53]), "{:?}", none.sky);
        assert!(close(none.t, [225, 213, 164]), "{:?}", none.t);
        assert!(close(none.hand_low, [247, 118, 255]), "{:?}", none.hand_low);
        assert!(
            close(none.hand_high, [251, 186, 255]),
            "{:?}",
            none.hand_high
        );
    }

    #[test]
    fn missing_fields_are_skipped() {
        // Only a primary: T has nothing else and takes the hand's colour.
        let one = of(Some([236, 112, 84]), None, None);
        assert!(hue_gap(one.t, one.hand_low) <= 2.0);
        assert!((luma(one.hand_high) - HAND_Y_NEAR).abs() <= 1.0);
        // Only a dark ground: no hand colour, neutral T and hand.
        let ground = derive(Some(&colours([None, None, None, Some([14, 30, 36])])));
        assert_eq!(spread(ground.t), 0.0);
        assert_eq!(spread(ground.hand_low), 0.0);
        // Only on_dark without colour enough: T is it at T's brightness, its spread not raised.
        let pale = of(None, None, Some([250, 244, 236]));
        assert!(
            spread(pale.t) <= 14.0 && spread(pale.t) > 0.0,
            "{:?}",
            pale.t
        );
        assert!((luma(pale.t) - T_Y).abs() <= 1.0);
    }

    #[test]
    fn noise_is_not_colour() {
        let grey = |c| spread(of(Some(c), None, None).hand_low) == 0.0;
        assert!(grey([30, 23, 23]), "spread 7");
        assert!(!grey([31, 23, 23]), "spread 8");
    }

    #[test]
    fn a_black_and_white_cover_stays_grey() {
        let s = derive(Some(&colours([
            Some([20, 20, 22]),
            Some([230, 230, 228]),
            Some([236, 236, 234]),
            Some([6, 5, 8]),
        ])));
        for c in roles(&s) {
            assert!(spread(c) <= 3.0, "{c:?}");
        }
    }

    #[test]
    fn the_hand_needs_colour_relative_to_its_brightness() {
        let coloured = |p| spread(of(Some(p), None, None).hand_low) > 0.0;
        assert!(coloured([231, 200, 200]));
        assert!(!coloured([230, 200, 200]));
    }

    #[test]
    fn without_primary_and_accent_the_hand_comes_from_a_light_enough_field() {
        let grey = Some([120, 120, 120]);
        let with = |light, dark| {
            derive(Some(&Colors {
                primary: grey,
                accent: grey,
                background_light: light,
                background_dark: dark,
                ..Colors::default()
            }))
        };
        assert!(spread(with(Some([200, 60, 60]), None).hand_low) > 0.0);
        // Y 40.3 counts, Y 39.3 does not.
        assert!(spread(with(None, Some([60, 35, 35])).hand_low) > 0.0);
        assert_eq!(spread(with(None, Some([59, 34, 34])).hand_low), 0.0);
    }

    #[test]
    fn t_takes_the_first_field_with_colour_and_light_enough() {
        let red = Some([255, 0, 0]);
        let blue_on_dark = Some([120, 140, 255]);
        // The accent's hue (red-grey, or the on_dark's blue when it does not pass).
        let t = |accent| of(red, Some(accent), blue_on_dark).t;
        let is_blue = |c: Rgb| hue_gap(c, [120, 140, 255]) <= 2.0;
        assert!(!is_blue(t([221, 200, 200])), "spread 0.10 passes");
        assert!(is_blue(t([220, 200, 200])), "below 0.10");
        assert!(!is_blue(t([60, 35, 35])), "Y 40.3");
        assert!(is_blue(t([59, 34, 34])), "Y 39.3");
        // The hand's own field is never T's while another passes.
        assert!(is_blue(of(None, red, blue_on_dark).t));
        // It is the field that is excluded: a second one of the same colour is T's.
        assert!(!is_blue(of(red, red, blue_on_dark).t));
    }

    #[test]
    fn the_hand_stays_lower_beside_a_near_hue() {
        let red = Some([255, 0, 0]);
        let far = of(red, Some([200, 200, 120]), None);
        assert!(
            (luma(far.hand_high) - HAND_Y_HIGH).abs() <= 1.0,
            "60 degrees"
        );
        assert_eq!(far.hand_ceiling, NO_CEILING);
        let near = of(red, Some([200, 199, 120]), None);
        assert!((luma(near.hand_high) - HAND_Y_NEAR).abs() <= 1.0);
        assert_eq!(near.hand_ceiling, LANDING_CEILING);
        let grey = derive(Some(&colours([None, None, Some([236, 236, 234]), None])));
        assert_eq!(grey.hand_ceiling, LANDING_CEILING);
    }

    #[test]
    fn the_ground_takes_its_own_colour_else_the_hands() {
        let blue = Some([48, 92, 220]);
        let sky = |dark| derive(Some(&colours([blue, None, None, Some(dark)]))).sky;
        let red = |c: Rgb| hue_gap(c, [255, 0, 0]) <= 5.0;
        assert!(red(sky([127, 100, 100])), "spread 0.25");
        assert!(!red(sky([126, 100, 100])), "below 0.25");
        assert!(red(sky([21, 5, 5])), "Y 8.4");
        assert!(!red(sky([20, 4, 4])), "Y 7.4");
        // A grey palette: the faint tint of on_dark.
        let tinted = of(None, None, Some([250, 244, 236]));
        assert!(tinted.floor_played[0] > tinted.floor_played[2]);
        // The spread is capped.
        let strong = derive(Some(&colours([blue, None, None, Some([0, 0, 200])])));
        assert!(spread(strong.floor_played) <= GROUND_SPREAD * FLOOR_PLAYED_Y + 1.0);
    }

    #[test]
    fn t_and_hand_differ_for_any_palette() {
        let mut seed = 0x2545_F491_4F6C_DD1D_u64;
        let mut next = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for _ in 0..20_000 {
            let mut field = || {
                let kind = next(20);
                let mut channel = |base: u64, n: u64| (base + next(n)).min(255) as u8;
                match kind {
                    0..=2 => None,
                    3..=5 => {
                        let g = channel(0, 248);
                        Some([0, 0, 0].map(|_| channel(u64::from(g), 8)))
                    }
                    6..=9 => Some([0, 0, 0].map(|_| channel(0, 70))),
                    _ => Some([0, 0, 0].map(|_| channel(0, 256))),
                }
            };
            let raw = Colors {
                primary: field(),
                accent: field(),
                on_dark: field(),
                background_light: field(),
                on_light: field(),
                background_dark: field(),
            };
            let s = derive(Some(&raw));
            // 8-bit channels: T is rounded twice and the hand once, half a step each.
            for hand in [s.hand(0.0), s.hand(1.0)] {
                for hand in [hand, s.landed(hand, 15.0)] {
                    let apart = (luma(s.t) - luma(hand)).abs() >= 28.5
                        || (spread(hand) > 0.0 && hue_gap(s.t, hand) >= 59.0);
                    assert!(apart, "{raw:?}: T {:?}, hand {hand:?}", s.t);
                    assert!(luma(hand) <= s.hand_ceiling + 1.0, "{raw:?}: {hand:?}");
                }
            }
        }
    }

    #[test]
    fn the_hand_follows_the_energy_within_its_range() {
        let s = derive(None);
        assert_eq!(s.hand(0.0), s.hand_low);
        assert_eq!(s.hand(1.0), s.hand_high);
        assert_eq!(s.hand(-1.0), s.hand_low);
        assert_eq!(s.hand(2.0), s.hand_high);
        assert_eq!(s.hand(f32::NAN), s.hand_low);
        assert!(luma(s.hand(0.5)) > luma(s.hand_low));
        let lifted = luma(s.landed(s.hand_low, 5.0)) - luma(s.hand_low);
        assert!((lifted - 5.0).abs() <= 1.0, "{lifted}");
    }
}
