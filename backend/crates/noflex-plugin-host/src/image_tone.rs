// SPDX-License-Identifier: AGPL-3.0-only
//
// Whether a logo's marks are light or dark, read from its pixels alone so
// any provider's artwork gets a tile it shows on. The thresholds were set
// against some 190 studio and network logos drawn on
// NoFlex's near-black and on an off-white tile.

use std::io::Cursor;

use image::{ImageReader, Limits};

/// How light an image's marks are, and so the tile it reads on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageTone {
    /// Light marks: draw it on a dark tile.
    Light,
    /// Dark or colourful marks: draw it on a light tile.
    Dark,
    /// Near-white and near-black both meet the background, so either
    /// tile loses part of it: draw it on a mid tone.
    Mixed,
}

/// The CIE L* (0 to 100) at or above which the mean of a logo's marks
/// reads better on a dark tile. Below it, colourful mid tones (Netflix's
/// red, Prime Video's blue) keep more contrast on a light one.
const LIGHT_MEAN: f32 = 60.0;
/// L* at or above which an edge pixel vanishes into an off-white tile.
const NEAR_WHITE: f32 = 80.0;
/// L* at or below which an edge pixel vanishes into NoFlex's near-black.
const NEAR_BLACK: f32 = 25.0;
/// The share of a logo's outline a tile may swallow. History's dark
/// wordmark under its gold H is a third of its outline and reads as
/// missing on a dark tile; atv's light "tv", 9%, is still read.
const MAX_LOST: f32 = 0.15;
/// Alpha below which a pixel counts as background when finding the
/// outline. Fainter pixels (antialiasing, a glow) aren't the outline.
const OPAQUE: u8 = 128;
/// Larger images are scaled down first: tone needs no detail, and a
/// provider's original could be thousands of pixels across.
const MAX_SIDE: u32 = 512;

/// The tone of an encoded image, or none when it can't be decoded or
/// shows nothing.
///
/// The marks' mean lightness (the alpha-weighted luminance of every pixel
/// with any opacity) picks the tile that contrasts with them; that tile is
/// passed over when too much of the logo's outline (its opaque pixels
/// touching transparency or the image's border) would vanish into it. A dark badge
/// with white lettering (ABC's disc) is judged by its rim, which is what
/// meets the tile. An opaque image's outline is its border.
#[must_use]
pub fn measure(bytes: &[u8]) -> Option<ImageTone> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 << 20);
    reader.limits(limits);
    let decoded = reader.decode().ok()?;
    let decoded = if decoded.width().max(decoded.height()) > MAX_SIDE {
        decoded.thumbnail(MAX_SIDE, MAX_SIDE)
    } else {
        decoded
    };
    tone_of(&decoded.into_rgba8())
}

