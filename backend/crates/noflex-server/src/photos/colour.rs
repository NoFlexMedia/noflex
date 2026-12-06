// SPDX-License-Identifier: AGPL-3.0-only

//! Bringing a photo's colours into sRGB for the pictures made of it.
//!
//! An iPhone's photos are Display P3, and many cameras' Adobe RGB, which
//! their ICC profile says. Decoders hand over the numbers as stored, so a
//! picture made from them and shown as sRGB loses saturation: P3's red
//! shows as sRGB's duller one. Thumbnails, previews and an edit's render
//! carry no profile (public links serve them, and browsers assume sRGB),
//! so their pixels are converted instead. An optimized copy keeps the
//! original's profile and its numbers as they are.

use image::{DynamicImage, RgbImage};
use moxcms::{ColorProfile, DataColorSpace, Layout, TransformOptions};

/// `picture` converted from the RGB profile `icc` to sRGB. A profile that
/// isn't RGB or doesn't parse, or one that converts to sRGB unchanged,
/// leaves it as it is.
pub fn to_srgb(picture: DynamicImage, icc: &[u8]) -> DynamicImage {
    let Ok(source) = ColorProfile::new_from_slice(icc) else {
        return picture;
    };
    if source.color_space != DataColorSpace::Rgb {
        return picture;
    }
    let Ok(transform) = source.create_transform_8bit(
        Layout::Rgb,
        &ColorProfile::new_srgb(),
        Layout::Rgb,
        TransformOptions::default(),
    ) else {
        return picture;
    };
    // An sRGB profile, whatever it calls itself, maps colours and a grey
    // ramp onto themselves. Not the primaries: a wider gamut's clip to
    // sRGB's.
    let probe: Vec<u8> = [
        [200, 40, 40],
        [40, 200, 40],
        [40, 40, 200],
        [16, 16, 16],
        [64, 64, 64],
        [128, 128, 128],
        [224, 224, 224],
    ]
    .concat();
    let mut mapped = vec![0u8; probe.len()];
    if transform.transform(&probe, &mut mapped).is_err()
        || probe.iter().zip(&mapped).all(|(a, b)| a.abs_diff(*b) <= 1)
    {
        return picture;
    }
    let rgb = picture.into_rgb8();
    let (width, height) = rgb.dimensions();
    let mut out = vec![0u8; rgb.len()];
    match transform.transform(rgb.as_raw(), &mut out) {
        Ok(()) => RgbImage::from_raw(width, height, out)
            .map(DynamicImage::ImageRgb8)
            .unwrap_or(DynamicImage::ImageRgb8(rgb)),
        Err(_) => DynamicImage::ImageRgb8(rgb),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_p3_red_comes_out_as_srgb_s_most_saturated_red() {
        let p3 = ColorProfile::new_display_p3()
            .encode()
            .expect("a P3 profile");
        let red = DynamicImage::ImageRgb8(RgbImage::from_pixel(4, 4, image::Rgb([200, 40, 40])));
        let out = to_srgb(red, &p3).into_rgb8();
        let pixel = out.get_pixel(0, 0).0;
        // P3's red is outside sRGB: more red, less green and blue.
        assert!(
            pixel[0] > 200 && pixel[1] < 40 && pixel[2] < 40,
            "{pixel:?}"
        );
    }

    #[test]
    fn srgb_and_unreadable_profiles_change_nothing() {
        let picture =
            DynamicImage::ImageRgb8(RgbImage::from_pixel(2, 2, image::Rgb([200, 40, 40])));
        let srgb = ColorProfile::new_srgb().encode().expect("an sRGB profile");
        assert_eq!(to_srgb(picture.clone(), &srgb), picture);
        assert_eq!(to_srgb(picture.clone(), b"not a profile"), picture);
    }
}
