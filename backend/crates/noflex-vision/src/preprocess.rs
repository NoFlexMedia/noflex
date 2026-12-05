// SPDX-License-Identifier: AGPL-3.0-only

//! Turning pixels into the planar float tensors vision graphs take.

use image::{RgbImage, imageops::FilterType};

use crate::Tensor;

/// ImageNet's per-channel mean and deviation, RGB, on a 0–1 scale.
pub const IMAGENET_MEAN: [f32; 3] = [0.485, 0.456, 0.406];
pub const IMAGENET_STD: [f32; 3] = [0.229, 0.224, 0.225];

/// How a graph wants its channels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Normalize {
    /// Multiplies each 0–255 value first.
    pub scale: f32,
    /// Then each channel, in the order the graph takes them, has its mean
    /// taken off and is divided by its deviation.
    pub mean: [f32; 3],
    pub std: [f32; 3],
    /// Blue, green, red, as OpenCV and Paddle graphs take them.
    pub bgr: bool,
}

impl Normalize {
    /// 0–1, then ImageNet's statistics.
    pub const IMAGENET: Self = Self {
        scale: 1.0 / 255.0,
        mean: IMAGENET_MEAN,
        std: IMAGENET_STD,
        bgr: false,
    };
}

/// `picture` as a `[1, 3, height, width]` tensor.
pub fn to_tensor(picture: &RgbImage, normalize: Normalize) -> Tensor {
    let (width, height) = picture.dimensions();
    let plane = (width * height) as usize;
    let mut data = vec![0.0; plane * 3];
    for (index, pixel) in picture.pixels().enumerate() {
        for channel in 0..3 {
            let source = if normalize.bgr { 2 - channel } else { channel };
            let value = f32::from(pixel.0[source]) * normalize.scale;
            data[channel * plane + index] =
                (value - normalize.mean[channel]) / normalize.std[channel];
        }
    }
    Tensor::f32([1, 3, height as usize, width as usize], data)
}

/// `picture` stretched to exactly `width` by `height`.
pub fn resize(picture: &RgbImage, width: u32, height: u32) -> RgbImage {
    if picture.dimensions() == (width, height) {
        return picture.clone();
    }
    image::imageops::resize(picture, width, height, FilterType::Triangle)
}

/// `picture` shrunk to fit `side` square, anchored top left, the rest black,
/// and the factor that maps the square's pixels back to the picture's.
pub fn letterbox(picture: &RgbImage, side: u32) -> (RgbImage, f32) {
    let (width, height) = picture.dimensions();
    let scale = side as f32 / width.max(height) as f32;
    let fitted = resize(
        picture,
        ((width as f32 * scale).round() as u32).clamp(1, side),
        ((height as f32 * scale).round() as u32).clamp(1, side),
    );
    let mut square = RgbImage::new(side, side);
    image::imageops::replace(&mut square, &fitted, 0, 0);
    (square, 1.0 / scale)
}

/// The part of `picture` inside the fractional box, at least a pixel.
pub fn crop(picture: &RgbImage, x: f32, y: f32, width: f32, height: f32) -> RgbImage {
    let (w, h) = picture.dimensions();
    let left = ((x.max(0.0) * w as f32) as u32).min(w - 1);
    let top = ((y.max(0.0) * h as f32) as u32).min(h - 1);
    let right = (((x + width).min(1.0) * w as f32).ceil() as u32).clamp(left + 1, w);
    let bottom = (((y + height).min(1.0) * h as f32).ceil() as u32).clamp(top + 1, h);
    image::imageops::crop_imm(picture, left, top, right - left, bottom - top).to_image()
}

/// Bilinear sample of `picture` at a real-valued position; black outside.
pub fn sample(picture: &RgbImage, x: f32, y: f32) -> [f32; 3] {
    let (width, height) = picture.dimensions();
    if x < -1.0 || y < -1.0 || x > width as f32 || y > height as f32 {
        return [0.0; 3];
    }
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let at = |px: f32, py: f32| -> [f32; 3] {
        if px < 0.0 || py < 0.0 || px >= width as f32 || py >= height as f32 {
            return [0.0; 3];
        }
        let p = picture.get_pixel(px as u32, py as u32).0;
        [f32::from(p[0]), f32::from(p[1]), f32::from(p[2])]
    };
    let (a, b, c, d) = (
        at(x0, y0),
        at(x0 + 1.0, y0),
        at(x0, y0 + 1.0),
        at(x0 + 1.0, y0 + 1.0),
    );
    let mut out = [0.0; 3];
    for i in 0..3 {
        let top = a[i] * (1.0 - fx) + b[i] * fx;
        let bottom = c[i] * (1.0 - fx) + d[i] * fx;
        out[i] = top * (1.0 - fy) + bottom * fy;
    }
    out
}

#[cfg(test)]
mod tests {
    use image::Rgb;

    use super::*;

    #[test]
    fn tensors_are_planar_and_normalized() {
        let picture = RgbImage::from_fn(2, 1, |x, _| {
            if x == 0 {
                Rgb([255, 0, 0])
            } else {
                Rgb([0, 0, 255])
            }
        });
        let half = Normalize {
            scale: 1.0 / 255.0,
            mean: [0.5; 3],
            std: [0.5; 3],
            bgr: false,
        };
        let tensor = to_tensor(&picture, half);
        assert_eq!(tensor.shape, [1, 3, 1, 2]);
        // Red plane, then green, then blue.
        assert_eq!(tensor.as_f32().unwrap(), [1.0, -1.0, -1.0, -1.0, -1.0, 1.0]);
        let swapped = to_tensor(&picture, Normalize { bgr: true, ..half });
        assert_eq!(
            swapped.as_f32().unwrap(),
            [-1.0, 1.0, -1.0, -1.0, 1.0, -1.0]
        );
    }

    #[test]
    fn letterboxing_keeps_the_aspect_and_says_how_to_scale_back() {
        let picture = RgbImage::from_pixel(400, 200, Rgb([255, 255, 255]));
        let (square, back) = letterbox(&picture, 100);
        assert_eq!(square.dimensions(), (100, 100));
        assert_eq!(back, 4.0);
        assert_eq!(square.get_pixel(99, 49).0, [255, 255, 255]);
        assert_eq!(square.get_pixel(50, 51).0, [0, 0, 0]);
    }

    #[test]
    fn crops_clamp_to_the_picture() {
        let picture = RgbImage::new(100, 50);
        assert_eq!(crop(&picture, 0.5, 0.5, 1.0, 1.0).dimensions(), (50, 25));
        assert_eq!(crop(&picture, -0.2, 0.0, 0.0, 0.0).dimensions(), (1, 1));
    }

    #[test]
    fn samples_interpolate_between_pixels() {
        let picture = RgbImage::from_fn(2, 1, |x, _| Rgb([(x * 100) as u8, 0, 0]));
        assert_eq!(sample(&picture, 0.5, 0.0)[0], 50.0);
        assert_eq!(sample(&picture, -5.0, 0.0), [0.0; 3]);
    }
}
