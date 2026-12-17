//! Where the controls stand and how they come and go: the three discs under the stem, the Settings
//! pill, the seek strip under the plane with its handle and label, and the disc on the cover after
//! a command. Drawing (`dock_draw`, the stage) and the pointer's hit test read the same geometry.

use super::cover;
use super::layout::{Layout, CENTRE};
use crate::anim::Curve;
use crate::button::Shape;
use crate::dock::{Focus, Hit};
use crate::draw::{Rect, WIDTH};

/// The middle of the bottom row.
pub const ROW_Y: f32 = 975.0;
/// The discs: x of their middles and their radii.
pub const PREV: (f32, f32) = (CENTRE - 136.0, 40.0);
pub const PLAY: (f32, f32) = (CENTRE, 48.0);
pub const NEXT: (f32, f32) = (CENTRE + 136.0, 40.0);
/// The Settings pill: middle x, width and height.
pub const PILL: (f32, f32, f32) = (1706.0, 220.0, 72.0);
/// A glyph's half size as a share of its disc's radius.
pub const GLYPH: f32 = 0.42;
/// At rest a button is the floor at this brightness with an outline this far to cream, this wide;
/// without a track its glyph is this far to cream.
pub const REST_FILL: f32 = 0.45;
pub const REST_OUTLINE: f32 = 0.5;
pub const REST_WIDTH: f32 = 3.0;
pub const INERT_GLYPH: f32 = 0.18;
/// The legends' way from the floor to cream: next to the open controls, and for a hint.
pub const LEGEND: f32 = 0.8;
pub const HINT: f32 = 0.55;
/// How far the bottom row sits below its place while hidden: its tallest part, a focused Play with
/// its ring, is then below the screen.
pub const SLIDE: f32 = 170.0;
/// How far below its place a key hint starts.
pub const HINT_SLIDE: f32 = 120.0;
/// Controls, hints, the disc and the chip come in over this long and leave over this (S 8.3).
pub const IN_MS: f32 = 250.0;
pub const OUT_MS: f32 = 200.0;

/// The seek handle's width and height from the plane, the lit stretch's height and how much
/// brighter (Y) it is than the played floor.
pub const HANDLE: (f32, f32) = (10.0, 96.0);
pub const STRETCH: f32 = 40.0;
pub const STRETCH_LIFT: f32 = 30.0;
/// The seek label: Anton this size on a pill from plane + `top` to plane + `bottom` with this
/// corner radius, `pad` more than the text wide, the text `inset` from its left edge on a baseline
/// at plane + `baseline`, `gap` from the handle.
pub const LABEL_SIZE: i32 = 64;
pub const LABEL: Label = Label {
    top: 8.0,
    bottom: 96.0,
    radius: 44.0,
    pad: 56.0,
    inset: 28.0,
    baseline: 80.0,
    gap: 22.0,
};
/// The part of the figure (in its units) the label keeps off, and how far it keeps.
const T_SPAN: (f32, f32) = (10.0, 90.0);
const T_KEEP: f32 = 10.0;
/// The label stays this far inside the screen's edges.
const EDGE: f32 = 96.0;

/// The disc on the cover after a command: radius, glyph half size, how long it shows.
pub const DISC_R: f32 = 80.0;
pub const DISC_GLYPH: f32 = 36.0;
pub const DISC_MS: f32 = 900.0;

/// The seek label's measures (see [`LABEL`]).
#[derive(Debug, Clone, Copy)]
pub struct Label {
    pub top: f32,
    pub bottom: f32,
    pub radius: f32,
    pub pad: f32,
    pub inset: f32,
    pub baseline: f32,
    pub gap: f32,
}

/// The outline of a control in the row; the seek strip has none.
pub fn shape(focus: Focus) -> Option<Shape> {
    let disc = |(x, r): (f32, f32)| Shape::disc((x, ROW_Y), r);
    match focus {
        Focus::Prev => Some(disc(PREV)),
        Focus::Play => Some(disc(PLAY)),
        Focus::Next => Some(disc(NEXT)),
        Focus::Settings => {
            let (x, w, h) = PILL;
            Some(Shape::pill(Rect {
                x: x - w / 2.0,
                y: ROW_Y - h / 2.0,
                w,
                h,
            }))
        }
        Focus::Seek => None,
    }
}

