//! The sky: the cover as a coarse halftone, flat round dots on the flat field above the plane. The
//! grid stands on the stage and drifts with it, so a dot keeps its colour: size and ink of every
//! dot are worked out once per cover, on the worker, and a frame only moves them.

use super::cover;
use super::empty;
use super::layout::{Layout, CENTRE, DRIFT, PLANE};
use super::wave::{Swell, REACH};
use crate::art;
use crate::batch::{Batch, Ink};
use crate::draw::{tint, WIDTH};
use crate::inks::{self, Inks};
use crate::palette::{luma, set_luma, spread};
use crate::pixels::Rgba;

type Rgb = [u8; 3];

/// From one dot to the next, and from one row to the next (the rows are staggered, so that all
/// neighbours are equally far).
const PITCH: f32 = 36.0;
const ROW: f32 = PITCH * 0.866;
/// How far the lowest row lies above the plane.
const LIFT: f32 = 10.0;
/// The radius of the darkest and of the brightest place, and the curve between them.
const R_MIN: f32 = 2.0;
const R_MAX: f32 = 14.0;
const CURVE: f32 = 1.15;
/// The least radius where the cover has colour, so that a dark coloured shape stays filled: its
/// spread per brightness and its brightness are above these.
const R_FILLED: f32 = 7.5;
const FILLED_SPREAD: f32 = 0.35;
const FILLED_Y: f32 = 24.0;
/// The radius of every dot without a cover.
const R_REST: f32 = 3.2;
/// The cover is read in this many samples a side.
const SAMPLES: u32 = 96;
/// The shares of the visible part that count as darkest and brightest.
const DARKEST: f32 = 0.02;
const BRIGHTEST: f32 = 0.98;

/// One dot: where it lies while the stage is at rest, its radius and which ink it has.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Dot {
    x: f32,
    y: f32,
    radius: f32,
    tone: usize,
}

/// What of the sleeve a dot lies on.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Zone {
    Field,
    Wedge,
    Letter,
}

/// What each dot of the sleeve's sky lies on: worked out once, on the worker; its colours are the
/// scene's and come later.
#[derive(Debug, Clone, PartialEq)]
pub struct Zones(Vec<Zone>);

impl Zones {
    /// For a sleeve with these initials: their picture and how far its baseline lies below its top.
    pub fn of(initials: Option<(&Rgba, f32)>) -> Self {
        let letter = |u: f32, v: f32| {
            initials.is_some_and(|(image, ascent)| {
                let (left, baseline) = cover::INITIALS_AT;
                let x = (u * cover::SIDE - left).floor();
                let y = (v * cover::SIDE - (baseline - ascent)).floor();
                let (w, h) = (image.width as f32, image.height as f32);
                let inside = x >= 0.0 && y >= 0.0 && x < w && y < h;
                inside && image.data[(y as usize * image.width as usize + x as usize) * 4 + 3] > 127
            })
        };
        let zones = grid().map(|(x, y)| {
            let (u, v) = place(x, y);
            if letter(u, v) {
                Zone::Letter
            } else if 1.0 - v <= cover::WEDGE * u {
                Zone::Wedge
            } else {
                Zone::Field
            }
        });
        Self(zones.collect())
    }
}

/// On which side of the track change's circle dots show. The sleeve's dots have other sizes in
/// other colours, so in a circle each side has dots of its own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Side {
    Both,
    Old,
    New,
}

impl Side {
    fn ink(self, colour: Rgb) -> Ink {
        let (seen, clear) = (tint(colour, 1.0), tint(colour, 0.0));
        Ink {
            old: if self == Self::New { clear } else { seen },
            new: if self == Self::Old { clear } else { seen },
        }
    }
}

/// The dots of one cover.
#[derive(Debug, Clone, PartialEq)]
pub struct Sky {
    dots: Vec<Dot>,
    inks: [Rgb; 3],
}

