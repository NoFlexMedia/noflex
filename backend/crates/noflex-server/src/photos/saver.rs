// SPDX-License-Identifier: AGPL-3.0-only

//! What the storage saver does with a still kept optimized: keep its
//! original, or make a copy in the library's format and size, and whether
//! the copy is kept once made.
//!
//! - A RAW is never copied.
//! - A photo past the library's cap is always copied, shrunk to it.
//! - A photo few devices show ([`needs_converting`]: HEIC, JPEG XL, TIFF) is
//!   always copied for what it shows on, unless the copy comes out much
//!   larger ([`MAX_GROWTH_AVIF`], [`MAX_GROWTH_JPEG`]) even made again at
//!   [`Quality::Converted`].
//! - Anything else within the cap is copied only when that's worth what
//!   re-encoding loses: not when it's in the copy's format already, nor when
//!   it's compressed about as far as a copy would be ([`plan`]), nor when the
//!   copy saves less than [`MIN_SAVING`].
//!
//! The measurements behind the thresholds are in `docs/IMAGE_ENCODING.md`.

use noflex_photos::formats::is_raw;
use noflex_storage::{PhotoAsset, PhotoFile, PhotoImageFormat, PhotoKeptReason, PhotoLibrary};

use super::still;

/// The bits a copy's pixel at or below which an original is kept as it is,
/// compressed about as far as a copy would be: a typical copy of one saves
/// less than [`MIN_SAVING`]. Each is about four fifths of what that format's
/// copies take.
pub const COMPACT_BPP_AVIF: f64 = 0.9;
pub const COMPACT_BPP_JPEG: f64 = 1.25;
/// The least of its original's size a copy must save to be kept.
pub const MIN_SAVING: f64 = 0.20;
/// How much larger than its original a converted photo's copy may come
/// out, at [`Quality::Converted`] when [`Quality::Shipped`]'s comes out
/// larger. A JPEG takes a sixth more than AVIF for the same picture, and a
/// HEIC is compressed like an AVIF, so a JPEG copy of one is allowed more.
pub const MAX_GROWTH_AVIF: f64 = 1.25;
pub const MAX_GROWTH_JPEG: f64 = 2.0;
/// The most pixels an AVIF copy has: ffmpeg's SVT-AV1 wrapper refuses a
/// 10-bit frame of more than about 89.4 MP, whose packet limit overflows.
pub const AVIF_MAX_PIXELS: u64 = 88_000_000;

/// What a library's storage saver makes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    pub format: PhotoImageFormat,
    /// The most pixels a copy keeps; `None` keeps every pixel.
    pub max_pixels: Option<u64>,
}

impl Settings {
    pub fn of(library: &PhotoLibrary) -> Self {
        Self::new(
            library.saver_format,
            library
                .saver_max_megapixels
                .map(|mp| u64::from(mp) * 1_000_000),
        )
    }

    /// `max_pixels` as `format` can make it.
    pub fn new(format: PhotoImageFormat, max_pixels: Option<u64>) -> Self {
        let max_pixels = match format {
            PhotoImageFormat::Avif => {
                Some(max_pixels.map_or(AVIF_MAX_PIXELS, |m| m.min(AVIF_MAX_PIXELS)))
            }
            PhotoImageFormat::Jpeg => max_pixels,
        };
        Self { format, max_pixels }
    }

    fn compact_bpp(self) -> f64 {
        match self.format {
            PhotoImageFormat::Avif => COMPACT_BPP_AVIF,
            PhotoImageFormat::Jpeg => COMPACT_BPP_JPEG,
        }
    }
}

/// The quality a copy is made at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    /// High: a mean SSIMULACRA2 of 85 or more, none under 82.5.
    Shipped,
    /// A step lower, for converting a photo compressed further than that:
    /// a mean of 84.4 for AVIF and 83.4 for JPEG.
    Converted,
}

impl Quality {
    /// SVT-AV1's CRF and preset.
    pub fn avif(self) -> (u8, u8) {
        match self {
            Self::Shipped => (super::encode::STILL_CRF, super::encode::STILL_PRESET),
            Self::Converted => (CONVERTED_CRF, super::encode::STILL_PRESET),
        }
    }

