//! Flat shapes for one draw call: discs, capsules, rectangles and polygons as triangles in one
//! vertex array, which `Renderer::batch` sends at once.
//!
//! Every vertex carries the shape it belongs to: `local` is where it lies in the shape's own axes,
//! in pixels from the shape's centre, and `shape` is the rounded box it is cut from (half width,
//! half height, corner radius). The shader works out the distance to that box's outline from the
//! interpolated `local` and covers the pixel by `0.5 - distance`, so every edge is one pixel soft
//! wherever it lies, and an edge on the pixel grid is hard. A disc is a box whose corner radius is
//! its half size; a capsule is one turned along its axis.

use crate::draw::Rect;

/// How far a shape's quad reaches past its outline, in pixels: the soft edge needs half a pixel.
pub const PAD: f32 = 1.0;

/// One corner of a triangle. Two colours, so that the track change's circle (B2) needs no other
/// layout; until then both are the same.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    /// Screen pixels from the top left.
    pub pos: [f32; 2],
    /// Pixels from the shape's centre, along its own axes.
    pub local: [f32; 2],
    /// Half width, half height and corner radius of the shape's rounded box.
    pub shape: [f32; 3],
    pub old: [u8; 4],
    pub new: [u8; 4],
}

/// The shapes of one draw call, back to front. It keeps its memory between frames.
#[derive(Debug, Default)]
pub struct Batch {
    vertices: Vec<Vertex>,
}

impl Batch {
    /// Empties it for the next frame, keeping the memory.
    pub fn clear(&mut self) {
        self.vertices.clear();
    }

    /// Three a triangle, in the order they are drawn.
    pub fn vertices(&self) -> &[Vertex] {
        &self.vertices
    }

    /// A disc; `grow` (from 0) widens the radius, for a cut-out around it.
    pub fn disc(&mut self, centre: (f32, f32), radius: f32, grow: f32, colour: [f32; 4]) {
        if !positive(radius) {
            return;
        }
        let r = radius + grow.max(0.0);
        self.rounded(centre, (1.0, 0.0), [r, r, r], bytes(colour));
    }

    /// A capsule from `a` to `b`: the stroke of a line `radius` wide on either side, round ends.
    pub fn capsule(
        &mut self,
        a: (f32, f32),
        b: (f32, f32),
        radius: f32,
        grow: f32,
        colour: [f32; 4],
    ) {
        if !positive(radius) {
            return;
        }
        let r = radius + grow.max(0.0);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = dx.hypot(dy);
        let axis = if length > 0.0 {
            (dx / length, dy / length)
        } else {
            (1.0, 0.0)
        };
        let centre = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        self.rounded(centre, axis, [length / 2.0 + r, r, r], bytes(colour));
    }

    /// A rectangle; `grow` moves its outline outwards, so its corners get that radius.
    pub fn rect(&mut self, rect: Rect, grow: f32, colour: [f32; 4]) {
        if !(positive(rect.w) && positive(rect.h)) {
            return;
        }
        let g = grow.max(0.0);
        let centre = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
        let shape = [rect.w / 2.0 + g, rect.h / 2.0 + g, g];
        self.rounded(centre, (1.0, 0.0), shape, bytes(colour));
    }

    /// The quad of a rounded box `shape` about `centre`, turned so its x axis runs along `axis`
    /// (a unit vector), `PAD` larger than the box on every side.
    fn rounded(&mut self, centre: (f32, f32), axis: (f32, f32), shape: [f32; 3], ink: [u8; 4]) {
        let (hx, hy) = (shape[0] + PAD, shape[1] + PAD);
        let corner = |lx: f32, ly: f32| Vertex {
            pos: [
                centre.0 + axis.0 * lx - axis.1 * ly,
                centre.1 + axis.1 * lx + axis.0 * ly,
            ],
            local: [lx, ly],
            shape,
            old: ink,
            new: ink,
        };
        let quad = [
            corner(-hx, -hy),
            corner(hx, -hy),
            corner(-hx, hy),
            corner(hx, hy),
        ];
        self.quad(quad);
    }

    /// Two triangles of a quad whose corners are in strip order (the third and fourth across from
    /// the first and second).
    fn quad(&mut self, [a, b, c, d]: [Vertex; 4]) {
        self.vertices.extend_from_slice(&[a, b, c, c, b, d]);
    }
}