impl Sky {
    /// The sky of `cover`, which fills the width and lies centred on the sky.
    pub fn of(cover: &Rgba) -> Self {
        let small = art::downscale(cover, SAMPLES);
        let n = small.width as usize;
        let pixels: Vec<Rgb> = small
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&[r, g, b, _]| [r, g, b])
            .collect();
        // Contrast and inks come from the rows that show.
        let hidden = (n as f32 * (1.0 - PLANE / WIDTH as f32) / 2.0) as usize;
        let visible = &pixels[hidden * n..(n - hidden) * n];
        let inks = Inks::of(visible);
        let mut bright: Vec<f32> = visible.iter().map(|&c| luma(c)).collect();
        bright.sort_unstable_by(f32::total_cmp);
        let share = |q: f32| bright[(bright.len() as f32 * q) as usize];
        let (low, high) = (share(DARKEST), share(BRIGHTEST));
        let sample = |share: f32| ((share * n as f32) as usize).min(n - 1);
        let dots = grid().map(|(x, y)| {
            let (u, v) = place(x, y);
            let colour = pixels[sample(v) * n + sample(u)];
            let light = (luma(colour) - low) / (high - low).max(1.0);
            Dot {
                x,
                y,
                radius: radius(colour, light),
                tone: inks.nearest(colour),
            }
        });
        Self {
            dots: dots.collect(),
            inks: inks.colours,
        }
    }

    /// The sky of the sleeve whose dots lie on `zones`, in the colours of its field, wedge and
    /// letters.
    pub fn sleeve(zones: &Zones, colours: [Rgb; 3]) -> Self {
        let [field, wedge, letters] = colours;
        // Without letters the wedge is the lightest part.
        let lettered = zones.0.contains(&Zone::Letter);
        let dots = grid().zip(&zones.0).map(|((x, y), zone)| {
            let (colour, light, tone) = match zone {
                Zone::Field => (field, 0.0, 0),
                Zone::Wedge => (wedge, 1.0, if lettered { 1 } else { 2 }),
                Zone::Letter => (letters, 1.0, 2),
            };
            Dot {
                x,
                y,
                radius: radius(colour, light),
                tone,
            }
        });
        Self {
            dots: dots.collect(),
            inks: if lettered {
                [
                    inks::set(field, 0),
                    inks::set(wedge, 1),
                    inks::set(letters, 2),
                ]
            } else {
                [
                    inks::set(field, 0),
                    inks::set(field, 1),
                    inks::set(wedge, 2),
                ]
            },
        }
    }

    /// The sky without a cover: every dot small, in one ink.
    pub fn resting(ink: Rgb) -> Self {
        let dots = grid().map(|(x, y)| Dot {
            x,
            y,
            radius: R_REST,
            tone: 0,
        });
        Self {
            dots: dots.collect(),
            inks: [ink; 3],
        }
    }

    /// Puts the resting dots into `batch` at the share `grow` of their radii, grown where the slow
    /// ring of radius `ring` stands; those farther than `front` from the figure's axis on the plane
    /// are not open yet.
    pub fn draw_ring(
        &self,
        batch: &mut Batch,
        layout: Layout,
        ring: Option<f32>,
        front: f32,
        grow: f32,
    ) {
        if grow <= 0.0 {
            return;
        }
        let centre = (layout.x(CENTRE), layout.plane());
        for dot in &self.dots {
            let at = (dot.x + layout.dx, dot.y + layout.dy);
            if (at.0 - centre.0).hypot(at.1 - centre.1) > front {
                continue;
            }
            let grown = ring.map_or(0.0, |ring| {
                empty::swell((at.0 - centre.0).hypot(at.1 - centre.1), ring)
            });
            let radius = (dot.radius + grown) * grow;
            batch.disc(at, radius, 0.0, tint(self.inks[dot.tone], 1.0));
        }
    }

    /// Puts the dots into `batch`, as the waves and the inhale of `swell` shape them, at the share
    /// `grow` of their radii, for one side of the circle or both.
    pub fn draw(&self, batch: &mut Batch, layout: Layout, swell: &Swell, grow: f32, side: Side) {
        if grow <= 0.0 {
            return;
        }
        let inks = self.inks.map(|ink| side.ink(ink));
        let calm = swell.calm();
        for dot in &self.dots {
            let centre = (dot.x + layout.dx, dot.y + layout.dy);
            let (radius, lift) = if calm {
                (dot.radius, 0.0)
            } else {
                swell.dot((dot.x, dot.y), dot.radius)
            };
            let ink = if lift > 0.0 {
                let ink = self.inks[dot.tone];
                side.ink(set_luma(ink, luma(ink) + lift))
            } else {
                inks[dot.tone]
            };
            batch.disc(centre, radius * grow, 0.0, ink);
        }
    }
}

/// The dots' places at rest, as many as may show at any drift.
fn grid() -> impl Iterator<Item = (f32, f32)> {
    let side = DRIFT.0 + REACH;
    let rows = ((PLANE - LIFT + DRIFT.1 + REACH) / ROW).ceil() as i32;
    (0..rows).flat_map(move |row| {
        let shift = if row % 2 == 1 { PITCH / 2.0 } else { 0.0 };
        let column = move |x: f32| ((x - shift) / PITCH).ceil() as i32;
        (column(-side)..column(WIDTH as f32 + side)).map(move |column| {
            (
                column as f32 * PITCH + shift,
                PLANE - LIFT - row as f32 * ROW,
            )
        })
    })
}

