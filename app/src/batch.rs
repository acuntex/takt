//! Flat shapes for one draw call: discs, capsules, rectangles and polygons as triangles in one
//! vertex array, which `Renderer::batch` sends at once.
//!
//! Every vertex carries the shape it belongs to: `local` is where it lies in the shape's own axes,
//! in pixels from the shape's centre, and `shape` is the rounded box it is cut from (half width,
//! half height, corner radius). The shader works out the distance to that box's outline from the
//! interpolated `local` and covers the pixel by `0.5 - distance`, so every edge is one pixel soft
//! wherever it lies, and an edge on the pixel grid is hard. A disc is a box whose corner radius is
//! its half size; a capsule is one turned along its axis.

use std::f32::consts::{FRAC_PI_2, PI};

use crate::draw::Rect;

/// How far a shape's quad reaches past its outline, in pixels: the soft edge needs half a pixel.
/// Like `EDGE`, it counts the shape's own pixels: a block scaled well below 1 would narrow the
/// soft edge on the screen.
pub const PAD: f32 = 1.0;

/// The two colours of what is drawn: `old` outside the track change's [`Circle`], `new` inside it.
/// One colour is both.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ink {
    pub old: [f32; 4],
    pub new: [f32; 4],
}

impl From<[f32; 4]> for Ink {
    fn from(colour: [f32; 4]) -> Self {
        Self {
            old: colour,
            new: colour,
        }
    }
}

impl Ink {
    /// Both colours with their red, green and blue times `rgb` and their alpha times `alpha`: a
    /// veil or a fade dims inside and outside the circle alike.
    pub fn scaled(self, rgb: f32, alpha: f32) -> Self {
        let scale = |[r, g, b, a]: [f32; 4]| [r * rgb, g * rgb, b * rgb, a * alpha];
        Self {
            old: scale(self.old),
            new: scale(self.new),
        }
    }
}

/// The track change's circle, in screen pixels (not moved by a block): inside it every [`Ink`]
/// shows its new colour, outside its old one. Radius 0, the default, is no circle.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Circle {
    pub centre: (f32, f32),
    pub radius: f32,
}

impl Circle {
    /// The share of the new colour at the pixel whose centre is `(x, y)`: full half a pixel inside
    /// the outline, nothing half a pixel outside, so the edge is one pixel. A circle smaller than
    /// a pixel covers only that share of it, so radius 0 leaves everything old. This is the
    /// shaders' rule (`draw`, `circle_glsl`), written out for the tests; the app draws by theirs.
    #[cfg(test)]
    pub fn cover(self, (x, y): (f32, f32)) -> f32 {
        let distance = (x - self.centre.0).hypot(y - self.centre.1);
        (self.radius + 0.5 - distance).clamp(0.0, 1.0) * (2.0 * self.radius).clamp(0.0, 1.0)
    }
}