fn tone_of(img: &image::RgbaImage) -> Option<ImageTone> {
    let linear: [f32; 256] = std::array::from_fn(|v| srgb_to_linear(v as f32 / 255.0));
    let (width, height) = img.dimensions();
    let alpha = |x: u32, y: u32| img.get_pixel(x, y)[3];
    let (mut weight, mut luminance) = (0.0f32, 0.0f32);
    let (mut rim, mut near_white, mut near_black) = (0.0f32, 0.0f32, 0.0f32);
    for (x, y, pixel) in img.enumerate_pixels() {
        let [r, g, b, a] = pixel.0;
        if a == 0 {
            continue;
        }
        let w = f32::from(a) / 255.0;
        let y_lin =
            0.2126 * linear[r as usize] + 0.7152 * linear[g as usize] + 0.0722 * linear[b as usize];
        weight += w;
        luminance += w * y_lin;
        let edge = a >= OPAQUE
            && (x == 0
                || y == 0
                || x + 1 == width
                || y + 1 == height
                || alpha(x - 1, y) < OPAQUE
                || alpha(x + 1, y) < OPAQUE
                || alpha(x, y - 1) < OPAQUE
                || alpha(x, y + 1) < OPAQUE);
        if edge {
            let l = lightness(y_lin);
            rim += w;
            if l >= NEAR_WHITE {
                near_white += w;
            } else if l <= NEAR_BLACK {
                near_black += w;
            }
        }
    }
    if weight <= 0.0 {
        return None;
    }
    let (lost_on_light, lost_on_dark) = if rim > 0.0 {
        (near_white / rim, near_black / rim)
    } else {
        (0.0, 0.0)
    };
    let mean = lightness(luminance / weight);
    let preferred = if mean >= LIGHT_MEAN {
        [
            (ImageTone::Light, lost_on_dark),
            (ImageTone::Dark, lost_on_light),
        ]
    } else {
        [
            (ImageTone::Dark, lost_on_light),
            (ImageTone::Light, lost_on_dark),
        ]
    };
    Some(
        preferred
            .into_iter()
            .find(|(_, lost)| *lost < MAX_LOST)
            .map_or(ImageTone::Mixed, |(tone, _)| tone),
    )
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// CIE L* of a relative luminance, so thresholds read as perceived
/// lightness.
fn lightness(y: f32) -> f32 {
    if y > 216.0 / 24389.0 {
        116.0 * y.cbrt() - 16.0
    } else {
        y * 24389.0 / 27.0
    }
}

#[cfg(test)]
mod tests {
    use image::{Rgba, RgbaImage};

    use super::*;

    /// A 60×30 transparent image with `mark` filled in.
    fn drawn(mark: impl Fn(u32, u32) -> Option<[u8; 4]>) -> RgbaImage {
        RgbaImage::from_fn(60, 30, |x, y| Rgba(mark(x, y).unwrap_or([0, 0, 0, 0])))
    }

    fn inside(x: u32, y: u32, x0: u32, y0: u32, x1: u32, y1: u32) -> bool {
        (x0..x1).contains(&x) && (y0..y1).contains(&y)
    }

    fn encoded(img: &RgbaImage) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn a_white_wordmark_goes_on_a_dark_tile() {
        let img = drawn(|x, y| inside(x, y, 10, 10, 50, 20).then_some([250, 250, 250, 255]));
        assert_eq!(measure(&encoded(&img)), Some(ImageTone::Light));
    }

    #[test]
    fn black_and_colourful_marks_go_on_a_light_tile() {
        let black = drawn(|x, y| inside(x, y, 10, 10, 50, 20).then_some([10, 10, 10, 255]));
        assert_eq!(measure(&encoded(&black)), Some(ImageTone::Dark));
        // Netflix's red: mid lightness, more contrast on light.
        let red = drawn(|x, y| inside(x, y, 10, 10, 50, 20).then_some([229, 9, 20, 255]));
        assert_eq!(measure(&encoded(&red)), Some(ImageTone::Dark));
    }

    #[test]
    fn a_badge_is_judged_by_its_rim() {
        // White letters inside a black disc meet the tile only as black.
        let badge = drawn(|x, y| {
            if inside(x, y, 20, 12, 40, 18) {
                Some([255, 255, 255, 255])
            } else {
                inside(x, y, 10, 5, 50, 25).then_some([12, 14, 20, 255])
            }
        });
        assert_eq!(measure(&encoded(&badge)), Some(ImageTone::Dark));
    }

    #[test]
    fn white_beside_black_on_nothing_is_mixed() {
        let split = drawn(|x, y| {
            if inside(x, y, 5, 5, 28, 25) {
                Some([255, 255, 255, 255])
            } else {
                inside(x, y, 32, 5, 55, 25).then_some([0, 0, 0, 255])
            }
        });
        assert_eq!(measure(&encoded(&split)), Some(ImageTone::Mixed));
    }

    #[test]
    fn faint_pixels_count_by_their_opacity() {
        // A black mark under a wide, barely-there white glow stays dark.
        let glow = drawn(|x, y| {
            if inside(x, y, 20, 10, 40, 20) {
                Some([0, 0, 0, 255])
            } else {
                Some([255, 255, 255, 6])
            }
        });
        assert_eq!(tone_of(&glow), Some(ImageTone::Dark));
    }

    #[test]
    fn nothing_to_see_has_no_tone() {
        assert_eq!(tone_of(&drawn(|_, _| None)), None);
        assert_eq!(measure(b"not an image"), None);
    }
}
