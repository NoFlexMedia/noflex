// SPDX-License-Identifier: AGPL-3.0-only

//! A still's optimized copy as a JPEG, for a library whose storage saver
//! keeps JPEG: jpegli's encoder through zenjpeg, in process, from the RGB
//! ffmpeg decodes the original to.
//!
//! It carries what an AVIF copy does ([`avif::extras`]): the EXIF marked
//! upright, the XMP and the colour profile. A gain map goes in as Ultra
//! HDR's ISO 21496-1 form: a second JPEG after the photo, listed in an MPF
//! index, holding the map and its metadata in an APP2 segment, with the
//! photo naming the standard in one of its own. The XMP keeps nothing that
//! says where the original's parts lay, as this file's lie elsewhere.

use std::path::Path;

use noflex_core::jpeg::{self, Chroma, PhotoExtras};

use super::{
    avif::{self, Copy},
    encode::{self, EncodeError},
    still::Still,
};

/// The quality and chroma a JPEG copy is encoded at, scoring what an AVIF
/// copy does (`docs/IMAGE_ENCODING.md`).
pub const STILL_JPEG_QUALITY: u8 = 92;
pub const STILL_JPEG_CHROMA: Chroma = Chroma::Full;

/// The APP2 identifier of ISO 21496-1's gain map metadata.
const ISO_GAIN_MAP: &[u8] = b"urn:iso:std:iso:ts:21496:-1\0";

/// The JPEG copy of `still`, an upload shown at `shown`, at most
/// `max_pixels`, at `quality` with `chroma`.
///
/// # Errors
/// The picture couldn't be decoded or encoded; the metadata and gain map
/// never fail it.
pub async fn optimized_jpeg(
    ffmpeg: &Path,
    still: &Still,
    shown: Option<(u32, u32)>,
    max_pixels: Option<u64>,
    (quality, chroma): (u8, Chroma),
) -> Result<Copy, EncodeError> {
    let ppm = encode::still_ppm(ffmpeg, still.input(&[]).await?, max_pixels, false).await?;
    let (width, height, _) =
        ppm_pixels(&ppm).ok_or_else(|| EncodeError::Failed("no picture".into()))?;
    let (embedded, found) = avif::extras(still).await;
    let mut extras = PhotoExtras {
        exif: embedded.exif,
        xmp: embedded
            .xmp
            .and_then(|xmp| noflex_photos::strip::without_layout(&xmp)),
        icc: embedded.icc,
        ..PhotoExtras::default()
    };
    if let Some(found) = found {
        let map = async {
            let map = avif::gain_map_pixels(ffmpeg, still.ingest(), &found, shown, (width, height))
                .await?;
            let mut metadata = ISO_GAIN_MAP.to_vec();
            metadata.extend(found.metadata.write());
            tokio::task::spawn_blocking(move || match map.pix_fmt {
                "gray" => jpeg::encode_gray(&map.pixels, map.size, quality, vec![metadata]),
                _ => jpeg::encode_photo(
                    &map.pixels,
                    map.size,
                    quality,
                    chroma,
                    PhotoExtras {
                        app2: vec![metadata],
                        ..PhotoExtras::default()
                    },
                ),
            })
            .await
            .map_err(|e| EncodeError::Failed(e.to_string()))?
            .map_err(|e| EncodeError::Failed(e.to_string()))
        };
        match map.await {
            Ok(map) => {
                // The photo names the standard; its version is all it says.
                let mut version = ISO_GAIN_MAP.to_vec();
                version.extend([0, 0, 0, 0]);
                extras.app2.push(version);
                extras.gain_map = Some(map);
            }
            Err(error) => {
                tracing::info!(%error, "photos: a JPEG copy leaves its gain map out");
            }
        }
    }
    let bytes = tokio::task::spawn_blocking(move || {
        let (width, height, rgb) = ppm_pixels(&ppm).expect("read above");
        jpeg::encode_photo(rgb, (width, height), quality, chroma, extras)
    })
    .await
    .map_err(|e| EncodeError::Failed(e.to_string()))?
    .map_err(|e| EncodeError::Failed(e.to_string()))?;
    Ok(Copy {
        bytes,
        width,
        height,
    })
}

/// A binary PPM's size and pixels, as ffmpeg writes one: `P6`, the width,
/// the height and 255, each followed by one whitespace byte.
pub(super) fn ppm_pixels(ppm: &[u8]) -> Option<(u32, u32, &[u8])> {
    let mut fields = Vec::with_capacity(4);
    let mut at = 0;
    while fields.len() < 4 {
        while ppm.get(at)?.is_ascii_whitespace() {
            at += 1;
        }
        let start = at;
        while !ppm.get(at)?.is_ascii_whitespace() {
            at += 1;
        }
        fields.push(std::str::from_utf8(&ppm[start..at]).ok()?);
    }
    let pixels = ppm.get(at + 1..)?;
    let (width, height) = (
        fields[1].parse::<u32>().ok()?,
        fields[2].parse::<u32>().ok()?,
    );
    let len = usize::try_from(u64::from(width) * u64::from(height) * 3).ok()?;
    (fields[0] == "P6" && fields[3] == "255" && pixels.len() == len)
        .then_some((width, height, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ppm_is_read_only_whole() {
        let mut ppm = b"P6\n2 1\n255\n".to_vec();
        ppm.extend([1, 2, 3, 4, 5, 6]);
        assert_eq!(ppm_pixels(&ppm), Some((2, 1, &[1, 2, 3, 4, 5, 6][..])));
        assert_eq!(ppm_pixels(&ppm[..ppm.len() - 1]), None);
        assert_eq!(ppm_pixels(b"P5\n1 1\n255\n\0"), None);
    }
}