/// Where on the cover a place of the sky lies, 0 to 1 in both directions; beyond its edge, on it.
fn place(x: f32, y: f32) -> (f32, f32) {
    let width = WIDTH as f32;
    let share = |v: f32| (v / width).clamp(0.0, 1.0);
    (share(x), share(y + (width - PLANE) / 2.0))
}

/// The radius of a dot of `colour` whose brightness is `light` of the way from the cover's darkest
/// to its brightest.
fn radius(colour: Rgb, light: f32) -> f32 {
    let radius = R_MIN + (R_MAX - R_MIN) * light.clamp(0.0, 1.0).powf(CURVE);
    let y = luma(colour);
    if y > FILLED_Y && spread(colour) > FILLED_SPREAD * y {
        radius.max(R_FILLED)
    } else {
        radius
    }
}

#[cfg(test)]
mod tests {
    use super::super::wave::LIT_Y;
    use super::*;

    const REST: Layout = Layout { dx: 0.0, dy: 0.0 };
    const DRIFTS: [(f32, f32); 5] = [
        (0.0, 0.0),
        (-DRIFT.0, -DRIFT.1),
        (-DRIFT.0, DRIFT.1),
        (DRIFT.0, -DRIFT.1),
        (DRIFT.0, DRIFT.1),
    ];

