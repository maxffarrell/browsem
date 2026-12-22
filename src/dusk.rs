// A single shared new-tab texture. Each ridge is a band of fractal noise,
// sampled once per column so opening another tab costs no drawing work.
use crate::material::texture;
use gpui_kit::RenderImage;
use image::{Rgba, RgbaImage};
use std::sync::Arc;

fn noise(seed: u32) -> f32 {
    let n = seed.wrapping_mul(0x9e3779b9);
    let n = (n ^ (n >> 16)).wrapping_mul(0x85ebca6b);
    n as f32 / u32::MAX as f32 - 0.5
}

fn ridge(x: f32, layer: u32) -> f32 {
    let mut height = 0.0;
    for octave in 0..10 {
        let scale = (1 << octave) as f32;
        let u = x * scale * 4.0;
        let seed = layer * 100000 + octave * 5000 + u as u32;
        let t = u.fract();
        height += (noise(seed) * (1.0 - t) + noise(seed + 1) * t) * 0.092 / scale.powf(0.83);
    }
    height
}

pub fn landscape() -> Arc<RenderImage> {
    const W: u32 = 1600;
    const H: u32 = 1000;
    let sky = [
        [16., 24., 47.],
        [50., 72., 119.],
        [129., 141., 185.],
        [243., 172., 152.],
        [255., 209., 152.],
    ];
    let hills = [
        [163., 121., 145.],
        [122., 100., 135.],
        [82., 79., 117.],
        [52., 57., 94.],
        [32., 39., 69.],
        [15., 22., 42.],
    ];
    let mut canvas = RgbaImage::new(W, H);
    for i in 0..W {
        let x = i as f32 / W as f32;
        let edges: [f32; 6] = std::array::from_fn(|k| {
            let slope = if k % 2 == 0 { x } else { 1. - x };
            0.65 + k as f32 * 0.06 - slope * slope * (0.13 + k as f32 * 0.023)
                + ridge(x, k as u32 + 1)
        });
        for j in 0..H {
            let y = j as f32 / H as f32;
            let seed = j * W + i;
            let grain = noise(seed) * 6.;
            let level = (y * 6.1).min(3.999);
            let a = level as usize;
            let d = ((x - 0.61) * 1.6).hypot(y - 0.54);
            let glow = 1. / (1. + d * d * 49.);
            let star = if noise(seed + W * H) > 0.4996 {
                (0.42 - y).max(0.) * 420.
            } else {
                0.
            };
            let layer = edges.iter().rposition(|edge| y >= *edge);
            let mut pixel = [255; 4];
            for c in 0..3 {
                let value = if let Some(k) = layer {
                    hills[k][c] + (y - edges[k]) * 65. + glow * (5 - k) as f32 * 9.
                } else if d < 0.032 {
                    [255., 246., 216.][c]
                } else {
                    sky[a][c]
                        + (sky[a + 1][c] - sky[a][c]) * level.fract()
                        + glow * [75., 44., 13.][c]
                        + star
                };
                pixel[c] = (value + grain) as u8;
            }
            canvas.put_pixel(i, j, Rgba(pixel));
        }
    }
    texture(canvas)
}
