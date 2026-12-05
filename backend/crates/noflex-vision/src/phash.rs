// SPDX-License-Identifier: AGPL-3.0-only

//! A 64-bit perceptual hash: the signs of a picture's lowest frequencies
//! against their median, which survive resizing, recompression and small
//! edits. Two pictures a few bits apart are the same picture.

use image::{RgbImage, imageops::FilterType};

/// The side the picture is shrunk to before its frequencies are taken.
const SIDE: usize = 32;
/// The side of the block of lowest frequencies kept.
const KEPT: usize = 8;

/// The picture's hash.
pub fn phash(picture: &RgbImage) -> u64 {
    let small = image::imageops::resize(picture, SIDE as u32, SIDE as u32, FilterType::Triangle);
    let luma: Vec<f32> = small
        .pixels()
        .map(|p| 0.299 * f32::from(p.0[0]) + 0.587 * f32::from(p.0[1]) + 0.114 * f32::from(p.0[2]))
        .collect();
    let cosines: Vec<f32> = (0..KEPT * SIDE)
        .map(|i| {
            let (frequency, position) = (i / SIDE, i % SIDE);
            (std::f32::consts::PI * frequency as f32 * (2 * position + 1) as f32
                / (2 * SIDE) as f32)
                .cos()
        })
        .collect();
    let mut coefficients = [0f32; KEPT * KEPT];
    for u in 0..KEPT {
        for v in 0..KEPT {
            let mut sum = 0.0;
            for y in 0..SIDE {
                for x in 0..SIDE {
                    sum += luma[y * SIDE + x] * cosines[u * SIDE + y] * cosines[v * SIDE + x];
                }
            }
            coefficients[u * KEPT + v] = sum;
        }
    }
    // The constant term says only how bright the picture is.
    let mut sorted = coefficients[1..].to_vec();
    sorted.sort_by(f32::total_cmp);
    let median = sorted[sorted.len() / 2];
    coefficients
        .iter()
        .enumerate()
        .fold(0u64, |hash, (bit, value)| {
            if *value > median {
                hash | (1 << bit)
            } else {
                hash
            }
        })
}

/// How many bits two hashes differ in.
pub fn distance(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

#[cfg(test)]
mod tests {
    use image::Rgb;

    use super::*;

    fn scene(width: u32, height: u32, shift: u8) -> RgbImage {
        RgbImage::from_fn(width, height, |x, y| {
            let u = x as f32 / width as f32;
            let v = y as f32 / height as f32;
            let value = ((u * 7.0).sin() * (v * 5.0).cos() * 120.0 + 128.0) as u8;
            Rgb([value.saturating_add(shift), value, 255 - value])
        })
    }

    #[test]
    fn a_resized_or_brightened_copy_hashes_alike() {
        let original = phash(&scene(640, 480, 0));
        assert!(distance(original, phash(&scene(320, 240, 0))) <= 4);
        assert!(distance(original, phash(&scene(640, 480, 20))) <= 4);
    }

    #[test]
    fn different_pictures_hash_apart() {
        let other = RgbImage::from_fn(640, 480, |x, y| {
            Rgb([((x * y) % 256) as u8, (x % 256) as u8, (y % 256) as u8])
        });
        assert!(distance(phash(&scene(640, 480, 0)), phash(&other)) > 16);
    }
}