/// One corner of a triangle, with the two colours of its shape's [`Ink`].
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
    /// A polygon's points without repeated and collinear ones, and the corners not yet cut off
    /// while it is cut into triangles: kept, so that a polygon needs no new memory either.
    outline: Vec<(f32, f32)>,
    ring: Vec<usize>,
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
    pub fn disc(&mut self, centre: (f32, f32), radius: f32, grow: f32, ink: impl Into<Ink>) {
        if !positive(radius) {
            return;
        }
        let r = radius + grow.max(0.0);
        self.rounded(centre, (1.0, 0.0), [r, r, r], paint(ink.into()));
    }

    /// A capsule from `a` to `b`: the stroke of a line `radius` wide on either side, round ends.
    pub fn capsule(
        &mut self,
        a: (f32, f32),
        b: (f32, f32),
        radius: f32,
        grow: f32,
        ink: impl Into<Ink>,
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
        self.rounded(centre, axis, [length / 2.0 + r, r, r], paint(ink.into()));
    }

    /// The outline of the capsule from `a` to `b` (a disc when they are equal): its outer edge at
    /// `radius`, `width` wide inwards. Drawn as short capsules around the outline, whose ends lie
    /// on each other: only for an opaque colour.
    pub fn ring(
        &mut self,
        a: (f32, f32),
        b: (f32, f32),
        radius: f32,
        width: f32,
        ink: impl Into<Ink>,
    ) {
        if !(positive(radius) && positive(width)) {
            return;
        }
        let ink = ink.into();
        let half = width.min(radius) / 2.0;
        let middle = radius - half;
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = dx.hypot(dy);
        let axis = if length > 0.0 { dx.atan2(dy) } else { 0.0 };
        // Half a turn around each end, from one side to the other; the straight sides are the
        // chords between the two halves. Short enough that a chord strays less than 0.1 px.
        let steps = ((PI * middle / RING_STEP).ceil() as usize).max(4);
        let point = |centre: (f32, f32), turn: f32| {
            let angle = axis + turn;
            (
                centre.0 + middle * angle.sin(),
                centre.1 + middle * angle.cos(),
            )
        };
        let mut last = point(b, -FRAC_PI_2);
        for (centre, from) in [(b, -FRAC_PI_2), (a, FRAC_PI_2)] {
            for k in 1..=steps {
                let next = point(centre, from + PI * k as f32 / steps as f32);
                self.capsule(last, next, half, 0.0, ink);
                last = next;
            }
        }
        // Back to where it began: the straight side from `a` to `b`.
        self.capsule(last, point(b, -FRAC_PI_2), half, 0.0, ink);
    }

    /// A simple polygon in either winding; `grow` moves its outline outwards (corners round).
    /// Repeated and collinear points are dropped; fewer than three others draw nothing, and so
    /// does an outline that crosses itself into no area.
    ///
    /// Every edge gets a strip one pixel wide across it that the shader fades, between the
    /// outline moved in and out by half a pixel (mitred corners); the inside of the inner outline
    /// is cut into triangles drawn full. The strips and the inside meet without a gap or an
    /// overlap. A grown polygon adds a capsule of radius `grow` along every edge, which is
    /// exactly the outline moved out; where two of them meet at a corner, their soft ends lie on
    /// each other, so a grown polygon is only for an opaque colour. A polygon is meant to be wider
    /// than a pixel everywhere: where it is thinner (a needle's tip, a ridge squashed flat), its
    /// inner outline folds over and draws full, and twice; it does not fade like a thin disc.
    pub fn polygon(&mut self, points: &[(f32, f32)], grow: f32, ink: impl Into<Ink>) {
        let ink = ink.into();
        let mut outline = std::mem::take(&mut self.outline);
        let mut ring = std::mem::take(&mut self.ring);
        outline.clear();
        outline.extend_from_slice(points);
        drop_flat(&mut outline);
        let area = twice_area(&outline);
        if outline.len() >= 3 && area != 0.0 {
            let (turn, paint) = (area.signum(), paint(ink));
            self.fill(&outline, &mut ring, turn, paint);
            self.fringe(&outline, turn, paint);
            if grow > 0.0 {
                for (i, &a) in outline.iter().enumerate() {
                    self.capsule(a, outline[(i + 1) % outline.len()], grow, 0.0, ink);
                }
            }
        }
        self.outline = outline;
        self.ring = ring;
    }

    /// Cuts the polygon into triangles by cutting off ears: a convex corner with no other point
    /// in its triangle. A flat corner left by an earlier cut is cut off as well. `turn` is the
    /// sign of the area: a convex corner turns the same way.
    fn fill(&mut self, points: &[(f32, f32)], ring: &mut Vec<usize>, turn: f32, [old, new]: Paint) {
        ring.clear();
        ring.extend(0..points.len());
        while ring.len() >= 3 {
            let m = ring.len();
            let corner = |k: usize| {
                let [a, b, c] = [(k + m - 1) % m, k, (k + 1) % m].map(|i| ring[i]);
                (a, b, c)
            };
            let cut = (0..m).find(|&k| {
                let (a, b, c) = corner(k);
                let [pa, pb, pc] = [a, b, c].map(|i| points[i]);
                // A flat corner is cut off too: its triangle has no area here, but once the
                // outline is moved in it fills the sliver the corner would leave open.
                if flat(pa, pb, pc) {
                    return true;
                }
                let convex = cross(pa, pb, pc) * turn > 0.0;
                let empty = ring
                    .iter()
                    .filter(|&&j| j != a && j != b && j != c)
                    .all(|&j| !inside(points[j], (pa, pb, pc), turn));
                convex && empty
            });
            // Only an outline that crosses itself has no ear: what is left stays open.
            let Some(k) = cut else { break };
            let (a, b, c) = corner(k);
            let full = |i: usize| Vertex {
                pos: shifted(points, i, turn, -EDGE),
                local: [0.0, 0.0],
                shape: FULL,
                old,
                new,
            };
            self.vertices
                .extend_from_slice(&[full(a), full(b), full(c)]);
            ring.remove(k);
        }
    }

    /// The soft strip across every edge, from the outline moved in by `EDGE` to the one moved
    /// out by it: `local` runs over the distance to the edge (shifted by the half size of `FULL`),
    /// which is what the shader then measures.
    fn fringe(&mut self, points: &[(f32, f32)], turn: f32, [old, new]: Paint) {
        for i in 0..points.len() {
            let j = (i + 1) % points.len();
            let at = |k: usize, side: f32| Vertex {
                pos: shifted(points, k, turn, side),
                local: [FULL[0] + side, 0.0],
                shape: FULL,
                old,
                new,
            };
            self.quad([at(i, -EDGE), at(i, EDGE), at(j, -EDGE), at(j, EDGE)]);
        }
    }

    /// A rectangle; `grow` moves its outline outwards, so its corners get that radius.
    pub fn rect(&mut self, rect: Rect, grow: f32, ink: impl Into<Ink>) {
        if !(positive(rect.w) && positive(rect.h)) {
            return;
        }
        let g = grow.max(0.0);
        let centre = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
        let shape = [rect.w / 2.0 + g, rect.h / 2.0 + g, g];
        self.rounded(centre, (1.0, 0.0), shape, paint(ink.into()));
    }

    /// The quad of a rounded box `shape` about `centre`, turned so its x axis runs along `axis`
    /// (a unit vector), `PAD` larger than the box on every side.
    fn rounded(
        &mut self,
        centre: (f32, f32),
        axis: (f32, f32),
        shape: [f32; 3],
        [old, new]: Paint,
    ) {
        let (hx, hy) = (shape[0] + PAD, shape[1] + PAD);
        let corner = |lx: f32, ly: f32| Vertex {
            pos: [
                centre.0 + axis.0 * lx - axis.1 * ly,
                centre.1 + axis.1 * lx + axis.0 * ly,
            ],
            local: [lx, ly],
            shape,
            old,
            new,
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

/// Half the soft edge: the shader fades from full to nothing over one pixel across the outline.
/// The length of one piece of a ring's round end, in px.
const RING_STEP: f32 = 3.0;

const EDGE: f32 = 0.5;

/// The shape of a polygon's vertices: a box one pixel in half size, whose `local` (0, 0) is fully
/// inside it, and whose `local` (1 + d, 0) lies `d` from its outline.
const FULL: [f32; 3] = [1.0, 1.0, 0.0];

/// The longest mitre, in multiples of the shift: a sharper corner is cut off there.
const MITRE: f32 = 4.0;

/// Point `i` of the outline when every edge is moved `by` outwards (inwards below 0): where the
/// two moved edges meet, at most `MITRE` times `by` away.
fn shifted(points: &[(f32, f32)], i: usize, turn: f32, by: f32) -> [f32; 2] {
    let n = points.len();
    let out = |from: (f32, f32), to: (f32, f32)| {
        let length = (to.0 - from.0).hypot(to.1 - from.1);
        (
            turn * (to.1 - from.1) / length,
            -turn * (to.0 - from.0) / length,
        )
    };
    let (p, before, after) = (points[i], points[(i + n - 1) % n], points[(i + 1) % n]);
    let (a, b) = (out(before, p), out(p, after));
    // Along the bisector a + b, 1 / cos(half the turn) = sqrt(2 / (1 + a.b)) times the shift.
    let across = (1.0 + a.0 * b.0 + a.1 * b.1).max(1e-6);
    let mitre = ((a.0 + b.0) / across, (a.1 + b.1) / across);
    let scale = by * (MITRE / mitre.0.hypot(mitre.1)).min(1.0);
    [p.0 + mitre.0 * scale, p.1 + mitre.1 * scale]
}

/// Drops repeated points and the middle one of three on a line, the outline's last point too if
/// it repeats the first, until none is left.
fn drop_flat(points: &mut Vec<(f32, f32)>) {
    let (mut i, mut kept) = (0, 0);
    while points.len() >= 3 && kept < points.len() {
        let n = points.len();
        let at = i % n;
        if flat(points[(at + n - 1) % n], points[at], points[(at + 1) % n]) {
            points.remove(at);
            (i, kept) = (at, 0);
        } else {
            (i, kept) = (at + 1, kept + 1);
        }
    }
}

/// How far `b` turns from the way `a` to `b` to the way `b` to `c`: the cross product, above 0
/// for a left turn in a y-up frame.
fn cross(a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> f32 {
    (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0)
}

/// Whether `b` lies on the line through `a` and `c` (or repeats one of them): it turns by less
/// than 1e-4 radians.
fn flat(a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> bool {
    let turn = cross(a, b, c);
    let (u, v) = ((b.0 - a.0, b.1 - a.1), (c.0 - b.0, c.1 - b.1));
    turn * turn <= 1e-8 * (u.0 * u.0 + u.1 * u.1) * (v.0 * v.0 + v.1 * v.1)
}

/// Whether `p` lies in the triangle or on its edge; `turn` is the triangle's winding.
fn inside(p: (f32, f32), (a, b, c): ((f32, f32), (f32, f32), (f32, f32)), turn: f32) -> bool {
    [(a, b), (b, c), (c, a)]
        .into_iter()
        .all(|(from, to)| cross(from, to, p) * turn >= 0.0)
}

/// Twice the polygon's signed area (shoelace).
fn twice_area(points: &[(f32, f32)]) -> f32 {
    let n = points.len();
    (0..n)
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % n]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum()
}

/// Whether a size is above zero: not zero, negative or unknown (NaN).
fn positive(size: f32) -> bool {
    size > 0.0
}

/// The two colours of an [`Ink`] as the bytes the shader reads: old, then new.
type Paint = [[u8; 4]; 2];

fn paint(ink: Ink) -> Paint {
    [bytes(ink.old), bytes(ink.new)]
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

    /// How much of its colour a triangle shows at `(x, y)`, as the GPU would draw it: the shader's
    /// coverage, 0 outside the triangle.
    fn share(t: &[Vertex; 3], (x, y): (f32, f32)) -> f32 {
        let [a, b, c] = [t[0].pos, t[1].pos, t[2].pos];
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if area == 0.0 {
            return 0.0;
        }
        let wa = ((b[0] - x) * (c[1] - y) - (b[1] - y) * (c[0] - x)) / area;
        let wb = ((c[0] - x) * (a[1] - y) - (c[1] - y) * (a[0] - x)) / area;
        let wc = 1.0 - wa - wb;
        if wa < -1e-6 || wb < -1e-6 || wc < -1e-6 {
            return 0.0;
        }
        let local = [0, 1].map(|i| wa * t[0].local[i] + wb * t[1].local[i] + wc * t[2].local[i]);
        let d = distance(local, t[0].shape);
        // As the shader: a shape thinner than a pixel covers only that share of it.
        let thin = (2.0 * t[0].shape[0].min(t[0].shape[1])).clamp(0.0, 1.0);
        (0.5 - d).clamp(0.0, 1.0) * thin
    }

    /// How much of the colour the screen shows at a point: the largest share of any triangle (an
    /// opaque colour drawn over itself stays itself).
    pub(crate) fn coverage(batch: &Batch, at: (f32, f32)) -> f32 {
        let triangles = batch.vertices().as_chunks::<3>().0;
        triangles.iter().map(|t| share(t, at)).fold(0.0, f32::max)
    }

    /// The old colour on top at a point: of the last triangle that covers at least half of it.
    pub(crate) fn top(batch: &Batch, at: (f32, f32)) -> Option<[u8; 4]> {
        let triangles = batch.vertices().as_chunks::<3>().0;
        let on = triangles.iter().rev().find(|t| share(t, at) >= 0.5)?;
        Some(on[0].old)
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
    fn a_ring_covers_its_line_and_leaves_its_inside() {
        // A disc's ring: 40 out, 4 wide.
        let mut ring = Batch::default();
        ring.ring((100.0, 100.0), (100.0, 100.0), 40.0, 4.0, RED);
        for angle in (0..36).map(|i| i as f32 * std::f32::consts::TAU / 36.0) {
            let at = |r: f32| (100.0 + r * angle.cos(), 100.0 + r * angle.sin());
            assert_eq!(coverage(&ring, at(38.0)), 1.0, "on the line at {angle}");
            assert_eq!(coverage(&ring, at(35.0)), 0.0, "inside at {angle}");
            assert_eq!(coverage(&ring, at(41.0)), 0.0, "outside at {angle}");
        }
        assert_eq!(
            coverage(&ring, (100.0, 100.0)),
            0.0,
            "the middle stays open"
        );
        // A pill's ring: the straight sides and the round ends.
        let mut pill = Batch::default();
        pill.ring((200.0, 300.0), (400.0, 300.0), 30.0, 2.0, RED);
        for x in [200.0, 300.0, 400.0] {
            assert_eq!(coverage(&pill, (x, 271.0)), 1.0, "top at {x}");
            assert_eq!(coverage(&pill, (x, 329.0)), 1.0, "bottom at {x}");
            assert_eq!(coverage(&pill, (x, 300.0)), 0.0, "inside at {x}");
        }
        assert_eq!(coverage(&pill, (171.0, 300.0)), 1.0, "left end");
        assert_eq!(coverage(&pill, (429.0, 300.0)), 1.0, "right end");
        assert_eq!(coverage(&pill, (175.0, 300.0)), 0.0);
        assert_eq!(coverage(&pill, (168.5, 300.0)), 0.0);
        // A slanted capsule's ring: its ends lie beyond its ends, its sides beside its line.
        let mut slant = Batch::default();
        slant.ring((100.0, 100.0), (200.0, 200.0), 30.0, 2.0, RED);
        let side = 29.0 / 2.0_f32.sqrt();
        assert_eq!(coverage(&slant, (200.0, 229.0)), 1.0, "round the far end");
        assert_eq!(coverage(&slant, (100.0, 71.0)), 1.0, "round the near end");
        assert_eq!(
            coverage(&slant, (150.0 + side, 150.0 - side)),
            1.0,
            "a side"
        );
        assert_eq!(
            coverage(&slant, (150.0 - side, 150.0 + side)),
            1.0,
            "the other"
        );
        assert_eq!(coverage(&slant, (150.0, 150.0)), 0.0, "inside");
        assert_eq!(coverage(&slant, (200.0, 171.0)), 0.0, "inside by the end");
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
            assert!(
                disc.iter().all(|v| v.old == v.new),
                "one colour is old and new"
            );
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

    const BLUE: [f32; 4] = [0.0, 0.2, 1.0, 1.0];

    #[test]
    fn a_shape_carries_both_colours() {
        let ink = Ink {
            old: RED,
            new: BLUE,
        };
        let mut batch = Batch::default();
        batch.disc((100.0, 100.0), 20.0, 0.0, ink);
        batch.capsule((10.0, 10.0), (60.0, 30.0), 4.0, 2.0, ink);
        batch.rect(
            Rect {
                x: 10.0,
                y: 20.0,
                w: 30.0,
                h: 40.0,
            },
            0.0,
            ink,
        );
        // Grown, so that its capsules are in it too.
        batch.polygon(&[(0.0, 0.0), (80.0, 0.0), (40.0, 60.0)], 3.0, ink);
        assert!(batch.vertices().len() > 4 * 6);
        for v in batch.vertices() {
            assert_eq!((v.old, v.new), (bytes(RED), bytes(BLUE)));
        }
    }

    #[test]
    fn one_colour_is_the_same_old_and_new() {
        assert_eq!(Ink::from(RED), Ink { old: RED, new: RED });
    }

    #[test]
    fn scaled_dims_both_colours() {
        let ink = Ink {
            old: [0.8, 0.4, 0.2, 1.0],
            new: [0.2, 0.6, 1.0, 0.5],
        }
        .scaled(0.5, 0.25);
        assert_eq!(ink.old, [0.4, 0.2, 0.1, 0.25]);
        assert_eq!(ink.new, [0.1, 0.3, 0.5, 0.125]);
    }

    #[test]
    fn no_circle_leaves_everything_old() {
        let none = Circle::default();
        for p in [(0.0, 0.0), (0.3, 0.0), (5000.0, 5000.0)] {
            assert_eq!(none.cover(p), 0.0, "at {p:?}");
        }
        let at_zero = Circle {
            centre: (960.0, 540.0),
            radius: 0.0,
        };
        assert_eq!(at_zero.cover((960.0, 540.0)), 0.0, "not even its centre");
    }

    #[test]
    fn inside_is_new_outside_old_and_the_edge_one_pixel() {
        let circle = Circle {
            centre: (960.0, 540.0),
            radius: 100.0,
        };
        // Along a slanted ray, (3, 4) / 5, every tenth of a pixel.
        let at = |d: f32| (960.0 + d * 0.6, 540.0 + d * 0.8);
        let mut last = 1.0;
        for step in 0..=2_000 {
            let d = step as f32 / 10.0;
            let share = circle.cover(at(d));
            // The pixel of the edge runs from 99.5 to 100.5; a hair's breadth around its ends is
            // left to float rounding.
            if d < 99.49 {
                assert_eq!(share, 1.0, "new at {d}");
            } else if d > 100.51 {
                assert_eq!(share, 0.0, "old at {d}");
            } else if d > 99.51 && d < 100.49 {
                assert!(share > 0.0 && share < 1.0, "the edge at {d}");
            }
            assert!(share <= last, "never rises outwards, at {d}");
            last = share;
        }
    }

    #[test]
    fn the_edge_is_where_the_radius_says() {
        for radius in [10.0, 1_180.0] {
            let circle = Circle {
                centre: (100.0, 200.0),
                radius,
            };
            assert!(near(circle.cover((100.0 + radius, 200.0)), 0.5), "{radius}");
            assert!(near(circle.cover((100.0, 200.0 - radius)), 0.5), "{radius}");
        }
    }

    #[test]
    fn a_tiny_circle_fades_in() {
        let centre = (50.0, 50.0);
        let share = |radius| Circle { centre, radius }.cover(centre);
        assert!(share(0.25) > 0.0 && share(0.25) < share(0.5));
        assert_eq!(share(0.5), 1.0);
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
    fn a_shape_shrinking_to_nothing_fades_with_it() {
        let centre = |radius: f32| {
            let mut batch = Batch::default();
            batch.disc((10.0, 10.0), radius, 0.0, RED);
            coverage(&batch, (10.0, 10.0))
        };
        assert!(centre(0.05) <= 0.1);
        let sizes = [0.05, 0.1, 0.2, 0.3, 0.5];
        assert!(sizes.windows(2).all(|w| centre(w[0]) < centre(w[1])));
        assert_eq!(centre(0.5), 1.0);
        let mut line = Batch::default();
        let hair = Rect {
            x: 10.0,
            y: 10.0,
            w: 0.01,
            h: 40.0,
        };
        line.rect(hair, 0.0, RED);
        assert!(coverage(&line, (10.0, 30.0)) <= 0.02);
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

    /// The signed distance from `p` to the outline of `points`: below 0 inside.
    fn to_polygon(p: (f32, f32), points: &[(f32, f32)]) -> f32 {
        let n = points.len();
        let mut inside = false;
        let mut nearest = f32::MAX;
        for i in 0..n {
            let (a, b) = (points[i], points[(i + 1) % n]);
            nearest = nearest.min(to_segment(p, a, b));
            if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) {
                inside = !inside;
            }
        }
        if inside {
            -nearest
        } else {
            nearest
        }
    }

    /// A skyline like the ridge's: plateaus with slanted flanks over a flat base.
    const SKYLINE: [(f32, f32); 10] = [
        (0.0, 600.0),
        (0.0, 500.0),
        (49.0, 500.0),
        (71.0, 400.0),
        (109.0, 400.0),
        (131.0, 540.0),
        (169.0, 540.0),
        (191.0, 450.0),
        (240.0, 450.0),
        (240.0, 600.0),
    ];

    /// Checks `batch` against the true distance to `points` grown by `grow`, on a grid over
    /// `points`; with `corners` the points within 1.5 px of a corner are left out (a sharp corner
    /// is a little blunt).
    fn matches(batch: &Batch, points: &[(f32, f32)], grow: f32, corners: bool) {
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(x, y) in points {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        let centre = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let reach = (x1 - x0).max(y1 - y0) / 2.0 + grow + 4.0;
        let mut edges = 0;
        for p in grid(centre, reach, 0.83) {
            if corners && points.iter().any(|c| (p.0 - c.0).hypot(p.1 - c.1) < 1.5) {
                continue;
            }
            let want = (0.5 - to_polygon(p, points) + grow).clamp(0.0, 1.0);
            let got = coverage(batch, p);
            assert!((got - want).abs() < 0.02, "at {p:?}: {got} for {want}");
            edges += usize::from(want > 0.0 && want < 1.0);
        }
        assert!(edges > 20, "the grid met the outline");
    }

    #[test]
    fn a_concave_polygon_fills_only_its_inside() {
        let mut batch = Batch::default();
        batch.polygon(&SKYLINE, 0.0, RED);
        matches(&batch, &SKYLINE, 0.0, true);
        // In the notch between two plateaus nothing is drawn.
        assert_eq!(coverage(&batch, (150.0, 470.0)), 0.0);
        assert_eq!(coverage(&batch, (150.0, 560.0)), 1.0);
    }

    #[test]
    fn both_windings_give_the_same_picture() {
        let mut forward = Batch::default();
        forward.polygon(&SKYLINE, 0.0, RED);
        let mut back = Batch::default();
        let reversed: Vec<_> = SKYLINE.iter().rev().copied().collect();
        back.polygon(&reversed, 0.0, RED);
        matches(&back, &SKYLINE, 0.0, true);
        let mut grown = Batch::default();
        grown.polygon(&reversed, 5.0, RED);
        matches(&grown, &SKYLINE, 5.0, false);
    }

    #[test]
    fn repeated_and_collinear_points_leave_no_hole() {
        let square = [(10.0, 10.0), (60.0, 10.0), (60.0, 60.0), (10.0, 60.0)];
        let messy = [
            (10.0, 10.0),
            (10.0, 10.0),
            (35.0, 10.0),
            (60.0, 10.0),
            (60.0, 35.0),
            (60.0, 60.0),
            (60.0, 60.0),
            (10.0, 60.0),
            (10.0, 30.0),
            (10.0, 10.0),
        ];
        let mut batch = Batch::default();
        batch.polygon(&messy, 0.0, RED);
        matches(&batch, &square, 0.0, true);
        // The ridge meets itself at the centre: the mirrored halves share a point there.
        let mut ridge = Batch::default();
        let mut mirrored: Vec<_> = SKYLINE.to_vec();
        mirrored.extend(SKYLINE.iter().map(|&(x, y)| (480.0 - x, y)).rev());
        ridge.polygon(&mirrored, 0.0, RED);
        assert_eq!(coverage(&ridge, (240.0, 590.0)), 1.0);
        assert_eq!(coverage(&ridge, (300.0, 560.0)), 1.0);
    }

    #[test]
    fn a_grown_polygon_keeps_its_distance() {
        // A square turned by 45 degrees, and the skyline.
        let diamond = [(100.0, 40.0), (160.0, 100.0), (100.0, 160.0), (40.0, 100.0)];
        for points in [&diamond[..], &SKYLINE[..]] {
            for grow in [1.0, 8.0] {
                let mut batch = Batch::default();
                batch.polygon(points, grow, RED);
                matches(&batch, points, grow, false);
            }
        }
    }

    #[test]
    fn fewer_than_three_points_draw_nothing() {
        let mut batch = Batch::default();
        let p = (10.0, 10.0);
        batch.polygon(&[], 0.0, RED);
        batch.polygon(&[p], 0.0, RED);
        batch.polygon(&[p, (20.0, 10.0)], 0.0, RED);
        batch.polygon(&[p, p, p], 0.0, RED);
        batch.polygon(&[p, (20.0, 10.0), (30.0, 10.0)], 0.0, RED);
        assert!(batch.vertices().is_empty());
    }

    #[test]
    fn an_outline_with_no_area_draws_nothing() {
        // A bow tie is no simple polygon, and its two halves cancel to no area.
        let mut batch = Batch::default();
        batch.polygon(
            &[(0.0, 0.0), (50.0, 50.0), (50.0, 0.0), (0.0, 50.0)],
            0.0,
            RED,
        );
        assert!(batch.vertices().is_empty());
    }

    #[test]
    fn a_flat_corner_left_by_a_cut_leaves_no_crack() {
        // (316, 170), (230, 200) and (187, 215) lie on a line: after cuts they meet as a corner
        // with no area, which the inner outline turns into a sliver that must be drawn.
        let points = [
            (230.0, 200.0),
            (239.0, 210.0),
            (270.0, 239.0),
            (273.0, 268.0),
            (259.0, 293.0),
            (215.0, 248.0),
            (203.0, 240.0),
            (196.0, 220.0),
            (157.0, 290.0),
            (187.0, 215.0),
            (111.0, 265.0),
            (98.0, 240.0),
            (101.0, 213.0),
            (101.0, 187.0),
            (135.0, 174.0),
            (176.0, 182.0),
            (175.0, 169.0),
            (183.0, 164.0),
            (179.0, 92.0),
            (202.0, 170.0),
            (209.0, 171.0),
            (243.0, 132.0),
            (229.0, 173.0),
            (244.0, 176.0),
            (316.0, 170.0),
        ];
        let mut batch = Batch::default();
        batch.polygon(&points, 0.0, RED);
        assert_eq!(coverage(&batch, (213.14, 205.11)), 1.0);
        for p in grid((207.0, 192.0), 110.0, 0.53) {
            if to_polygon(p, &points) < -2.5 {
                assert_eq!(coverage(&batch, p), 1.0, "a crack at {p:?}");
            }
        }
    }

    #[test]
    fn a_sharp_corner_is_cut_at_the_mitre() {
        let spike = [(1400.0, 520.0), (1460.0, 360.0), (1480.0, 520.0)];
        let mut batch = Batch::default();
        batch.polygon(&spike, 0.0, RED);
        // Straight out of the tip, along the bisector of its two edges.
        let unit = |(x, y): (f32, f32)| (x / x.hypot(y), y / x.hypot(y));
        let (u, v) = (unit((-60.0, 160.0)), unit((20.0, 160.0)));
        let out = unit((-(u.0 + v.0), -(u.1 + v.1)));
        let at = |d: f32| (1460.0 + out.0 * d, 360.0 + out.1 * d);
        assert_eq!(coverage(&batch, at(MITRE * EDGE + 0.5)), 0.0);
        assert!(coverage(&batch, at(-2.0)) > 0.0, "the tip is there");
    }

    #[test]
    fn a_needle_ends_near_its_tip() {
        // Half a degree each side: an uncut mitre would reach about 50 px past the tip.
        let needle = [(100.0, 200.0), (101.0, 0.0), (102.0, 200.0)];
        let mut batch = Batch::default();
        batch.polygon(&needle, 0.0, RED);
        for beyond in [MITRE * EDGE + 0.5, 10.0, 40.0] {
            assert_eq!(
                coverage(&batch, (101.0, -beyond)),
                0.0,
                "{beyond} px past the tip"
            );
        }
        assert_eq!(coverage(&batch, (101.0, 190.0)), 1.0, "the needle is there");
    }

    #[test]
    fn a_polygon_keeps_the_memory() {
        let mut batch = Batch::default();
        batch.polygon(&SKYLINE, 4.0, RED);
        let at = batch.vertices().as_ptr();
        let count = batch.vertices().len();
        batch.clear();
        batch.polygon(&SKYLINE, 4.0, RED);
        assert_eq!(batch.vertices().as_ptr(), at);
        assert_eq!(batch.vertices().len(), count);
    }

    /// How many triangles hold `p` strictly inside.
    fn layers(batch: &Batch, (x, y): (f32, f32)) -> usize {
        batch
            .vertices()
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|t| {
                let [a, b, c] = [t[0].pos, t[1].pos, t[2].pos];
                let side = |p: [f32; 2], q: [f32; 2]| {
                    (q[0] - p[0]) * (y - p[1]) - (q[1] - p[1]) * (x - p[0])
                };
                let s = [side(a, b), side(b, c), side(c, a)];
                s.iter().all(|v| *v > 1e-3) || s.iter().all(|v| *v < -1e-3)
            })
            .count()
    }

    #[test]
    fn a_polygon_covers_every_point_once_so_it_may_be_translucent() {
        let mut batch = Batch::default();
        batch.polygon(&SKYLINE, 0.0, RED);
        for p in grid((120.0, 500.0), 125.0, 0.61) {
            assert!(layers(&batch, p) <= 1, "{p:?} is drawn twice");
            if to_polygon(p, &SKYLINE) < -0.6 {
                assert_eq!(layers(&batch, p), 1, "{p:?} is not drawn");
            }
        }
    }

    #[test]
    fn a_corner_is_flat_below_a_ten_thousandth_of_a_radian() {
        // Far from the origin, edges of unequal length, turned off the axes.
        let (sin, cos) = 0.3_f32.sin_cos();
        let at = |x: f32, y: f32| (1_000.0 + x * cos - y * sin, 800.0 + x * sin + y * cos);
        let corner = |first: f32, second: f32, angle: f32| {
            (
                at(-first, 0.0),
                at(0.0, 0.0),
                at(second * angle.cos(), second * angle.sin()),
            )
        };
        for (first, second) in [(30.0, 300.0), (300.0, 30.0)] {
            for angle in [7e-5, -7e-5, 0.0] {
                let (a, b, c) = corner(first, second, angle);
                assert!(flat(a, b, c), "{angle} rad over {first} and {second} px");
            }
            for angle in [1.4e-4, -1.4e-4, 0.1] {
                let (a, b, c) = corner(first, second, angle);
                assert!(!flat(a, b, c), "{angle} rad over {first} and {second} px");
            }
        }
        let p = at(5.0, 5.0);
        assert!(flat(p, p, at(50.0, 9.0)), "a repeated point");
    }

    #[test]
    fn flat_and_repeated_points_are_dropped_everywhere() {
        let mut points = vec![
            (0.0, 0.0),
            (10.0, 0.0),
            (20.0, 0.0),
            (20.0, 20.0),
            (20.0, 20.0),
            (10.0, 30.0),
            (0.0, 40.0),
            (0.0, 20.0),
            (0.0, 0.0),
        ];
        drop_flat(&mut points);
        assert_eq!(points, [(20.0, 0.0), (20.0, 20.0), (0.0, 40.0), (0.0, 0.0)]);
    }
}