    /// zenjpeg's quality and chroma.
    pub fn jpeg(self) -> (u8, noflex_core::jpeg::Chroma) {
        let quality = match self {
            Self::Shipped => super::jpeg_copy::STILL_JPEG_QUALITY,
            Self::Converted => CONVERTED_JPEG_QUALITY,
        };
        (quality, super::jpeg_copy::STILL_JPEG_CHROMA)
    }
}

/// [`Quality::Converted`]'s settings.
const CONVERTED_CRF: u8 = 14;
const CONVERTED_JPEG_QUALITY: u8 = 88;

/// What to do with a still before anything is decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    Keep(PhotoKeptReason),
    /// Make a copy, kept as [`Accept`] says once made. It may still turn
    /// out to have transparency.
    Copy(Accept),
}

/// Which copies of a still are kept once made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accept {
    /// Any: it's past the cap.
    Any,
    /// Any not much larger than the original in this format
    /// ([`MAX_GROWTH_AVIF`], [`MAX_GROWTH_JPEG`]): it's in a format few
    /// devices show.
    NotMuchLarger(PhotoImageFormat),
    /// One that saves [`MIN_SAVING`].
    Saving,
}

impl Accept {
    /// Whether a copy of `copy` bytes stands in for an `original` of its
    /// bytes.
    pub fn keeps(self, copy: u64, original: u64) -> bool {
        let (copy, original) = (copy as f64, original as f64);
        match self {
            Self::Any => true,
            Self::NotMuchLarger(PhotoImageFormat::Avif) => copy <= original * MAX_GROWTH_AVIF,
            Self::NotMuchLarger(PhotoImageFormat::Jpeg) => copy <= original * MAX_GROWTH_JPEG,
            Self::Saving => copy <= original * (1.0 - MIN_SAVING),
        }
    }
}

/// Whether a still in `mime` is converted whatever it saves, as few
/// browsers and devices show it: HEIC and HEIF (Safari and Apple's own
/// alone), JPEG XL (Safari alone) and TIFF (almost nothing).
pub fn needs_converting(mime: &str) -> bool {
    matches!(mime, "image/heic" | "image/jxl" | "image/tiff")
}

/// What becomes of `upload`, the primary still of `asset` kept optimized,
/// under `settings`.
pub fn plan(asset: &PhotoAsset, upload: &PhotoFile, settings: Settings) -> Plan {
    // A RAW's copy would be of the thumbnail in front of its sensor data,
    // and its sensor data is why it was kept.
    if is_raw(&upload.mime) {
        return Plan::Keep(PhotoKeptReason::Raw);
    }
    if asset.is_animated {
        return Plan::Keep(PhotoKeptReason::Animated);
    }
    if asset.parts_unread {
        return Plan::Keep(PhotoKeptReason::PartsUnread);
    }
    if !still::optimizable(asset, upload) {
        return Plan::Keep(PhotoKeptReason::TooLarge);
    }
    // `optimizable` says the size is known.
    let pixels = asset
        .width
        .zip(asset.height)
        .map_or(1, |(w, h)| u64::from(w) * u64::from(h))
        .max(1);
    if settings.max_pixels.is_some_and(|max| pixels > max) {
        return Plan::Copy(Accept::Any);
    }
    if needs_converting(&upload.mime) {
        return Plan::Copy(Accept::NotMuchLarger(settings.format));
    }
    if upload.mime == settings.format.mime() {
        return Plan::Keep(PhotoKeptReason::SameFormat);
    }
    if upload.size_bytes as f64 * 8.0 / pixels as f64 <= settings.compact_bpp() {
        return Plan::Keep(PhotoKeptReason::Compact);
    }
    Plan::Copy(Accept::Saving)
}

/// Whether a still in `mime` may have transparency, which only decoding it
/// tells: a JPEG never does.
pub fn may_be_transparent(mime: &str) -> bool {
    mime != "image/jpeg"
}

