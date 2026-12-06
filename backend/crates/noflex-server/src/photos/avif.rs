// SPDX-License-Identifier: AGPL-3.0-only

//! A still's optimized AVIF copy: its picture, its metadata and, where it
//! has one this can carry, its HDR gain map.
//!
//! The picture is ffmpeg's ([`encode::still_av1`]), the metadata and the
//! gain map are read from the original a part at a time
//! ([`Still::read_with`]), and [`noflex_photos::avif::write`] puts them
//! together. The gain map is decoded, turned as the primary image is,
//! shrunk with it to the copy's size, and encoded as AV1 of its own; a map
//! that fails any of that is left out and the copy is SDR, as before.

use std::{path::Path, sync::Arc};

use image::{
    DynamicImage, GrayImage, ImageDecoder as _, ImageReader, imageops::FilterType,
    metadata::Orientation,
};
use noflex_photos::{
    Embedded,
    avif::{Av1Image, GainMapItem, Nclx},
    formats::Container,
    gainmap::{self, Encoding, FoundGainMap, GainMapPicture},
};

use super::{
    encode::{self, EncodeError, Feed},
    still::Still,
};

/// An optimized copy, and the size of its picture.
pub struct Copy {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// The optimized copy of `still`, an upload shown at `shown` (orientation
/// applied), if that's known.
///
/// # Errors
/// The picture couldn't be made or written; the metadata and gain map
/// never fail it.
pub async fn optimized_still(
    ffmpeg: &Path,
    still: &Still,
    shown: Option<(u32, u32)>,
) -> Result<Copy, EncodeError> {
    let picture = encode::still_av1(ffmpeg, still.input(&[]).await?).await?;
    let read = still
        .read_with(|source| {
            let mut embedded = Embedded::read_from(source);
            // The copy's pixels are turned upright already.
            embedded.set_upright();
            (embedded, gainmap::find(source))
        })
        .await;
    let (embedded, found) = match read {
        Ok(read) => read,
        Err(error) => {
            tracing::warn!(%error, "photos: the optimized copy keeps no metadata");
            (Embedded::default(), None)
        }
    };
    let gain_map = match found {
        Some(found) => {
            let size = (picture.width, picture.height);
            match gain_map(ffmpeg, still.ingest(), found, shown, size).await {
                Ok(item) => Some(item),
                Err(error) => {
                    tracing::info!(%error, "photos: an optimized copy leaves its gain map out");
                    None
                }
            }
        }
        None => None,
    };
    let bytes = noflex_photos::avif::write(&picture, Nclx::SRGB, &embedded, gain_map.as_ref())
        .map_err(|e| EncodeError::Failed(e.to_string()))?;
    Ok(Copy {
        bytes,
        width: picture.width,
        height: picture.height,
    })
}

/// `found`'s map as an item for a copy of `copy`'s size, made from a photo
/// shown at `shown`.
async fn gain_map(
    ffmpeg: &Path,
    ingest: &Arc<super::ingest::Ingest>,
    found: FoundGainMap,
    shown: Option<(u32, u32)>,
    copy: (u32, u32),
) -> Result<GainMapItem, EncodeError> {
    let failed = |why: &str| EncodeError::Failed(why.to_string());
    let stored = match found.picture {
        GainMapPicture::Jpeg(jpeg) => decode_jpeg(jpeg).await?,
        GainMapPicture::Heif(heif) => {
            let lease = ingest
                .lend_bytes(heif.into(), "image/heif")
                .await
                .map_err(|e| failed(&e.to_string()))?;
            let input = encode::still_input(Some(Container::Isobmff), Feed::Lease(lease), &[])?;
            let mut output = vec!["-frames:v".to_string(), "1".to_string()];
            output.extend(crate::subprocess::FRAME_TO_STDOUT.map(String::from));
            let stdout = encode::run_on_still(
                ffmpeg,
                input,
                crate::subprocess::TO_RGB,
                &output,
                std::time::Duration::from_secs(60),
            )
            .await?;
            crate::subprocess::frame(&stdout)
                .map_err(|e| failed(&e.to_string()))?
                .map(DynamicImage::ImageRgb8)
                .ok_or_else(|| failed("no gain map frame"))?
        }
    };
    let encoding = found.encoding;
    let orientation =
        Orientation::from_exif(found.orientation).unwrap_or(Orientation::NoTransforms);
    let (pixels, pix_fmt, size) = tokio::task::spawn_blocking(move || {
        let mut map = recode(stored, encoding);
        map.apply_orientation(orientation);
        let (width, height) = target_size((map.width(), map.height()), shown, copy);
        if (width, height) != (map.width(), map.height()) {
            map = map.resize_exact(width, height, FilterType::Lanczos3);
        }
        match map {
            DynamicImage::ImageLuma8(gray) => (gray.into_raw(), "gray", (width, height)),
            other => (other.into_rgb8().into_raw(), "rgb24", (width, height)),
        }
    })
    .await
    .map_err(|e| failed(&e.to_string()))?;
    let image: Av1Image = encode::gain_map_av1(ffmpeg, pixels, pix_fmt, size).await?;
    Ok(GainMapItem {
        image,
        nclx: encode::GAIN_MAP_NCLX,
        metadata: found.metadata,
        alternate: found.alternate,
    })
}

/// A gain map JPEG's pixels as stored, not turned by any EXIF of its own.
async fn decode_jpeg(jpeg: Vec<u8>) -> Result<DynamicImage, EncodeError> {
    tokio::task::spawn_blocking(move || {
        let mut reader = ImageReader::new(std::io::Cursor::new(jpeg));
        reader.set_format(image::ImageFormat::Jpeg);
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(gainmap::MAX_GAIN_MAP_BYTES * 8);
        reader.limits(limits);
        let decoder = reader.into_decoder()?;
        let (width, height) = decoder.dimensions();
        // As large as a photo can be decoded, and no larger.
        if u64::from(width) * u64::from(height) > super::still::MAX_DECODE_PIXELS {
            return Err(image::ImageError::Limits(
                image::error::LimitError::from_kind(image::error::LimitErrorKind::DimensionError),
            ));
        }
        DynamicImage::from_decoder(decoder)
    })
    .await
    .map_err(|e| EncodeError::Failed(e.to_string()))?
    .map_err(|e| EncodeError::Failed(format!("decoding the gain map: {e}")))
}

/// The map's values as ISO 21496-1 codes them, one channel where its
/// channels are all alike.
fn recode(map: DynamicImage, encoding: Encoding) -> DynamicImage {
    let rgb = match map {
        DynamicImage::ImageLuma8(gray) => return DynamicImage::ImageLuma8(lut(gray, encoding)),
        other => other.into_rgb8(),
    };
    if rgb.pixels().all(|p| p[0] == p[1] && p[1] == p[2]) {
        let gray = GrayImage::from_fn(rgb.width(), rgb.height(), |x, y| {
            image::Luma([rgb.get_pixel(x, y)[0]])
        });
        return DynamicImage::ImageLuma8(lut(gray, encoding));
    }
    let mut rgb = rgb;
    if encoding != Encoding::Iso {
        let table: Vec<u8> = (0..=255).map(|v| iso_byte(encoding, v)).collect();
        rgb.pixels_mut()
            .for_each(|p| p.0 = p.0.map(|v| table[usize::from(v)]));
    }
    DynamicImage::ImageRgb8(rgb)
}

fn iso_byte(encoding: Encoding, value: u8) -> u8 {
    (encoding.to_iso(value) * 255.0).round().clamp(0.0, 255.0) as u8
}

fn lut(mut gray: GrayImage, encoding: Encoding) -> GrayImage {
    if encoding != Encoding::Iso {
        let table: Vec<u8> = (0..=255).map(|v| iso_byte(encoding, v)).collect();
        gray.pixels_mut()
            .for_each(|p| p.0[0] = table[usize::from(p.0[0])]);
    }
    gray
}

/// The size a map of `map`'s (turned) size keeps in a copy of `copy`'s size
/// made from a photo shown at `shown`: shrunk as the photo was, never
/// larger than the copy, and never grown.
fn target_size(map: (u32, u32), shown: Option<(u32, u32)>, copy: (u32, u32)) -> (u32, u32) {
    let photo = shown.unwrap_or(map);
    let scale = (f64::from(copy.0) / f64::from(photo.0.max(1)))
        .min(f64::from(copy.0) / f64::from(map.0.max(1)))
        .min(1.0);
    let side = |v: u32| ((f64::from(v) * scale).round() as u32).max(1);
    (side(map.0), side(map.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_map_shrinks_with_its_photo() {
        // A quarter-size map of a 48 MP photo capped to 16 MP.
        assert_eq!(
            target_size((2000, 1500), Some((8000, 6000)), (4618, 3464)),
            (1155, 866)
        );
        // A 12 MP photo isn't capped, so neither is its map.
        assert_eq!(
            target_size((1008, 756), Some((4032, 3024)), (4032, 3024)),
            (1008, 756)
        );
        // A map no smaller than its photo is never larger than the copy.
        assert_eq!(target_size((4000, 3000), None, (2000, 1500)), (2000, 1500));
    }

    #[test]
    fn apple_maps_are_recoded_and_iso_maps_kept() {
        let gray = GrayImage::from_fn(4, 1, |x, _| image::Luma([(x * 85) as u8]));
        let kept = recode(DynamicImage::ImageLuma8(gray.clone()), Encoding::Iso);
        assert_eq!(kept.as_luma8(), Some(&gray));
        let apple = recode(
            DynamicImage::ImageLuma8(gray),
            Encoding::Apple { headroom: 4.0 },
        );
        let values: Vec<u8> = apple
            .as_luma8()
            .expect("gray")
            .pixels()
            .map(|p| p[0])
            .collect();
        assert_eq!((values[0], values[3]), (0, 255));
        // A third of the way in Rec. 709 is an eighth in linear light: a
        // gain of 1.38, 23% of the way to 4 in stops.
        assert_eq!(values[1], 59, "{values:?}");
        // Three alike channels are one.
        let rgb = image::RgbImage::from_pixel(2, 2, image::Rgb([9, 9, 9]));
        assert!(
            recode(DynamicImage::ImageRgb8(rgb), Encoding::Iso)
                .as_luma8()
                .is_some()
        );
    }
}