    /// A picture of `w` x `h` whose pixel at the share (u, v) is `paint(u, v)`.
    fn picture(w: u32, h: u32, paint: impl Fn(f32, f32) -> Rgb) -> Rgba {
        let mut data = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let (u, v) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
                let [r, g, b] = paint(u, v);
                data.extend([r, g, b, 255]);
            }
        }
        Rgba {
            width: w,
            height: h,
            data,
        }
    }

    fn square(paint: impl Fn(f32, f32) -> Rgb) -> Rgba {
        picture(192, 192, paint)
    }

    /// The dot nearest to a place.
    fn at(sky: &Sky, x: f32, y: f32) -> Dot {
        let far = |d: &Dot| (d.x - x).hypot(d.y - y);
        *sky.dots
            .iter()
            .min_by(|a, b| far(a).total_cmp(&far(b)))
            .unwrap()
    }

    #[test]
    fn the_resting_dots_are_small_and_grow_only_on_the_ring() {
        let sky = Sky::resting([40, 28, 62]);
        assert!(sky.dots.iter().all(|d| d.radius == R_REST));
        let widest = |ring| {
            let mut batch = Batch::default();
            sky.draw_ring(&mut batch, REST, ring, f32::INFINITY, 1.0);
            batch
                .vertices()
                .iter()
                .fold(0.0_f32, |m, v| m.max(v.shape[0]))
        };
        assert!((widest(None) - R_REST).abs() < 1e-3);
        assert!(widest(Some(300.0)) > R_REST + 2.0);
    }

    #[test]
    fn a_dot_on_the_ring_is_grown_where_the_drifted_stage_has_it() {
        use crate::batch::tests::top;
        let sky = Sky::resting([40, 28, 62]);
        for (dx, dy) in [(32.0, 12.0), (-32.0, -12.0)] {
            let layout = Layout { dx, dy };
            for dot in sky.dots.iter().step_by(97) {
                let at = (dot.x + dx, dot.y + dy);
                let ring = (at.0 - layout.x(CENTRE)).hypot(at.1 - layout.plane());
                // Just inside its edge with the ring's whole growth, and only then.
                let probe = (at.0 + dot.radius + 3.5, at.1);
                let mut batch = Batch::default();
                sky.draw_ring(&mut batch, layout, Some(ring + 0.01), f32::INFINITY, 1.0);
                assert!(top(&batch, probe).is_some(), "{at:?}");
                batch.clear();
                sky.draw_ring(&mut batch, layout, None, f32::INFINITY, 1.0);
                assert!(top(&batch, probe).is_none(), "{at:?}");
            }
        }
    }

    #[test]
    fn the_dots_cover_the_screen_at_every_drift() {
        let sky = Sky::of(&square(|_, _| [90; 3]));
        // Asked first: with far too many dots the search below would take minutes.
        assert!(sky.dots.len() < 1200, "{} dots", sky.dots.len());
        // In a staggered grid no place is farther than this from a dot's centre.
        let gap = PITCH / 3.0_f32.sqrt() + 0.01;
        for (dx, dy) in DRIFTS {
            let layout = Layout { dx, dy };
            let mut y = 0.0;
            while y <= layout.plane() - LIFT {
                for x in (0..=WIDTH).step_by(16) {
                    let x = x as f32;
                    let dot = at(&sky, x - dx, y - dy);
                    let far = (dot.x + dx - x).hypot(dot.y + dy - y);
                    assert!(far <= gap, "{x}, {y} at drift {dx}, {dy}: {far}");
                }
                y += 7.0;
            }
        }
    }

    #[test]
    fn a_dot_grown_by_a_wave_is_missing_nowhere() {
        // Where a row or column would still reach into the screen, it is there.
        let sky = Sky::of(&square(|_, _| [90; 3]));
        let most = |pick: fn(&Dot) -> f32| sky.dots.iter().map(pick).fold(f32::MIN, f32::max);
        assert!(most(|d| -d.y) + ROW >= DRIFT.1 + REACH);
        for row in 0..2 {
            let y = PLANE - LIFT - row as f32 * ROW;
            let xs = sky.dots.iter().filter(|d| (d.y - y).abs() < 1.0);
            let (low, high) = xs.fold((f32::MAX, f32::MIN), |(low, high), d| {
                (low.min(d.x), high.max(d.x))
            });
            assert!(low - PITCH <= -DRIFT.0 - REACH, "row {row} begins at {low}");
            let right = WIDTH as f32 + DRIFT.0 + REACH;
            assert!(high + PITCH >= right, "row {row} ends at {high}");
        }
    }

    #[test]
    fn no_dot_is_kept_that_never_shows() {
        let sky = Sky::of(&square(|_, _| [90; 3]));
        for dot in &sky.dots {
            assert!(dot.y + DRIFT.1 + REACH > 0.0, "{dot:?}");
            assert!(dot.x + DRIFT.0 + REACH > 0.0, "{dot:?}");
            assert!(dot.x - DRIFT.0 - REACH < WIDTH as f32, "{dot:?}");
        }
    }

    #[test]
    fn rows_are_staggered_and_start_above_the_plane() {
        let sky = Sky::of(&square(|_, _| [90; 3]));
        let lowest = sky.dots.iter().map(|d| d.y).fold(f32::MIN, f32::max);
        assert_eq!(lowest, PLANE - LIFT);
        // The lowest row has a dot at the screen's left edge, the next one half a step in.
        assert_eq!(at(&sky, 0.0, lowest).x, 0.0);
        let first = at(&sky, 960.0, lowest);
        let above = at(&sky, first.x + PITCH / 2.0, lowest - ROW);
        assert!((above.x - first.x - PITCH / 2.0).abs() < 0.01);
        assert!((first.y - above.y - ROW).abs() < 0.01);
        let beside = at(&sky, first.x + PITCH, lowest);
        assert!((beside.x - first.x - PITCH).abs() < 0.01 && beside.y == lowest);
    }

    #[test]
    fn brighter_is_larger() {
        let sky = Sky::of(&square(|u, _| [(u * 255.0) as u8; 3]));
        let radius = |x| at(&sky, x, 300.0).radius;
        let radii: Vec<f32> = [10.0, 400.0, 800.0, 1200.0, 1600.0, 1910.0]
            .map(radius)
            .into();
        assert!(radii.windows(2).all(|r| r[0] < r[1]), "{radii:?}");
        assert!((radii[0] - R_MIN).abs() < 0.1 && (radii[5] - R_MAX).abs() < 0.1);
        // Half way up the curve bends below the straight line.
        let half = radius(960.0);
        assert!(half < (R_MIN + R_MAX) / 2.0 && half > 6.5, "{half}");
        // The ink goes from the darkest to the lightest.
        assert_eq!(at(&sky, 10.0, 300.0).tone, 0);
        assert_eq!(at(&sky, 1910.0, 300.0).tone, 2);
    }

    #[test]
    fn a_dark_coloured_area_stays_filled() {
        let half = |dark: Rgb| {
            let sky = Sky::of(&square(|u, _| if u < 0.5 { dark } else { [255; 3] }));
            at(&sky, 300.0, 300.0).radius
        };
        assert_eq!(half([90, 20, 20]), R_FILLED);
        // A pale colour too: its spread is well below its brightness.
        assert_eq!(half([90, 60, 60]), R_FILLED);
        assert_eq!(half([40, 40, 40]), R_MIN);
        // Too dark to be a colour, and too near to grey.
        assert_eq!(half([40, 4, 4]), R_MIN);
        // Its brightness is the bound itself, to the last bit.
        assert_eq!(luma([89, 7, 1]), FILLED_Y);
        assert_eq!(half([89, 7, 1]), R_MIN);
        assert_eq!(half([50, 40, 40]), R_MIN);
    }

    #[test]
    fn only_the_visible_part_counts() {
        let middle = |v: f32| v > 0.33 && v < 0.67;
        let ramp = |u: f32| [60 + (u * 100.0) as u8; 3];
        let plain = Sky::of(&square(|u, _| ramp(u)));
        let hidden = Sky::of(&square(|u, v| match middle(v) {
            true => ramp(u),
            false if v < 0.5 => [0, 0, 255],
            false => [255; 3],
        }));
        let (a, b) = (at(&plain, 900.0, 300.0), at(&hidden, 900.0, 300.0));
        assert_eq!((a, plain.inks), (b, hidden.inks));
    }

    #[test]
    fn the_cover_lies_centred_on_the_sky() {
        // A bright square in the cover's middle shows in the middle of the sky.
        let near = |a: f32| (a - 0.5).abs() < 0.05;
        let sky = Sky::of(&square(|u, v| {
            if near(u) && near(v) {
                [255; 3]
            } else {
                [20; 3]
            }
        }));
        let large: Vec<&Dot> = sky.dots.iter().filter(|d| d.radius > 10.0).collect();
        let n = large.len() as f32;
        assert!(n > 8.0);
        let mean = |pick: fn(&Dot) -> f32| large.iter().map(|d| pick(d)).sum::<f32>() / n;
        assert!((mean(|d| d.x) - WIDTH as f32 / 2.0).abs() < PITCH / 2.0);
        assert!((mean(|d| d.y) - PLANE / 2.0).abs() < ROW / 2.0);
    }

    #[test]
    fn beyond_the_cover_its_edge_goes_on() {
        let sky = Sky::of(&square(|u, _| match u {
            u if u < 0.02 => [255, 0, 0],
            u if u > 0.98 => [0, 0, 255],
            _ => [255; 3],
        }));
        let y = PLANE - LIFT;
        let (left, inner) = (at(&sky, -40.0, y), at(&sky, 960.0, y));
        let right = at(&sky, WIDTH as f32 + 40.0, y);
        assert!(left.x < 0.0 && right.x > WIDTH as f32);
        assert!(left.tone != inner.tone && right.tone != inner.tone && left.tone != right.tone);
    }

    #[test]
    fn the_same_cover_gives_the_same_sky() {
        let cover = square(|u, v| [(u * 250.0) as u8, (v * 250.0) as u8, 80]);
        assert_eq!(Sky::of(&cover), Sky::of(&cover));
    }

    #[test]
    fn small_and_oblong_covers_are_read_inside() {
        for (w, h) in [(1, 1), (2, 3), (40, 40), (300, 120), (120, 300)] {
            let sky = Sky::of(&picture(w, h, |u, _| [(u * 200.0) as u8; 3]));
            let sizes = R_MIN..=R_MAX;
            assert!(
                sky.dots.iter().all(|d| sizes.contains(&d.radius)),
                "{w} x {h}"
            );
        }
    }

    #[test]
    fn a_cover_of_one_colour_gives_even_dots() {
        for (colour, radius) in [
            ([128; 3], R_MIN),
            ([0; 3], R_MIN),
            ([200, 60, 60], R_FILLED),
        ] {
            let sky = Sky::of(&square(|_, _| colour));
            assert!(sky.dots.iter().all(|d| d.radius == radius), "{colour:?}");
        }
    }

    /// The sleeve's dots in `field` and `wedge`, without letters.
    fn sleeve(field: Rgb, wedge: Rgb) -> Sky {
        Sky::sleeve(&Zones::of(None), [field, wedge, [0; 3]])
    }

    /// Letters as one white block of 100 x 200 px, as high above the baseline as it is tall.
    fn block() -> Rgba {
        picture(100, 200, |_, _| [255; 3])
    }

    #[test]
    fn the_dots_under_a_letter_take_the_letters_tone() {
        let (field, wedge, letters) = ([62; 3], [90; 3], [218; 3]);
        let sky = Sky::sleeve(&Zones::of(Some((&block(), 200.0))), [field, wedge, letters]);
        // Where the block lies on the sky: the sleeve fills the width and lies centred on it.
        let scale = WIDTH as f32 / cover::SIDE;
        let (left, base) = cover::INITIALS_AT;
        let on = |x: f32, y: f32| (x * scale, y * scale - (WIDTH as f32 - PLANE) / 2.0);
        let (near, low) = (on(left, base - 200.0), on(left + 100.0, base));
        let mut seen = 0;
        for dot in &sky.dots {
            let inside = dot.x > near.0 + PITCH
                && dot.x < low.0 - PITCH
                && dot.y > near.1 + PITCH
                && dot.y < low.1 - PITCH;
            let outside = dot.x < near.0 - PITCH || dot.x > low.0 + PITCH;
            if inside {
                seen += 1;
                assert_eq!((dot.radius, dot.tone), (R_MAX, 2), "{dot:?}");
            } else if outside {
                assert_ne!(dot.tone, 2, "{dot:?}");
            }
        }
        assert!(seen > 10, "{seen}");
        assert_eq!(
            sky.inks,
            [
                inks::set(field, 0),
                inks::set(wedge, 1),
                inks::set(letters, 2)
            ]
        );
        // The wedge keeps its large dots.
        let right = at(&sky, 1800.0, 560.0);
        assert_eq!((right.radius, right.tone), (R_MAX, 1));
    }

    #[test]
    fn a_letter_s_clear_pixels_leave_the_field() {
        let mut clear = block();
        clear
            .data
            .iter_mut()
            .skip(3)
            .step_by(4)
            .for_each(|a| *a = 0);
        assert!(Zones::of(Some((&clear, 200.0))) == Zones::of(None));
    }

    #[test]
    fn the_dots_grow_with_their_share() {
        let sky = red();
        let widest = |grow| {
            let mut batch = Batch::default();
            sky.draw(&mut batch, REST, &Swell::new(), grow, Side::Both);
            batch.vertices().iter().map(|v| v.shape[0]).reduce(f32::max)
        };
        assert_eq!(widest(0.0), None);
        assert_eq!(widest(0.5), Some(R_FILLED / 2.0));
        assert_eq!(widest(1.0), Some(R_FILLED));
    }

    #[test]
    fn a_side_s_dots_are_clear_on_the_other_one() {
        let sky = red();
        let [r, g, b] = sky.inks[at(&sky, 300.0, 300.0).tone];
        let (seen, clear) = ([r, g, b, 255], [r, g, b, 0]);
        for (side, inks) in [
            (Side::Both, (seen, seen)),
            (Side::Old, (seen, clear)),
            (Side::New, (clear, seen)),
        ] {
            let mut batch = Batch::default();
            sky.draw(&mut batch, REST, &Swell::new(), 1.0, side);
            assert!(!batch.vertices().is_empty());
            assert!(batch.vertices().iter().all(|v| (v.old, v.new) == inks));
        }
    }

    #[test]
    fn the_sleeve_has_small_dots_and_a_wedge_of_large_ones() {
        let (field, wedge) = ([62; 3], [90; 3]);
        let sky = sleeve(field, wedge);
        let (left, right) = (at(&sky, 200.0, 560.0), at(&sky, 1800.0, 560.0));
        assert_eq!((left.radius, left.tone), (R_MIN, 0));
        assert_eq!((right.radius, right.tone), (R_MAX, 2));
        assert_eq!(
            sky.inks,
            [
                inks::set(field, 0),
                inks::set(field, 1),
                inks::set(wedge, 2)
            ]
        );
        // It rises to the right: the same height is field on the left and wedge on the right.
        let row = |x| at(&sky, x, 300.0).tone;
        assert_eq!((row(900.0), row(1850.0)), (0, 2));
        // A coloured field stays filled.
        assert_eq!(
            at(&sleeve([120, 40, 40], wedge), 200.0, 560.0).radius,
            R_FILLED
        );
    }

    #[test]
    fn the_sleeve_s_dots_are_those_of_a_picture_of_it() {
        let (field, wedge) = ([62; 3], [90; 3]);
        // At the size the cover is read in, so that no sample lies on both sides of the edge.
        let drawn = Sky::of(&picture(SAMPLES, SAMPLES, |u, v| {
            if 1.0 - v <= cover::WEDGE * u {
                wedge
            } else {
                field
            }
        }));
        let sleeve = sleeve(field, wedge);
        let pairs = drawn.dots.iter().zip(&sleeve.dots);
        let other = pairs.filter(|(a, b)| a.radius != b.radius).count();
        // Only dots on the edge itself may fall to the other side by the width of a sample.
        assert!(other * 50 < sleeve.dots.len(), "{other} differ");
    }

    #[test]
    fn a_dot_lies_on_a_letter_where_its_picture_is_opaque() {
        let ascent = 200.0;
        let (left, top) = (cover::INITIALS_AT.0, cover::INITIALS_AT.1 - ascent);
        // Each dot's pixel in the picture.
        let pixels: Vec<(i32, i32)> = grid()
            .map(|(x, y)| place(x, y))
            .map(|(u, v)| (u * cover::SIDE - left, v * cover::SIDE - top))
            .map(|(x, y)| (x.floor() as i32, y.floor() as i32))
            .collect();
        // The picture ends right before the pixels of some dots, on both sides.
        let next = |from: i32, of: fn(&(i32, i32)) -> i32| {
            pixels.iter().map(of).filter(|v| *v > from).min().unwrap()
        };
        let (w, h) = (next(200, |p| p.0), next(150, |p| p.1));
        // The first column is opaque: past the right end the next row's would count.
        let opaque = |x: i32, y: i32| x == 0 || (x / 20 + y / 20) % 2 == 0;
        let image = Rgba {
            width: w as u32,
            height: h as u32,
            data: (0..w * h)
                .flat_map(|i| [0, 0, 0, if opaque(i % w, i / w) { 128 } else { 127 }])
                .collect(),
        };
        let zones = Zones::of(Some((&image, ascent)));
        let mut letters = 0;
        for (&(x, y), zone) in pixels.iter().zip(&zones.0) {
            let inside = (0..w).contains(&x) && (0..h).contains(&y);
            let letter = inside && opaque(x, y);
            assert_eq!(*zone == Zone::Letter, letter, "{x}, {y} of {w}, {h}");
            letters += usize::from(letter);
        }
        assert!(letters > 50, "{letters}");
    }

    /// A swell with one wave of `strength` from `x` on the plane, `age` seconds old.
    fn swell(x: f32, age: f32, strength: f32) -> Swell {
        use super::super::wave::tests::beat;
        let mut swell = Swell::new();
        swell.step(
            0.0,
            Some(&beat(1, 0.0, strength, None)),
            Some((x, 0.0)),
            1.0,
        );
        swell.step(age, Some(&beat(1, age, strength, None)), None, 1.0);
        swell
    }

    /// The colour on top `off` px right of the centre of `dot`, drawn at `layout` with `swell`.
    fn edge(sky: &Sky, swell: &Swell, layout: Layout, dot: Dot, off: f32) -> Option<[u8; 4]> {
        use crate::batch::tests::top;
        let mut batch = Batch::default();
        sky.draw(&mut batch, layout, swell, 1.0, Side::Both);
        top(&batch, (dot.x + layout.dx + off, dot.y + layout.dy))
    }

    fn red() -> Sky {
        Sky::of(&square(|_, _| [200, 60, 60]))
    }

    #[test]
    fn a_wave_grows_and_lights_the_dots_in_its_ring() {
        let sky = red();
        let dot = at(&sky, 1210.0, PLANE - LIFT);
        let d = (dot.x - 960.0).hypot(dot.y - PLANE);
        // The front 50 px past the dot.
        let swell = swell(960.0, (d + 50.0) / 1150.0, 1.0);
        let [r, g, b] = sky.inks[dot.tone];
        let lit = set_luma([r, g, b], luma([r, g, b]) + LIT_Y);
        let ring = edge(&sky, &swell, REST, dot, R_FILLED + 2.0);
        assert_eq!(ring, Some([lit[0], lit[1], lit[2], 255]));
        // A dot far from the ring stays as it was, in its own ink.
        let far = at(&sky, 200.0, 100.0);
        assert_eq!(edge(&sky, &swell, REST, far, R_FILLED + 1.0), None);
        assert_eq!(edge(&sky, &swell, REST, far, 0.0), Some([r, g, b, 255]));
    }

    #[test]
    fn the_trough_thins_the_dots_behind_the_ring() {
        let sky = red();
        let dot = at(&sky, 1210.0, PLANE - LIFT);
        let d = (dot.x - 960.0).hypot(dot.y - PLANE);
        let swell = swell(960.0, (d + 115.0 + 60.0) / 1150.0, 1.0);
        assert_eq!(edge(&sky, &swell, REST, dot, R_FILLED - 0.5), None);
        assert!(edge(&sky, &swell, REST, dot, 0.0).is_some());
    }

    #[test]
    fn the_dots_inhale_before_the_beat() {
        use super::super::wave::tests::beat;
        let sky = red();
        let mut swell = Swell::new();
        swell.step(0.0, Some(&beat(1, 0.5, 1.0, Some((0.0, 1.0)))), None, 1.0);
        let r = R_FILLED * (1.0 - swell.inhale());
        let dot = at(&sky, 300.0, 300.0);
        assert!(r < R_FILLED - 1.0);
        assert!(edge(&sky, &swell, REST, dot, r - 0.5).is_some());
        assert_eq!(edge(&sky, &swell, REST, dot, r + 0.5), None);
    }

    #[test]
    fn no_dot_grows_past_reach() {
        use super::super::wave::tests::beat;
        let sky = Sky::of(&square(|_, _| [255; 3]));
        let dot = at(&sky, 1210.0, PLANE - LIFT);
        let d = (dot.x - 960.0).hypot(dot.y - PLANE);
        let mut swell = Swell::new();
        for _ in 0..3 {
            swell.step(0.0, Some(&beat(1, 0.0, 1.0, None)), Some((960.0, 0.0)), 1.0);
        }
        swell.step(d / 1150.0 + 0.01, Some(&beat(1, 0.1, 1.0, None)), None, 1.0);
        assert!(edge(&sky, &swell, REST, dot, REACH - 0.5).is_some());
        assert_eq!(edge(&sky, &swell, REST, dot, REACH + 0.5), None);
    }

    #[test]
    fn the_waves_move_with_the_stage() {
        let sky = red();
        let dot = at(&sky, 1210.0, PLANE - LIFT);
        let d = (dot.x - 960.0).hypot(dot.y - PLANE);
        let swell = swell(960.0, (d + 50.0) / 1150.0, 1.0);
        let drift = Layout { dx: 11.0, dy: -7.0 };
        assert!(edge(&sky, &swell, drift, dot, R_FILLED + 2.0).is_some());
    }

    #[test]
    fn the_sky_moves_with_the_stage() {
        use crate::batch::tests::top;
        let sky = Sky::of(&square(|_, _| [200, 60, 60]));
        let dot = at(&sky, 900.0, 300.0);
        let mut batch = Batch::default();
        let layout = Layout { dx: 11.0, dy: -7.0 };
        sky.draw(&mut batch, layout, &Swell::new(), 1.0, Side::Both);
        let [r, g, b] = sky.inks[dot.tone];
        let there = (dot.x + layout.dx, dot.y + layout.dy);
        assert_eq!(top(&batch, there), Some([r, g, b, 255]));
        assert_eq!(
            top(&batch, (there.0 + dot.radius - 1.0, there.1)),
            Some([r, g, b, 255])
        );
        assert_eq!(top(&batch, (there.0 + dot.radius + 1.0, there.1)), None);
        // One disc a dot.
        assert_eq!(batch.vertices().len(), sky.dots.len() * 6);
        let mut rest = Batch::default();
        sky.draw(&mut rest, REST, &Swell::new(), 1.0, Side::Both);
        assert_ne!(rest.vertices()[0].pos, batch.vertices()[0].pos);
    }

    #[test]
    fn the_front_leaves_out_the_dots_beyond_it() {
        let sky = Sky::resting([40, 28, 62]);
        let discs = |front: f32| {
            let mut batch = Batch::default();
            sky.draw_ring(&mut batch, REST, None, front, 1.0);
            batch.vertices().len()
        };
        let (none, some, all) = (discs(0.0), discs(300.0), discs(f32::INFINITY));
        assert_eq!(none, 0);
        assert!(0 < some && some < all, "{some} of {all}");
        assert_eq!(all, discs(4000.0));
    }

    #[test]
    fn only_the_dots_inside_the_front_are_open() {
        let sky = Sky::resting([200, 200, 200]);
        let centre = (REST.x(CENTRE), REST.plane());
        let front = 500.0;
        let inside = sky
            .dots
            .iter()
            .filter(|d| (d.x - centre.0).hypot(d.y - centre.1) <= front)
            .count();
        let drawn = |front: f32| {
            let mut batch = Batch::default();
            sky.draw_ring(&mut batch, REST, None, front, 1.0);
            batch.vertices().len()
        };
        assert!(inside > 0 && inside < sky.dots.len());
        assert_eq!(drawn(front) * sky.dots.len(), drawn(f32::INFINITY) * inside);
    }

    #[test]
    fn a_ring_grown_half_way_draws_its_dots_half_as_wide() {
        let sky = Sky::resting([200, 200, 200]);
        let mut drawn = Batch::default();
        sky.draw_ring(&mut drawn, REST, None, f32::INFINITY, 0.5);
        let mut half = Batch::default();
        for dot in &sky.dots {
            let ink = tint(sky.inks[dot.tone], 1.0);
            half.disc((dot.x, dot.y), dot.radius * 0.5, 0.0, ink);
        }
        assert_eq!(drawn.vertices(), half.vertices());
    }
}