#[cfg(test)]
mod tests {
    use noflex_core::{LibraryId, MediaFileId, UserId, WorkId};
    use noflex_storage::{PhotoFidelity, PhotoFileOrigin, PhotoFileRole, PhotoMedia};
    use time::OffsetDateTime;

    use super::*;

    fn asset(width: u32, height: u32) -> PhotoAsset {
        PhotoAsset {
            work_id: WorkId::new(),
            library_id: LibraryId::new(),
            owner_id: UserId::new(),
            media: PhotoMedia::Still,
            taken_at: OffsetDateTime::UNIX_EPOCH,
            taken_offset_minutes: None,
            location: None,
            width: Some(width),
            height: Some(height),
            orientation: 1,
            camera_make: None,
            camera_model: None,
            lens: None,
            has_motion: false,
            has_gain_map: false,
            is_panorama: false,
            fidelity: PhotoFidelity::Optimized,
            fidelity_override: None,
            fidelity_hint: None,
            original_discard_at: None,
            has_original: true,
            checksum: String::new(),
            device_asset_id: None,
            favorite: false,
            archived: false,
            trashed_at: None,
            locked: false,
            taken_month: "2026-01".into(),
            thumbhash: None,
            content_id: None,
            burst_id: None,
            burst_pick: false,
            file_stem: None,
            burst_count: 0,
            is_animated: false,
            parts_unread: false,
            edit: None,
        }
    }

    fn upload(mime: &str, size_bytes: u64) -> PhotoFile {
        PhotoFile {
            media_file_id: MediaFileId::new(),
            work_id: WorkId::new(),
            role: PhotoFileRole::Primary,
            origin: PhotoFileOrigin::Upload,
            source_id: None,
            mime: mime.into(),
            width: None,
            height: None,
            size_bytes,
            path: String::new(),
            checksum: None,
            verified: false,
        }
    }

    const MP: u64 = 1_000_000;
    const AVIF: Settings = Settings {
        format: PhotoImageFormat::Avif,
        max_pixels: Some(24 * MP),
    };
    const JPEG: Settings = Settings {
        format: PhotoImageFormat::Jpeg,
        max_pixels: Some(24 * MP),
    };
    const MB: u64 = 1 << 20;

    #[test]
    fn a_raw_is_never_copied_whatever_the_settings() {
        let full = Settings::new(PhotoImageFormat::Jpeg, None);
        for settings in [AVIF, JPEG, full] {
            for mime in ["image/x-raw", "image/x-adobe-dng"] {
                // Past the cap too.
                for (w, h) in [(6000, 4000), (11_648, 8_736)] {
                    assert_eq!(
                        plan(&asset(w, h), &upload(mime, 80 * MB), settings),
                        Plan::Keep(PhotoKeptReason::Raw)
                    );
                }
            }
        }
    }

    #[test]
    fn what_can_t_be_copied_whole_keeps_its_original() {
        let mut animated = asset(400, 300);
        animated.is_animated = true;
        assert_eq!(
            plan(&animated, &upload("image/gif", MB), AVIF),
            Plan::Keep(PhotoKeptReason::Animated)
        );
        let mut unread = asset(4000, 3000);
        unread.parts_unread = true;
        assert_eq!(
            plan(&unread, &upload("image/jpeg", 5 * MB), AVIF),
            Plan::Keep(PhotoKeptReason::PartsUnread)
        );
        assert_eq!(
            plan(&asset(20_000, 10_000), &upload("image/jpeg", 50 * MB), AVIF),
            Plan::Keep(PhotoKeptReason::TooLarge)
        );
    }

