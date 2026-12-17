//! The waiting dot's light while the first screen is not ready.

use std::cell::OnceCell;

use crate::colours::NEON;
use crate::draw::{Rect, Renderer, Texture};
use crate::handover::ORIGIN;
use crate::pixels::Rgba;

/// A round light: white with an alpha that falls smoothly from the middle to the edge.
fn soft_disc(side: u32) -> Rgba {
    let mut image = Rgba {
        width: side,
        height: side,
        data: vec![255; (side * side * 4) as usize],
    };
    let half = side as f32 / 2.0;
    for y in 0..side {
        for x in 0..side {
            let (dx, dy) = (x as f32 + 0.5 - half, y as f32 + 0.5 - half);
            let t = (1.0 - (dx * dx + dy * dy).sqrt() / half).clamp(0.0, 1.0);
            let alpha = t * t * (3.0 - 2.0 * t);
            image.data[((y * side + x) * 4 + 3) as usize] = (alpha * 255.0).round() as u8;
        }
    }
    image
}

/// The light's picture, made on first use.
#[derive(Default)]
pub struct WaitingLight(OnceCell<Texture>);

impl WaitingLight {
    /// A neon disc of `radius` around the dot's landing point.
    pub fn draw(&self, renderer: &Renderer, alpha: f32, radius: f32) {
        if alpha <= 0.0 {
            return;
        }
        let texture = self.0.get_or_init(|| renderer.upload(&soft_disc(128)));
        let [r, g, b] = NEON.map(|c| f32::from(c) / 255.0);
        let (cx, cy) = ORIGIN;
        renderer.draw(
            texture,
            Rect {
                x: cx - radius,
                y: cy - radius,
                w: 2.0 * radius,
                h: 2.0 * radius,
            },
            [r, g, b, alpha],
        );
    }
}
