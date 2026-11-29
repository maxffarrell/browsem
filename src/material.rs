use gpui_kit::RenderImage;
use image::{Frame, Rgba, RgbaImage, imageops};
use std::sync::Arc;

pub fn texture(mut pixels: RgbaImage) -> Arc<RenderImage> {
    // GPUI textures take premultiplied BGRA.
    for pixel in pixels.pixels_mut() {
        let a = u16::from(pixel[3]);
        let r = (u16::from(pixel[0]) * a / 255) as u8;
        let g = (u16::from(pixel[1]) * a / 255) as u8;
        let b = (u16::from(pixel[2]) * a / 255) as u8;
        *pixel = Rgba([b, g, r, pixel[3]]);
    }
    Arc::new(RenderImage::new(smallvec::smallvec![Frame::new(pixels)]))
}

pub type Icon = [Arc<RenderImage>; 4];

pub fn icon(image: &RgbaImage) -> Icon {
    let pixels = imageops::resize(image, 40, 40, imageops::FilterType::Lanczos3);
    let mut padded = RgbaImage::new(56, 56);
    imageops::replace(&mut padded, &pixels, 8, 8);
    [0.0, 1.1, 2.6, 4.4].map(|sigma| {
        texture(if sigma == 0.0 {
            padded.clone()
        } else {
            imageops::blur(&padded, sigma)
        })
    })
}

pub fn default_icon(seed: &str) -> Icon {
    let hash = seed.bytes().fold(0u32, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(u32::from(byte))
    });
    let palette = [
        [138, 204, 215],
        [186, 172, 242],
        [236, 160, 132],
        [173, 220, 171],
        [234, 201, 136],
    ];
    let color = palette[(hash as usize) % palette.len()];
    let pixels = RgbaImage::from_fn(40, 40, |x, y| {
        let x = x as f32 - 19.5;
        let y = y as f32 - 19.5;
        let edge = (16.0 - x.hypot(y)).clamp(0.0, 1.0);
        let mark = ((x.abs() - 4.0).abs() < 1.0 && y.abs() < 8.0)
            || ((y.abs() - 4.0).abs() < 1.0 && x.abs() < 8.0);
        let [r, g, b] = if mark { [37, 47, 63] } else { color };
        Rgba([r, g, b, (edge * 255.0) as u8])
    });
    icon(&pixels)
}

pub fn frosted(image: Option<&RgbaImage>) -> Arc<RenderImage> {
    let source = image
        .map(|image| imageops::resize(image, 192, 120, imageops::FilterType::Triangle))
        .unwrap_or_else(|| {
            RgbaImage::from_fn(192, 120, |x, y| {
                let light =
                    (1.0 - ((x as f32 - 53.0) / 140.0).hypot((y as f32 - 28.0) / 120.0)).max(0.0);
                Rgba([
                    (19.0 + 29.0 * light) as u8,
                    (28.0 + 42.0 * light) as u8,
                    (40.0 + 50.0 * light) as u8,
                    255,
                ])
            })
        });
    let mut blur = imageops::resize(
        &imageops::blur(&source, 9.0),
        512,
        384,
        imageops::FilterType::Triangle,
    );
    for (x, y, pixel) in blur.enumerate_pixels_mut() {
        let grain = (x.wrapping_mul(3759) ^ y.wrapping_mul(5903)).wrapping_mul(0x45d9f3b) % 5;
        for (index, base) in [20.0, 23.0, 25.0].into_iter().enumerate() {
            pixel[index] = (base * 0.87 + f32::from(pixel[index]) * 0.13 + grain as f32 - 2.0)
                .clamp(0.0, 255.0) as u8;
        }
        pixel[3] = 255;
    }
    texture(blur)
}