    #[test]
    fn a_photo_in_the_copy_s_format_within_the_cap_is_kept() {
        let jpeg = upload("image/jpeg", 12 * MB);
        assert_eq!(
            plan(&asset(4000, 3000), &jpeg, JPEG),
            Plan::Keep(PhotoKeptReason::SameFormat)
        );
        assert_eq!(
            plan(&asset(4000, 3000), &jpeg, AVIF),
            Plan::Copy(Accept::Saving)
        );
        assert_eq!(
            plan(&asset(4000, 3000), &upload("image/avif", 6 * MB), AVIF),
            Plan::Keep(PhotoKeptReason::SameFormat)
        );
        let full = Settings::new(PhotoImageFormat::Jpeg, None);
        assert_eq!(
            plan(&asset(10_000, 7_500), &upload("image/jpeg", 40 * MB), full),
            Plan::Keep(PhotoKeptReason::SameFormat)
        );
    }

    #[test]
    fn the_cap_is_kept_whatever_the_photo() {
        // 48 MP, in the copy's format and compressed hard: shrunk anyway.
        for (mime, settings) in [
            ("image/jpeg", JPEG),
            ("image/avif", AVIF),
            ("image/heic", AVIF),
        ] {
            let photo = upload(mime, 3 * MB);
            assert_eq!(
                plan(&asset(8000, 6000), &photo, settings),
                Plan::Copy(Accept::Any),
                "{mime}"
            );
        }
        assert!(Accept::Any.keeps(30 * MB, 3 * MB));
        // AVIF's own limit stands in for no cap.
        let full = Settings::new(PhotoImageFormat::Avif, None);
        assert_eq!(full.max_pixels, Some(AVIF_MAX_PIXELS));
        assert_eq!(
            Settings::new(PhotoImageFormat::Avif, Some(100 * MP)).max_pixels,
            Some(AVIF_MAX_PIXELS)
        );
        assert_eq!(
            plan(&asset(11_514, 8_567), &upload("image/avif", 9 * MB), full),
            Plan::Copy(Accept::Any)
        );
    }

    #[test]
    fn a_photo_few_devices_show_is_converted_whatever_it_saves() {
        for mime in ["image/heic", "image/jxl", "image/tiff"] {
            // 1 bit a pixel, compressed further than any copy.
            let photo = upload(mime, 1_500_000);
            for settings in [AVIF, JPEG] {
                assert_eq!(
                    plan(&asset(4000, 3000), &photo, settings),
                    Plan::Copy(Accept::NotMuchLarger(settings.format)),
                    "{mime}"
                );
            }
        }
        let avif = Accept::NotMuchLarger(PhotoImageFormat::Avif);
        assert!(avif.keeps(1250, 1000));
        assert!(!avif.keeps(1300, 1000));
        let jpeg = Accept::NotMuchLarger(PhotoImageFormat::Jpeg);
        assert!(jpeg.keeps(2000, 1000));
        assert!(!jpeg.keeps(2100, 1000));
    }

    #[test]
    fn a_photo_compressed_as_far_as_a_copy_is_kept() {
        // 12 MP at 0.87 bits a pixel, about what an AVIF copy takes.
        assert_eq!(
            plan(&asset(4000, 3000), &upload("image/webp", 1_300_000), AVIF),
            Plan::Keep(PhotoKeptReason::Compact)
        );
        assert_eq!(
            plan(&asset(4000, 3000), &upload("image/webp", 1_500_000), AVIF),
            Plan::Copy(Accept::Saving)
        );
        // A JPEG copy takes more, so more is compact for it.
        assert_eq!(
            plan(&asset(4000, 3000), &upload("image/webp", 1_800_000), JPEG),
            Plan::Keep(PhotoKeptReason::Compact)
        );
        assert_eq!(
            plan(&asset(4000, 3000), &upload("image/webp", 2_200_000), JPEG),
            Plan::Copy(Accept::Saving)
        );
        assert_eq!(
            plan(&asset(4000, 3000), &upload("image/png", 20 * MB), AVIF),
            Plan::Copy(Accept::Saving)
        );
    }

    #[test]
    fn a_copy_within_the_cap_must_save_a_fifth() {
        assert!(Accept::Saving.keeps(700, 1000));
        assert!(Accept::Saving.keeps(800, 1000));
        assert!(!Accept::Saving.keeps(810, 1000));
        assert!(!Accept::Saving.keeps(1200, 1000));
    }
}