/// The seek strip: under the plane, the whole width, as high as the handle.
pub fn strip(layout: Layout) -> Rect {
    Rect {
        x: 0.0,
        y: layout.plane(),
        w: WIDTH as f32,
        h: HANDLE.1,
    }
}

/// The control under a point (the row at its place, the strip where the stage stands); on the
/// strip, the share of the track under it.
pub fn hit(x: f32, y: f32, layout: Layout) -> Option<Hit> {
    let row = [Focus::Prev, Focus::Play, Focus::Next, Focus::Settings];
    if let Some(focus) = row
        .into_iter()
        .find(|&focus| shape(focus).is_some_and(|s| s.contains(x, y)))
    {
        return Some(Hit { focus, ratio: 0.0 });
    }
    strip(layout).contains(x, y).then(|| Hit {
        focus: Focus::Seek,
        ratio: ((x - layout.dx) / WIDTH as f32).clamp(0.0, 1.0),
    })
}

/// What a glyph shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Play,
    Pause,
    Prev,
    Next,
    Left,
    Right,
    Up,
    Down,
}

/// A glyph about `(x, y)`, `s` its half size, as flat polygons.
pub fn glyph(kind: Glyph, (x, y): (f32, f32), s: f32) -> Vec<Vec<(f32, f32)>> {
    let rect = |x0: f32, x1: f32, h: f32| vec![(x0, y - h), (x1, y - h), (x1, y + h), (x0, y + h)];
    match kind {
        Glyph::Play => vec![vec![
            (x - 0.55 * s, y - 0.8 * s),
            (x - 0.55 * s, y + 0.8 * s),
            (x + 0.85 * s, y),
        ]],
        Glyph::Pause => vec![
            rect(x - 0.62 * s, x - 0.16 * s, 0.78 * s),
            rect(x + 0.16 * s, x + 0.62 * s, 0.78 * s),
        ],
        Glyph::Prev | Glyph::Next => {
            let k = if kind == Glyph::Next { 1.0 } else { -1.0 };
            let (a, b) = (x + k * 0.45 * s, x + k * 0.75 * s);
            vec![
                vec![
                    (x - k * 0.75 * s, y - 0.7 * s),
                    (x - k * 0.75 * s, y + 0.7 * s),
                    (x + k * 0.35 * s, y),
                ],
                rect(a.min(b), a.max(b), 0.7 * s),
            ]
        }
        Glyph::Left | Glyph::Right | Glyph::Up | Glyph::Down => {
            let (dx, dy) = match kind {
                Glyph::Left => (-1.0, 0.0),
                Glyph::Right => (1.0, 0.0),
                Glyph::Up => (0.0, -1.0),
                _ => (0.0, 1.0),
            };
            let (px, py) = (-dy, dx);
            let back = (x - dx * 0.6 * s, y - dy * 0.6 * s);
            vec![vec![
                (x + dx * s, y + dy * s),
                (back.0 + px * s, back.1 + py * s),
                (back.0 - px * s, back.1 - py * s),
            ]]
        }
    }
}

/// What the seek shows: the share of the track the handle stands at, the progress the lit stretch
/// starts from (while a target differs from it), and the label's text.
#[derive(Debug, Clone, PartialEq)]
pub struct Seek {
    pub ratio: f32,
    pub from: Option<f32>,
    pub text: String,
}

/// The seek to show: while the strip has the focus with the controls up, or while a target waits;
/// never without a length. `target` is the dock's, `position` and `duration` the track's.
pub fn seek_of(
    (position, duration): (Option<u64>, Option<u64>),
    focused: bool,
    target: Option<u64>,
) -> Option<Seek> {
    let (position, duration) = (position?, duration.filter(|d| *d > 0)?);
    if !focused && target.is_none() {
        return None;
    }
    let share = |ms: u64| (ms.min(duration) as f64 / duration as f64) as f32;
    let shown = target.unwrap_or(position);
    Some(Seek {
        ratio: share(shown),
        from: (shown != position).then(|| share(position)),
        text: crate::dock_draw::clock(shown.min(duration)),
    })
}

