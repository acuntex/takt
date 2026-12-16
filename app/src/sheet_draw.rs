//! A sheet of every flat shape the batch draws, at several sizes, on and off the pixel grid, for
//! judging their edges in a still (`TAKT_SHOT_SHAPES`). It is no screen of the app.

use crate::batch::{Batch, Circle, Ink};
use crate::colours::{BRAND_PRI, CREAM, DANGER, NEON, SAND, SPLASH};
use crate::draw::{tint, Rect, Renderer};
use crate::text::{Face, Fonts};

/// What the grown shapes stand out by, behind their plain ones.
const GROW: f32 = 6.0;

pub fn draw(renderer: &Renderer) {
    renderer.clear(SPLASH);
    let (cream, sand) = (tint(CREAM, 1.0), tint(SAND, 1.0));
    let mut batch = Batch::default();

    // Discs from 1 to 60 px in radius, their centres a third of a pixel off the grid; then grown.
    let mut x = 40.3;
    for radius in [1.0, 2.0, 3.5, 6.0, 10.0, 18.0, 32.0, 60.0] {
        batch.disc((x + radius, 90.3), radius, 0.0, cream);
        batch.disc((x + radius, 250.0), radius, GROW, sand);
        batch.disc((x + radius, 250.0), radius, 0.0, cream);
        x += radius * 2.0 + 24.0;
    }

    // Capsules: flat, upright and slanted, thin to thick.
    let mut x = 600.0;
    for radius in [1.0, 2.5, 5.0, 9.0, 14.0] {
        batch.capsule((x, 50.0), (x + 120.0, 50.0), radius, 0.0, cream);
        batch.capsule((x + 140.0, 30.0), (x + 140.0, 150.0), radius, 0.0, cream);
        batch.capsule((x, 80.0), (x + 110.0, 300.0), radius, GROW, sand);
        batch.capsule((x, 80.0), (x + 110.0, 300.0), radius, 0.0, cream);
        x += 180.0;
    }

    // Rectangles on the grid and off it, then grown.
    for (i, off) in [0.0, 0.25, 0.5, 0.75].into_iter().enumerate() {
        let x = 1560.0 + i as f32 * 90.0 + off;
        let r = Rect {
            x,
            y: 40.0 + off,
            w: 60.0 + off,
            h: 100.0,
        };
        batch.rect(r, 0.0, cream);
        let grown = Rect { y: 200.0, ..r };
        batch.rect(grown, GROW, sand);
        batch.rect(grown, 0.0, cream);
    }

    // Polygons: a ridge mirrored about its centre, a turned square, a sharp spike (its mitre
    // is cut), each plain and grown.
    let ridge = |cx: f32, base: f32| {
        let half = [
            (0.0, 0.0),
            (0.0, -60.0),
            (49.0, -60.0),
            (71.0, -110.0),
            (109.0, -110.0),
            (131.0, -30.0),
            (169.0, -30.0),
            (191.0, -80.0),
            (240.0, -80.0),
            (240.0, 0.0),
        ];
        let mut points: Vec<(f32, f32)> = half.iter().map(|&(x, y)| (cx + x, base + y)).collect();
        points.extend(half.iter().rev().map(|&(x, y)| (cx - x, base + y)));
        points
    };
    batch.polygon(&ridge(300.5, 520.0), 0.0, cream);
    batch.polygon(&ridge(850.0, 520.0), GROW, sand);
    batch.polygon(&ridge(850.0, 520.0), 0.0, cream);
    let diamond = [
        (1220.0, 360.0),
        (1300.3, 440.0),
        (1220.0, 520.0),
        (1140.0, 440.0),
    ];
    batch.polygon(&diamond, GROW, sand);
    batch.polygon(&diamond, 0.0, cream);
    let spike = [(1400.0, 520.0), (1460.0, 360.0), (1480.0, 520.0)];
    batch.polygon(&spike, 0.0, cream);
    let spike: Vec<_> = spike.iter().map(|&(x, y)| (x + 160.0, y)).collect();
    batch.polygon(&spike, GROW, sand);
    batch.polygon(&spike, 0.0, cream);
    renderer.batch(&batch);

    // The order between batches and textures: a batch, a texture over it, a batch over both. The
    // batch is used again, as a frame would.
    batch.clear();
    batch.disc((1790.0, 440.0), 70.0, 0.0, tint(NEON, 1.0));
    renderer.batch(&batch);
    let over_rect = Rect {
        x: 1740.0,
        y: 400.0,
        w: 140.0,
        h: 60.0,
    };
    renderer.fill(over_rect, cream);
    batch.clear();
    batch.disc((1790.0, 470.0), 30.0, 0.0, tint(DANGER, 1.0));
    renderer.batch(&batch);

    // A thousand discs of different size and colour, one call.
    batch.clear();
    for i in 0..1_000 {
        let (column, row) = ((i % 50) as f32, (i / 50) as f32);
        let radius = 2.0 + 12.0 * ((i * 7 % 13) as f32 / 12.0);
        let hue = i as f32 / 1_000.0;
        batch.disc(
            (40.0 + column * 37.0 + row * 0.37, 600.0 + row * 23.0),
            radius,
            0.0,
            rainbow(hue),
        );
    }
    renderer.batch(&batch);
}

