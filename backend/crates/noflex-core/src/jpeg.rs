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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_buffer_is_an_error() {
        assert!(encode_rgb(&[0; 3 * 4], 4, 4, 80).is_err());
    }
}