/// The handle's x where the stage stands.
fn handle_x(layout: Layout, ratio: f32) -> f32 {
    layout.x(WIDTH as f32 * ratio)
}

/// The handle: a light bar down from the plane.
pub fn handle(layout: Layout, ratio: f32) -> Rect {
    Rect {
        x: handle_x(layout, ratio) - HANDLE.0 / 2.0,
        y: layout.plane(),
        w: HANDLE.0,
        h: HANDLE.1,
    }
}

/// The lit stretch from the progress edge to the handle.
pub fn stretch(layout: Layout, from: f32, ratio: f32) -> Rect {
    let (a, b) = (handle_x(layout, from), handle_x(layout, ratio));
    Rect {
        x: a.min(b),
        y: layout.plane(),
        w: (a - b).abs(),
        h: STRETCH,
    }
}

/// The label's pill for a text `text_w` wide: beside the handle, right where it fits; inside the
/// screen; and beside the T where it would cover the T.
pub fn label(layout: Layout, ratio: f32, text_w: f32) -> Rect {
    let w = text_w + LABEL.pad;
    let x = handle_x(layout, ratio);
    let right = x + LABEL.gap;
    let mut left = if right + w <= WIDTH as f32 - EDGE {
        right
    } else {
        x - LABEL.gap - w
    };
    left = left.clamp(EDGE, WIDTH as f32 - EDGE - w);
    let field = layout.figure();
    let (t0, t1) = (field.x(T_SPAN.0), field.x(T_SPAN.1));
    if left < t1 && left + w > t0 {
        left = if x >= field.x {
            t1 + T_KEEP
        } else {
            t0 - T_KEEP - w
        };
    }
    Rect {
        x: left,
        y: layout.plane() + LABEL.top,
        w,
        h: LABEL.bottom - LABEL.top,
    }
}

/// How far down the bottom row stands at `amount` (1 at its place, 0 below the screen).
pub fn slide(amount: f32) -> f32 {
    SLIDE * (1.0 - amount.clamp(0.0, 1.0))
}

/// How far below its place a key hint stands, `amount` in.
pub fn hint_slide(amount: f32) -> f32 {
    HINT_SLIDE * (1.0 - amount.clamp(0.0, 1.0))
}

/// How far something shown for `stay_ms` is in, `age_ms` after it began: in over [`IN_MS`],
/// out over [`OUT_MS`] at the end of its stay. The curves hold 0 before and 1 after their span, so
/// the lower of the two is the whole course.
pub fn shown(age_ms: f32, stay_ms: f32) -> f32 {
    let rise = Curve::Out.at(age_ms / IN_MS);
    let fall = Curve::CoverOut.at((age_ms - (stay_ms - OUT_MS)) / OUT_MS);
    rise.min(1.0 - fall)
}

