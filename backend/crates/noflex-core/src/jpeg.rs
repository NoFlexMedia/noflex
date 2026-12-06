// SPDX-License-Identifier: AGPL-3.0-only
//
// The JPEGs the server encodes itself, rather than through ffmpeg: zenjpeg,
// a Rust port of jpegli's encoder, which `docs/IMAGE_ENCODING.md` measured
// within a point of C++ jpegli and at 80–90% of the `image` crate's bytes
// for the same SSIMULACRA2, as fast. Not the `jpegli` crate: its C++ build
// breaks `cargo zigbuild`'s link.

use zenjpeg::encoder::{ChromaSubsampling, EncoderConfig, PixelLayout, Unstoppable};

/// Why [`encode_rgb`] failed.
#[derive(Debug, thiserror::Error)]
#[error("JPEG encode failed: {0}")]
pub struct JpegError(String);

/// Encode tightly packed 8-bit sRGB pixels, `width * height * 3` bytes, as a
/// progressive 4:4:4 JPEG. `quality` is libjpeg's 1–100 scale, which jpegli
/// maps onto its own perceptual tables: 80 reads about SSIMULACRA2 80.
///
/// # Errors
/// [`JpegError`] when `rgb` doesn't hold `width * height` pixels or a side
/// is zero.
pub fn encode_rgb(rgb: &[u8], width: u32, height: u32, quality: u8) -> Result<Vec<u8>, JpegError> {
    // 4:4:4: with jpegli's adaptive quantization, 4:2:0 saved little or
    // nothing at any quality measured, and capped how high one could reach.
    let config =
        EncoderConfig::ycbcr(f32::from(quality), ChromaSubsampling::None).progressive(true);
    let fail = |e: zenjpeg::encoder::Error| JpegError(e.to_string());
    let mut encoder = config
        .encode_from_bytes(width, height, PixelLayout::Rgb8Srgb)
        .map_err(fail)?;
    encoder.push_packed(rgb, Unstoppable).map_err(fail)?;
    encoder.finish().map_err(fail)
}

/// How finely a photo's colour is kept: every pixel's (4:4:4), or one per
/// two by two (4:2:0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chroma {
    Full,
    Quarter,
}

/// What a photo's JPEG carries beside its picture.
#[derive(Debug, Clone, Default)]
pub struct PhotoExtras {
    /// EXIF from its TIFF header on, at most 65,527 bytes, which APP1 holds.
    pub exif: Option<Vec<u8>>,
    /// An XMP packet, at most 65,502 bytes; longer ones aren't carried.
    pub xmp: Option<Vec<u8>>,
    pub icc: Option<Vec<u8>>,
    /// APP2 segments' contents, each with its identifier.
    pub app2: Vec<Vec<u8>>,
    /// A secondary picture, itself a whole JPEG, put after the photo and
    /// listed in an MPF index: an Ultra HDR gain map.
    pub gain_map: Option<Vec<u8>>,
}

/// The most EXIF an APP1 segment holds, after its `Exif\0\0`.
const MAX_EXIF: usize = 65_533 - 6;
/// The most XMP an APP1 segment holds, after its namespace.
const MAX_XMP: usize = 65_533 - 29;

/// Encode `rgb`, tightly packed 8-bit pixels of `width` by `height`, as a
/// progressive JPEG at `quality` with `chroma`, carrying `extras`. EXIF or
/// XMP too long for its segment is left out.
///
/// # Errors
/// [`JpegError`] when `rgb` doesn't hold `width * height` pixels or a side
/// is zero.
pub fn encode_photo(
    rgb: &[u8],
    (width, height): (u32, u32),
    quality: u8,
    chroma: Chroma,
    extras: PhotoExtras,
) -> Result<Vec<u8>, JpegError> {
    let subsampling = match chroma {
        Chroma::Full => ChromaSubsampling::None,
        Chroma::Quarter => ChromaSubsampling::Quarter,
    };
    let mut config = EncoderConfig::ycbcr(f32::from(quality), subsampling).progressive(true);
    for app2 in extras.app2 {
        config = config.add_segment(0xE2, app2);
    }
    if let Some(gain_map) = extras.gain_map {
        config = config.add_gainmap(gain_map);
    }
    let mut request = config.request();
    if let Some(exif) = extras.exif.filter(|e| e.len() <= MAX_EXIF) {
        request = request.exif(zenjpeg::encoder::Exif::raw(exif));
    }
    if let Some(xmp) = extras.xmp.filter(|x| x.len() <= MAX_XMP) {
        request = request.xmp_owned(xmp);
    }
    if let Some(icc) = extras.icc {
        request = request.icc_profile_owned(icc);
    }
    let fail = |e: zenjpeg::encoder::Error| JpegError(e.to_string());
    let mut encoder = request
        .encode_from_bytes(width, height, PixelLayout::Rgb8Srgb)
        .map_err(fail)?;
    encoder.push_packed(rgb, Unstoppable).map_err(fail)?;
    encoder.finish().map_err(fail)
}

/// Encode `gray`, one 8-bit channel of `width` by `height`, as a
/// progressive JPEG at `quality`, carrying `app2`'s segments: an Ultra HDR
/// gain map of one channel.
///
/// # Errors
/// [`JpegError`] when `gray` doesn't hold `width * height` pixels.
pub fn encode_gray(
    gray: &[u8],
    (width, height): (u32, u32),
    quality: u8,
    app2: Vec<Vec<u8>>,
) -> Result<Vec<u8>, JpegError> {
    let mut config = EncoderConfig::grayscale(f32::from(quality)).progressive(true);
    for segment in app2 {
        config = config.add_segment(0xE2, segment);
    }
    let fail = |e: zenjpeg::encoder::Error| JpegError(e.to_string());
    let mut encoder = config
        .encode_from_bytes(width, height, PixelLayout::Gray8Srgb)
        .map_err(fail)?;
    encoder.push_packed(gray, Unstoppable).map_err(fail)?;
    encoder.finish().map_err(fail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_buffer_is_an_error() {
        assert!(encode_rgb(&[0; 3 * 4], 4, 4, 80).is_err());
    }
}