/// Where the sheet's circle grows from: its farthest corner is about as far as the track change's
/// circle reaches on the screen (design, track change).
const CENTRE: (f32, f32) = (960.0, 400.0);

/// Text, a capsule, a disc, a polygon, a picture and a field in two colours, cut by one circle
/// about `CENTRE` whose radius is `share` of the way to the farthest corner, for judging that they
/// all change colour at the same edge (`TAKT_SHOT_CIRCLE`). Every element straddles the circle at
/// half the way.
pub fn circle(renderer: &Renderer, fonts: &Fonts, share: f32) -> Result<(), String> {
    renderer.clear(SPLASH);
    let full = CENTRE
        .0
        .max(1920.0 - CENTRE.0)
        .hypot(CENTRE.1.max(1080.0 - CENTRE.1));
    renderer.set_circle(Circle {
        centre: CENTRE,
        radius: share * full,
    });
    let ink = Ink {
        old: tint(CREAM, 1.0),
        new: tint(NEON, 1.0),
    };
    let field = Ink {
        old: tint(SAND, 1.0),
        new: tint(BRAND_PRI, 1.0),
    };
    let mut batch = Batch::default();
    // A field in the batch with one drawn as a texture straight above it: the same edge in both.
    batch.rect(
        Rect {
            x: 0.0,
            y: 820.0,
            w: 1920.0,
            h: 260.0,
        },
        0.0,
        field,
    );
    batch.capsule((1300.0, 150.0), (1800.0, 600.0), 28.0, 0.0, ink);
    batch.disc((1548.0, 400.0), 80.0, 0.0, ink);
    batch.polygon(
        &[(1380.0, 700.0), (1500.0, 600.0), (1560.0, 720.0)],
        0.0,
        ink,
    );
    renderer.batch(&batch);
    renderer.fill(
        Rect {
            x: 0.0,
            y: 760.0,
            w: 1920.0,
            h: 60.0,
        },
        field,
    );
    // A picture turned like the cover, and a line of text.
    renderer.draw_tilted(
        renderer.white(),
        Rect {
            x: 480.0,
            y: 560.0,
            w: 240.0,
            h: 240.0,
        },
        ((600.0, 680.0), 8.0),
        ink,
    );
    if let Some(line) = fonts.line(Face::Display, 160, "TRACK CHANGE")? {
        let texture = renderer.upload(&line);
        let rect = Rect {
            x: 120.0,
            y: 300.0,
            w: texture.width as f32,
            h: texture.height as f32,
        };
        renderer.draw(&texture, rect, ink);
    }
    renderer.set_circle(Circle::default());
    Ok(())
}

/// A bright colour around the colour wheel, `hue` from 0 to 1.
fn rainbow(hue: f32) -> [f32; 4] {
    let channel = |offset: f32| {
        let h = (hue + offset).fract() * 6.0;
        (2.0 - (h - 2.0).abs()).clamp(0.0, 1.0) * 0.8 + 0.2
    };
    [channel(0.0), channel(2.0 / 3.0), channel(1.0 / 3.0), 1.0]
}