/// The middle of the cover where the stage stands: the disc's place.
pub fn disc_centre(layout: Layout) -> (f32, f32) {
    let half = cover::SIDE / 2.0;
    (layout.x(cover::X + half), layout.plane() - half)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::button;
    use crate::draw::HEIGHT;
    use crate::plane::layout::DRIFT;

    const DRIFTS: [(f32, f32); 5] = [
        (0.0, 0.0),
        (DRIFT.0, DRIFT.1),
        (-DRIFT.0, -DRIFT.1),
        (DRIFT.0, -DRIFT.1),
        (-DRIFT.0, DRIFT.1),
    ];
    /// The tallest part of the row with the focus on it reaches this high above the row's middle.
    fn reach() -> f32 {
        PLAY.1 * (1.0 + button::GROW) + button::RING_GAP
    }

    const ROW: [Focus; 4] = [Focus::Prev, Focus::Play, Focus::Next, Focus::Settings];

    #[test]
    fn every_target_is_hit_at_its_middle_and_the_gaps_are_not() {
        for (dx, dy) in DRIFTS {
            let layout = Layout { dx, dy };
            for focus in ROW {
                let (x, y) = shape(focus).unwrap().middle();
                assert_eq!(hit(x, y, layout).map(|h| h.focus), Some(focus));
            }
            let gap = |a: (f32, f32), b: (f32, f32)| ((a.0 + a.1 + b.0 - b.1) / 2.0, ROW_Y);
            for (a, b) in [(PREV, PLAY), (PLAY, NEXT)] {
                let (x, y) = gap(a, b);
                assert_eq!(hit(x, y, layout), None, "between the discs");
            }
            assert_eq!(
                hit(PREV.0, ROW_Y - PREV.1 - 1.0, layout),
                None,
                "above a disc"
            );
            assert_eq!(
                hit(EDGE + 20.0, ROW_Y, layout),
                None,
                "where the hints stand"
            );
            assert_eq!(hit(CENTRE, layout.plane() - 1.0, layout), None, "the sky");
        }
    }

    #[test]
    fn a_click_on_the_strip_lands_under_the_handle_at_any_drift() {
        for (dx, dy) in DRIFTS {
            let layout = Layout { dx, dy };
            for ratio in [0.1, 0.5, 0.95] {
                let bar = handle(layout, ratio);
                let (x, y) = (bar.x + bar.w / 2.0, bar.y + bar.h / 2.0);
                let got = hit(x, y, layout).expect("the strip");
                assert_eq!(got.focus, Focus::Seek);
                assert!(
                    (got.ratio - ratio).abs() < 1e-4,
                    "{ratio} at {dx}: {}",
                    got.ratio
                );
            }
            let below = layout.plane() + HANDLE.1 + 1.0;
            assert_eq!(hit(CENTRE, below, layout), None, "under the strip");
        }
    }

    #[test]
    fn the_label_never_covers_the_t_or_leaves_the_screen() {
        for (dx, dy) in DRIFTS {
            let layout = Layout { dx, dy };
            let field = layout.figure();
            let (t0, t1) = (field.x(T_SPAN.0), field.x(T_SPAN.1));
            for i in 0..=100 {
                for text_w in [140.0, 260.0] {
                    let r = label(layout, i as f32 / 100.0, text_w);
                    assert!(r.x >= EDGE && r.x + r.w <= WIDTH as f32 - EDGE, "{i} {r:?}");
                    assert!(r.x >= t1 || r.x + r.w <= t0, "on the T at {i}: {r:?}");
                    assert_eq!(r.w, text_w + LABEL.pad);
                }
            }
        }
    }

    #[test]
    fn the_label_stands_right_of_the_handle_where_it_fits() {
        let layout = Layout { dx: 0.0, dy: 0.0 };
        let bar = handle(layout, 0.75);
        let r = label(layout, 0.75, 140.0);
        assert_eq!(r.x, bar.x + HANDLE.0 / 2.0 + LABEL.gap);
        assert_eq!(
            (r.y, r.h),
            (layout.plane() + LABEL.top, LABEL.bottom - LABEL.top)
        );
        // Where it does not fit on the right it stands left of the handle, and at the end it stays
        // inside the screen.
        let late = label(layout, 0.88, 140.0);
        let gap = handle_x(layout, 0.88) - (late.x + late.w);
        assert!((gap - LABEL.gap).abs() < 1e-3, "left of it: {late:?}");
        let end = label(layout, 0.99, 140.0);
        assert_eq!(end.x + end.w, WIDTH as f32 - EDGE, "inside at the end");
        // Left of the T, with room before it, the label stays beside the handle.
        let t0 = layout.figure().x(T_SPAN.0);
        let early = (0..=100)
            .map(|i| i as f32 / 100.0)
            .find(|&r| {
                let right = handle_x(layout, r) + LABEL.gap;
                right >= EDGE && right + 140.0 + LABEL.pad < t0 - 1.0
            })
            .expect("a ratio left of the T");
        assert_eq!(
            label(layout, early, 140.0).x,
            handle_x(layout, early) + LABEL.gap
        );
    }

    #[test]
    fn a_label_pushed_off_the_t_stays_on_the_handle_s_side() {
        let layout = Layout { dx: 0.0, dy: 0.0 };
        let field = layout.figure();
        let (t0, t1) = (field.x(T_SPAN.0), field.x(T_SPAN.1));
        let under = |a: f32, b: f32| {
            (0..=100)
                .map(|i| i as f32 / 100.0)
                .find(|&r| (field.x(a)..field.x(b)).contains(&handle_x(layout, r)))
                .expect("a ratio under the T")
        };
        let w = 140.0 + LABEL.pad;
        assert_eq!(label(layout, under(20.0, 40.0), 140.0).x, t0 - T_KEEP - w);
        assert_eq!(label(layout, under(60.0, 80.0), 140.0).x, t1 + T_KEEP);
    }

    #[test]
    fn the_stretch_runs_from_the_progress_to_the_handle_either_way() {
        let layout = Layout { dx: 10.0, dy: 0.0 };
        let on = stretch(layout, 0.25, 0.5);
        assert_eq!((on.x, on.w), (layout.x(480.0), 480.0));
        let back = stretch(layout, 0.5, 0.25);
        assert_eq!((back.x, back.w), (on.x, on.w));
        assert_eq!(on.h, STRETCH);
    }

    #[test]
    fn no_seek_shown_without_a_length() {
        assert_eq!(seek_of((Some(5_000), None), true, None), None);
        assert_eq!(seek_of((Some(5_000), Some(0)), true, Some(1_000)), None);
        assert_eq!(seek_of((None, Some(60_000)), true, None), None);
        assert_eq!(seek_of((Some(5_000), Some(60_000)), false, None), None);
    }

    #[test]
    fn the_stretch_only_while_a_target_waits() {
        let at = seek_of((Some(15_000), Some(60_000)), true, None).unwrap();
        assert_eq!((at.ratio, at.from, at.text.as_str()), (0.25, None, "0:15"));
        let ahead = seek_of((Some(15_000), Some(60_000)), false, Some(45_000)).unwrap();
        assert_eq!(
            (ahead.ratio, ahead.from, ahead.text.as_str()),
            (0.75, Some(0.25), "0:45")
        );
    }

    #[test]
    fn a_hint_starts_120_px_lower() {
        assert_eq!(hint_slide(0.0), 120.0);
        assert_eq!(hint_slide(1.0), 0.0);
    }

    #[test]
    fn the_row_slides_off_the_screen() {
        assert_eq!(slide(1.0), 0.0);
        assert!(
            ROW_Y - reach() + slide(0.0) >= HEIGHT as f32,
            "the focused Play is below"
        );
        assert!(slide(0.5) > 0.0 && slide(0.5) < SLIDE);
    }

    #[test]
    fn the_disc_scales_in_holds_and_leaves_in_time() {
        assert_eq!(shown(-1.0, DISC_MS), 0.0);
        assert_eq!(shown(0.0, DISC_MS), 0.0);
        let half_in = shown(IN_MS / 2.0, DISC_MS);
        assert!(half_in > 0.5 && half_in < 1.0, "eased out: {half_in}");
        assert_eq!(half_in, Curve::Out.at(0.5));
        assert_eq!(shown(IN_MS, DISC_MS), 1.0);
        assert_eq!(shown(DISC_MS - OUT_MS, DISC_MS), 1.0);
        let half_out = shown(DISC_MS - OUT_MS / 2.0, DISC_MS);
        assert!(half_out > 0.5 && half_out < 1.0, "accelerating: {half_out}");
        assert_eq!(half_out, 1.0 - Curve::CoverOut.at(0.5));
        assert_eq!(shown(DISC_MS, DISC_MS), 0.0);
        assert_eq!(shown(DISC_MS + 1.0, DISC_MS), 0.0);
    }

    #[test]
    fn the_disc_stands_in_the_cover_s_middle() {
        let layout = Layout { dx: 20.0, dy: -5.0 };
        let cover = cover::rect(layout);
        assert_eq!(
            disc_centre(layout),
            (cover.x + cover.w / 2.0, cover.y + cover.h / 2.0)
        );
    }

    #[test]
    fn glyphs_lie_within_their_half_size() {
        let kinds = [
            Glyph::Play,
            Glyph::Pause,
            Glyph::Prev,
            Glyph::Next,
            Glyph::Left,
            Glyph::Right,
            Glyph::Up,
            Glyph::Down,
        ];
        for kind in kinds {
            let parts = glyph(kind, (100.0, 200.0), 10.0);
            assert!(!parts.is_empty());
            for (x, y) in parts.into_iter().flatten() {
                assert!(
                    (x - 100.0).abs() <= 10.0 && (y - 200.0).abs() <= 10.0,
                    "{kind:?}"
                );
            }
        }
        // Previous is next mirrored: the same points, in any order.
        let points = |parts: Vec<Vec<(f32, f32)>>, flip: f32| {
            let mut all: Vec<(i32, i32)> = parts
                .into_iter()
                .flatten()
                .map(|(x, y)| ((flip * x * 10.0) as i32, (y * 10.0) as i32))
                .collect();
            all.sort_unstable();
            all
        };
        assert_eq!(
            points(glyph(Glyph::Prev, (0.0, 0.0), 10.0), 1.0),
            points(glyph(Glyph::Next, (0.0, 0.0), 10.0), -1.0)
        );
        // An arrow points its way.
        let tip = |kind| glyph(kind, (0.0, 0.0), 10.0)[0][0];
        assert_eq!(tip(Glyph::Right), (10.0, 0.0));
        assert_eq!(tip(Glyph::Up), (0.0, -10.0));
    }

    #[test]
    fn the_discs_stand_evenly_about_the_stem_and_the_pill_at_the_right() {
        let x = |focus| shape(focus).expect("a shape").middle().0;
        assert_eq!(x(Focus::Play), CENTRE);
        assert_eq!(x(Focus::Play) - x(Focus::Prev), 136.0);
        assert_eq!(x(Focus::Next) - x(Focus::Play), 136.0);
        let pill = shape(Focus::Settings).expect("the pill");
        assert_eq!(pill.middle(), (PILL.0, ROW_Y));
        assert_eq!(pill.radius * 2.0, PILL.2);
        assert_eq!(pill.b.0 - pill.a.0 + pill.radius * 2.0, PILL.1);
    }

    #[test]
    fn glyphs_have_their_points() {
        let near = |kind: Glyph, want: &[&[(f32, f32)]]| {
            let got = glyph(kind, (100.0, 200.0), 10.0);
            assert_eq!(got.len(), want.len(), "{kind:?}");
            for (part, want) in got.iter().zip(want) {
                assert_eq!(part.len(), want.len(), "{kind:?}");
                for (&(x, y), &(wx, wy)) in part.iter().zip(*want) {
                    let close = (x - wx).abs() < 1e-3 && (y - wy).abs() < 1e-3;
                    assert!(close, "{kind:?}: {part:?}");
                }
            }
        };
        let next_bar = [
            (104.5, 193.0),
            (107.5, 193.0),
            (107.5, 207.0),
            (104.5, 207.0),
        ];
        let next = [(92.5, 193.0), (92.5, 207.0), (103.5, 200.0)];
        near(Glyph::Next, &[&next, &next_bar]);
        near(
            Glyph::Right,
            &[&[(110.0, 200.0), (94.0, 210.0), (94.0, 190.0)]],
        );
        near(
            Glyph::Left,
            &[&[(90.0, 200.0), (106.0, 190.0), (106.0, 210.0)]],
        );
        near(
            Glyph::Up,
            &[&[(100.0, 190.0), (110.0, 206.0), (90.0, 206.0)]],
        );
        near(
            Glyph::Down,
            &[&[(100.0, 210.0), (90.0, 194.0), (110.0, 194.0)]],
        );
    }
}