/// Whether a size is above zero: not zero, negative or unknown (NaN).
fn positive(size: f32) -> bool {
    size > 0.0
}

/// A colour from 0 to 1 as the bytes the shader reads.
fn bytes(colour: [f32; 4]) -> [u8; 4] {
    colour.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

    /// The shader's distance from `local` to the outline of `shape`: below 0 inside.
    fn distance([x, y]: [f32; 2], [hx, hy, r]: [f32; 3]) -> f32 {
        let (qx, qy) = (x.abs() - (hx - r), y.abs() - (hy - r));
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
    }

    /// How much of the colour the screen shows at `(x, y)`, as the GPU would draw the batch: for
    /// every triangle holding the point the shader's coverage, the largest of them (an opaque
    /// colour drawn over itself stays itself).
    pub(crate) fn coverage(batch: &Batch, (x, y): (f32, f32)) -> f32 {
        let mut most = 0.0_f32;
        for t in batch.vertices().chunks_exact(3) {
            let [a, b, c] = [t[0].pos, t[1].pos, t[2].pos];
            let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            if area == 0.0 {
                continue;
            }
            let wa = ((b[0] - x) * (c[1] - y) - (b[1] - y) * (c[0] - x)) / area;
            let wb = ((c[0] - x) * (a[1] - y) - (c[1] - y) * (a[0] - x)) / area;
            let wc = 1.0 - wa - wb;
            if wa < -1e-6 || wb < -1e-6 || wc < -1e-6 {
                continue;
            }
            let local =
                [0, 1].map(|i| wa * t[0].local[i] + wb * t[1].local[i] + wc * t[2].local[i]);
            let d = distance(local, t[0].shape);
            most = most.max((0.5 - d).clamp(0.0, 1.0));
        }
        most
    }

    /// Points around `centre`, `step` apart, `reach` to every side.
    pub(crate) fn grid(centre: (f32, f32), reach: f32, step: f32) -> Vec<(f32, f32)> {
        let n = (reach / step) as i32;
        (-n..=n)
            .flat_map(|i| (-n..=n).map(move |j| (i, j)))
            .map(|(i, j)| (centre.0 + i as f32 * step, centre.1 + j as f32 * step))
            .collect()
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn a_shape_is_full_inside_and_empty_outside_its_outline() {
        let mut disc = Batch::default();
        disc.disc((100.0, 100.0), 20.0, 0.0, RED);
        assert_eq!(coverage(&disc, (100.0, 100.0)), 1.0);
        assert_eq!(coverage(&disc, (119.4, 100.0)), 1.0);
        assert!(near(coverage(&disc, (120.0, 100.0)), 0.5), "on the outline");
        assert!(near(coverage(&disc, (100.0, 79.8)), 0.3));
        assert_eq!(coverage(&disc, (120.6, 100.0)), 0.0);
        // Diagonally the outline is still a circle.
        let at = |r: f32| (100.0 + r * 0.6, 100.0 + r * 0.8);
        assert_eq!(coverage(&disc, at(19.4)), 1.0);
        assert!(near(coverage(&disc, at(20.0)), 0.5));
        assert_eq!(coverage(&disc, at(20.6)), 0.0);

        // A slanted capsule: along its axis (3, 4) / 5 and across it (-4, 3) / 5.
        let mut capsule = Batch::default();
        capsule.capsule((300.0, 300.0), (360.0, 380.0), 10.0, 0.0, RED);
        let from_middle = |along: f32, across: f32| {
            (
                330.0 + along * 0.6 - across * 0.8,
                340.0 + along * 0.8 + across * 0.6,
            )
        };
        assert_eq!(coverage(&capsule, from_middle(0.0, 0.0)), 1.0);
        assert_eq!(coverage(&capsule, from_middle(0.0, 9.4)), 1.0);
        assert!(near(coverage(&capsule, from_middle(0.0, -10.0)), 0.5));
        assert_eq!(coverage(&capsule, from_middle(0.0, 10.6)), 0.0);
        // Past an end the cap is round: half the length (50) plus the radius.
        assert_eq!(coverage(&capsule, from_middle(59.4, 0.0)), 1.0);
        assert!(near(coverage(&capsule, from_middle(-60.0, 0.0)), 0.5));
        assert_eq!(coverage(&capsule, from_middle(60.6, 0.0)), 0.0);
        assert_eq!(
            coverage(&capsule, from_middle(57.0, 9.0)),
            0.0,
            "no square cap"
        );

        let mut rect = Batch::default();
        let r = Rect {
            x: 10.0,
            y: 20.0,
            w: 30.0,
            h: 40.0,
        };
        rect.rect(r, 0.0, RED);
        assert_eq!(coverage(&rect, (25.0, 40.0)), 1.0);
        assert!(near(coverage(&rect, (10.0, 40.0)), 0.5));
        assert!(near(coverage(&rect, (40.2, 40.0)), 0.3));
        assert!(near(coverage(&rect, (25.0, 59.8)), 0.7));
        assert_eq!(coverage(&rect, (25.0, 19.4)), 0.0);
        // Its corners are square.
        assert_eq!(coverage(&rect, (10.6, 20.6)), 1.0);
    }

    #[test]
    fn a_rect_on_the_grid_is_hard_edged() {
        let mut batch = Batch::default();
        let r = Rect {
            x: 10.0,
            y: 20.0,
            w: 30.0,
            h: 40.0,
        };
        batch.rect(r, 0.0, RED);
        for px in 0..60 {
            for py in 0..80 {
                let (x, y) = (px as f32 + 0.5, py as f32 + 0.5);
                let want = if r.contains(x, y) { 1.0 } else { 0.0 };
                assert_eq!(coverage(&batch, (x, y)), want, "pixel {px}, {py}");
            }
        }
    }

    #[test]
    fn a_shape_stays_inside_its_bounds_plus_the_pad() {
        let mut batch = Batch::default();
        batch.disc((100.0, 200.0), 20.0, 0.0, RED);
        batch.capsule((300.0, 50.0), (400.0, 50.0), 6.0, 0.0, RED);
        batch.rect(
            Rect {
                x: 500.0,
                y: 60.0,
                w: 30.0,
                h: 10.0,
            },
            0.0,
            RED,
        );
        let bounds = [
            (80.0, 180.0, 120.0, 220.0),
            (294.0, 44.0, 406.0, 56.0),
            (500.0, 60.0, 530.0, 70.0),
        ];
        assert_eq!(batch.vertices().len(), bounds.len() * 6);
        for (shape, (x0, y0, x1, y1)) in batch.vertices().chunks(6).zip(bounds) {
            for v in shape {
                let [x, y] = v.pos;
                assert!(x >= x0 - PAD && x <= x1 + PAD, "{x} outside {x0}..{x1}");
                assert!(y >= y0 - PAD && y <= y1 + PAD, "{y} outside {y0}..{y1}");
            }
        }
        // And reaches as far as that: nothing of the soft edge is cut off.
        for (x0, y0, x1, y1) in bounds {
            let xs: Vec<f32> = batch.vertices().iter().map(|v| v.pos[0]).collect();
            assert!(xs.contains(&(x0 - PAD)) && xs.contains(&(x1 + PAD)));
            let ys: Vec<f32> = batch.vertices().iter().map(|v| v.pos[1]).collect();
            assert!(ys.contains(&(y0 - PAD)) && ys.contains(&(y1 + PAD)));
        }
    }

    /// The distance from `p` to the segment from `a` to `b`.
    pub(crate) fn to_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = dx * dx + dy * dy;
        let t = if length > 0.0 {
            (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / length).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
    }

    #[test]
    fn growing_only_adds_and_keeps_its_distance() {
        const GROW: f32 = 8.0;
        type Draw = fn(&mut Batch, f32);
        type Exact = fn((f32, f32)) -> f32;
        let shapes: [(&str, Draw, Exact); 3] = [
            (
                "disc",
                |b, g| b.disc((100.0, 100.0), 20.0, g, RED),
                |p| (p.0 - 100.0).hypot(p.1 - 100.0) - 20.0,
            ),
            (
                "capsule",
                |b, g| b.capsule((60.0, 80.0), (140.0, 120.0), 7.0, g, RED),
                |p| to_segment(p, (60.0, 80.0), (140.0, 120.0)) - 7.0,
            ),
            (
                "rect",
                |b, g| {
                    let r = Rect {
                        x: 70.0,
                        y: 80.0,
                        w: 60.0,
                        h: 40.0,
                    };
                    b.rect(r, g, RED)
                },
                |p| distance([p.0 - 100.0, p.1 - 100.0], [30.0, 20.0, 0.0]),
            ),
        ];
        for (name, draw, exact) in shapes {
            let mut plain = Batch::default();
            draw(&mut plain, 0.0);
            let mut grown = Batch::default();
            draw(&mut grown, GROW);
            for p in grid((100.0, 100.0), 70.0, 0.7) {
                let (before, after) = (coverage(&plain, p), coverage(&grown, p));
                assert!(after >= before, "{name} lost at {p:?}");
                // The outline where the true distance says, and the grown one `GROW` further out
                // in every direction, corners included.
                let d = exact(p);
                assert!(near(before, (0.5 - d).clamp(0.0, 1.0)), "{name} at {p:?}");
                assert!(
                    near(after, (0.5 - d + GROW).clamp(0.0, 1.0)),
                    "{name} at {p:?}"
                );
            }
        }
    }

    #[test]
    fn a_thousand_discs_are_one_array_in_their_order() {
        let mut batch = Batch::default();
        for i in 0..1_000 {
            let radius = 2.0 + (i % 13) as f32;
            let colour = [(i % 256) as f32 / 255.0, 0.5, 1.0, 1.0];
            batch.disc((i as f32 * 2.0, 100.0), radius, 0.0, colour);
        }
        let vertices = batch.vertices();
        assert_eq!(vertices.len(), 1_000 * 6);
        for (i, disc) in vertices.chunks(6).enumerate() {
            let radius = 2.0 + (i % 13) as f32;
            assert!(disc
                .iter()
                .all(|v| v.new == [(i % 256) as u8, 128, 255, 255]));
            assert!(disc.iter().all(|v| v.old == v.new), "one colour until B2");
            assert!(disc.iter().all(|v| v.shape == [radius, radius, radius]));
        }
    }

    #[test]
    fn a_colour_is_stored_as_bytes() {
        let mut batch = Batch::default();
        batch.disc((10.0, 10.0), 5.0, 0.0, [1.0, 0.0, 0.2, 0.5]);
        batch.disc((10.0, 10.0), 5.0, 0.0, [2.0, -1.0, 0.999, 0.001]);
        assert_eq!(batch.vertices()[0].new, [255, 0, 51, 128]);
        assert_eq!(batch.vertices()[6].new, [255, 0, 255, 0]);
    }

    #[test]
    fn clearing_keeps_the_memory() {
        let fill = |batch: &mut Batch| {
            for i in 0..1_000 {
                batch.disc((i as f32, 10.0), 3.0, 0.0, RED);
            }
        };
        let mut batch = Batch::default();
        fill(&mut batch);
        let at = batch.vertices().as_ptr();
        batch.clear();
        assert!(batch.vertices().is_empty());
        fill(&mut batch);
        assert_eq!(batch.vertices().as_ptr(), at, "no new memory");
    }

    #[test]
    fn nothing_is_drawn_for_no_size() {
        let mut batch = Batch::default();
        batch.disc((10.0, 10.0), 0.0, 0.0, RED);
        batch.disc((10.0, 10.0), -2.0, 3.0, RED);
        batch.disc((10.0, 10.0), f32::NAN, 0.0, RED);
        batch.capsule((10.0, 10.0), (50.0, 10.0), 0.0, 0.0, RED);
        let flat = Rect {
            x: 10.0,
            y: 10.0,
            w: 0.0,
            h: 30.0,
        };
        batch.rect(flat, 0.0, RED);
        batch.rect(
            Rect {
                w: 30.0,
                h: -1.0,
                ..flat
            },
            4.0,
            RED,
        );
        assert!(batch.vertices().is_empty());
    }

    #[test]
    fn a_negative_or_unknown_grow_is_none() {
        let mut plain = Batch::default();
        plain.disc((10.0, 10.0), 5.0, 0.0, RED);
        for grow in [-3.0, f32::NAN] {
            let mut odd = Batch::default();
            odd.disc((10.0, 10.0), 5.0, grow, RED);
            assert_eq!(odd.vertices(), plain.vertices());
        }
    }

    #[test]
    fn a_capsule_with_one_end_is_a_disc() {
        let mut capsule = Batch::default();
        capsule.capsule((50.0, 50.0), (50.0, 50.0), 12.0, 2.0, RED);
        let mut disc = Batch::default();
        disc.disc((50.0, 50.0), 12.0, 2.0, RED);
        for p in grid((50.0, 50.0), 20.0, 0.5) {
            assert_eq!(coverage(&capsule, p), coverage(&disc, p), "at {p:?}");
        }
    }
}
