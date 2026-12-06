// SPDX-License-Identifier: AGPL-3.0-only

//! What a photo says about itself.
//!
//! [`read_still`] reads a still image's bytes for when and where it was
//! taken, with what, how it's turned, and whether it's more than one
//! picture: a motion photo carrying a clip, an Ultra HDR photo carrying a
//! gain map, a portrait carrying a depth map, a panorama. Nothing here
//! decodes pixels or touches the filesystem, so the caller decides how the
//! bytes are read (and decrypted).
//!
//! [`names`] pairs files the way cameras name them: a Live Photo's still
//! and clip, and the frames of a burst. [`takeout`] reads Google Takeout's
//! JSON sidecars and finds the photo each belongs to. [`read_clip`] reads a
//! clip's header for what groups it, and [`Embedded`] carries a photo's
//! EXIF, XMP and colour profile over to its optimized copy, which
//! [`avif`] writes, with the HDR gain map [`gainmap`] finds. Those read
//! through [`source::Source`], a part of the file at a time.
//! [`raw_preview`] finds the picture a RAW file carries of itself, and
//! [`strip`] takes where a file was taken, or every detail, out of it in
//! place before it leaves.

mod animated;
mod apple;
pub mod avif;
mod container;
mod exif;
pub mod formats;
pub mod gainmap;
mod heif;
pub mod names;
pub mod places;
mod quicktime;
mod raw;
pub mod source;
pub mod strip;
pub mod takeout;
mod xmp;

pub use container::{Component, ComponentKind};
pub use heif::{Embedded, HeifError};
pub use quicktime::{ClipMetadata, read_clip};
pub use raw::raw_preview;
use time::{PrimitiveDateTime, UtcOffset};

/// When a photo was taken, as its camera recorded it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureTime {
    /// The camera's wall-clock time.
    pub local: PrimitiveDateTime,
    /// Its offset from UTC, when the camera recorded one. Without it the
    /// moment is only known to within a day, and the caller picks the zone
    /// (the device's, or the place's).
    pub offset: Option<UtcOffset>,
}

/// A point on Earth, in degrees and metres above sea level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GeoPoint {
    pub latitude: f64,
    pub longitude: f64,
    pub altitude: Option<f64>,
}

impl GeoPoint {
    /// `None` outside the globe's ranges, and at exactly 0°, 0°: that's where
    /// cameras without a fix write their zeroes, not where people stand.
    pub fn new(latitude: f64, longitude: f64, altitude: Option<f64>) -> Option<Self> {
        let on_globe = (-90.0..=90.0).contains(&latitude) && (-180.0..=180.0).contains(&longitude);
        (on_globe && (latitude, longitude) != (0.0, 0.0)).then_some(Self {
            latitude,
            longitude,
            altitude: altitude.filter(|a| a.is_finite()),
        })
    }
}

/// How a picture has to be turned to show upright, as EXIF numbers it:
/// 1 is as stored, 6 a quarter turn clockwise, 8 a quarter turn back, 3 a
/// half turn, and 2, 4, 5 and 7 the same mirrored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Orientation(u8);

impl Orientation {
    /// `None` outside EXIF's 1 to 8.
    pub fn new(value: u8) -> Option<Self> {
        (1..=8).contains(&value).then_some(Self(value))
    }

    pub fn value(self) -> u8 {
        self.0.max(1)
    }

    /// Whether showing it upright swaps width and height.
    pub fn swaps_axes(self) -> bool {
        matches!(self.0, 5..=8)
    }
}

/// What a still photo's bytes say about it. Every field is what the file
/// recorded, if anything; none is guessed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StillMetadata {
    pub taken_at: Option<CaptureTime>,
    pub location: Option<GeoPoint>,
    /// Pixels as stored, before [`orientation`](Self::orientation).
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub orientation: Orientation,
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    pub lens: Option<String>,
    /// The parts carried after the picture itself, in file order: a motion
    /// photo's clip, a gain map, a depth map, alternate frames.
    pub components: Vec<Component>,
    /// Whether the picture carries an HDR gain map, whether or not it's a
    /// separate [`Component`].
    pub has_gain_map: bool,
    /// Whether it's a 360° or wide panorama meant for a panorama viewer.
    pub is_panorama: bool,
    /// The Apple ContentIdentifier a Live Photo's still shares with its
    /// clip.
    pub content_id: Option<String>,
    /// The Apple BurstUUID a burst's frames share.
    pub burst_id: Option<String>,
    /// Whether it's an animation: a GIF of several frames, an animated WebP
    /// or PNG, or an AVIF image sequence.
    pub is_animated: bool,
    /// Whether it says it carries a part after its picture (a clip, a
    /// frame) that couldn't be found: it has to be kept as it is.
    pub parts_unread: bool,
}

impl StillMetadata {
    /// Width and height as shown upright.
    pub fn display_size(&self) -> Option<(u32, u32)> {
        let (w, h) = (self.width?, self.height?);
        Some(if self.orientation.swaps_axes() {
            (h, w)
        } else {
            (w, h)
        })
    }

    /// The motion photo clip, if it carries one.
    pub fn motion_clip(&self) -> Option<&Component> {
        self.components
            .iter()
            .find(|c| c.kind == ComponentKind::MotionClip)
    }

    /// Top Shot's alternate frames, in file order.
    pub fn alternate_frames(&self) -> impl Iterator<Item = &Component> {
        self.components
            .iter()
            .filter(|c| c.kind == ComponentKind::AlternateFrame && !c.range.is_empty())
    }
}

/// Read what a still photo's bytes say about it. Anything unreadable is
/// left out rather than failing the whole: a photo with damaged EXIF still
/// has a size, and one with no XMP is still a photo.
pub fn read_still(bytes: &[u8]) -> StillMetadata {
    read(bytes, &mut { bytes })
}

/// [`read_still`] of a file too large to hold whole: what cameras write
/// before the picture (size, EXIF, XMP) from `head`, its first bytes, and
/// the parts it carries after it from `file`, a range at a time.
pub fn read_still_from(head: &[u8], file: &mut dyn source::Source) -> StillMetadata {
    read(head, file)
}

/// The parts `file` carries after its picture, as [`read_still_from`] finds
/// them, and whether any it says it has couldn't be found.
pub fn carried_parts(head: &[u8], file: &mut dyn source::Source) -> (Vec<Component>, bool) {
    let meta = read(head, file);
    (meta.components, meta.parts_unread)
}

fn read(bytes: &[u8], file: &mut dyn source::Source) -> StillMetadata {
    let mut meta = StillMetadata::default();
    if let Ok(size) = imagesize::blob_size(bytes) {
        meta.width = u32::try_from(size.width).ok();
        meta.height = u32::try_from(size.height).ok();
    }
    // A RAW's first image is a thumbnail, when it isn't the sensor's data;
    // the picture it carries for showing has the shape it's shown in.
    if let Some((width, height)) = raw::raw_preview_size(bytes)
        && u64::from(width) * u64::from(height)
            > u64::from(meta.width.unwrap_or(0)) * u64::from(meta.height.unwrap_or(0))
    {
        meta.width = Some(width);
        meta.height = Some(height);
    }
    exif::read_into(bytes, &mut meta);
    if bytes.get(4..8) == Some(b"ftyp") {
        // A HEIF turns itself with `irot`, which the size above already
        // applied; its EXIF orientation only repeats it.
        meta.orientation = Orientation::default();
    }
    let packet = xmp::find_packet(bytes)
        .map(xmp::Xmp::parse)
        .unwrap_or_default();
    if meta.taken_at.is_none() {
        meta.taken_at = packet.date_created();
    }
    // Only a JPEG or HEIF carries parts after its picture.
    if bytes.starts_with(&[0xFF, 0xD8]) || bytes.get(4..8) == Some(b"ftyp") {
        let parts = container::components(file, &packet);
        meta.components = parts.found;
        meta.parts_unread = parts.unread;
    }
    meta.has_gain_map = packet.has_gain_map()
        || meta
            .components
            .iter()
            .any(|c| c.kind == ComponentKind::GainMap)
        || container::embeds_gain_map(bytes);
    meta.is_panorama = packet.is_panorama();
    meta.is_animated = animated::is_animated(bytes);
    meta
}

#[cfg(test)]
mod tests {
    use ::exif::{Field, In, Tag, Value};
    use time::macros::{datetime, offset};

    use super::*;
    use crate::container::tests::mp4;

    /// A JPEG as a Pixel writes a motion photo: EXIF, then XMP, then a
    /// frame header, then the clip after the end of the picture.
    fn pixel_motion_photo(clip: &[u8]) -> Vec<u8> {
        let exif = crate::exif::tests::jpeg_with_exif(&[
            Field {
                tag: Tag::DateTimeOriginal,
                ifd_num: In::PRIMARY,
                value: Value::Ascii(vec![b"2026:12:25 09:00:00".to_vec()]),
            },
            Field {
                tag: Tag::OffsetTimeOriginal,
                ifd_num: In::PRIMARY,
                value: Value::Ascii(vec![b"+01:00".to_vec()]),
            },
            Field {
                tag: Tag::Orientation,
                ifd_num: In::PRIMARY,
                value: Value::Short(vec![8]),
            },
        ]);
        let xmp = format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
            <rdf:Description xmlns:Camera="http://ns.google.com/photos/1.0/camera/" xmlns:Container="http://ns.google.com/photos/1.0/container/" xmlns:Item="http://ns.google.com/photos/1.0/container/item/" Camera:MotionPhoto="1">
            <Container:Directory><rdf:Seq>
            <rdf:li rdf:parseType="Resource"><Container:Item Item:Mime="image/jpeg" Item:Semantic="Primary"/></rdf:li>
            <rdf:li rdf:parseType="Resource"><Container:Item Item:Mime="video/mp4" Item:Semantic="MotionPhoto" Item:Length="{}"/></rdf:li>
            </rdf:Seq></Container:Directory></rdf:Description></rdf:RDF></x:xmpmeta>"#,
            clip.len()
        );
        let with_xmp = crate::container::tests::jpeg_with_xmp(&xmp, &[]);
        // EXIF's APP1, then XMP's APP1, then a baseline frame header.
        let mut out = exif[..exif.len() - 2].to_vec();
        out.extend_from_slice(&with_xmp[2..with_xmp.len() - 2]);
        out.extend_from_slice(&[0xFF, 0xC0, 0, 17, 8]);
        out.extend_from_slice(&3000u16.to_be_bytes());
        out.extend_from_slice(&4000u16.to_be_bytes());
        out.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        out.extend_from_slice(&[0xFF, 0xD9]);
        out.extend_from_slice(clip);
        out
    }

    #[test]
    fn reads_a_motion_photo_whole() {
        let clip = mp4(&[5; 64]);
        let file = pixel_motion_photo(&clip);
        let meta = read_still(&file);
        assert_eq!(
            meta.taken_at,
            Some(CaptureTime {
                local: datetime!(2026-12-25 09:00:00),
                offset: Some(offset!(+1)),
            })
        );
        assert_eq!((meta.width, meta.height), (Some(4000), Some(3000)));
        assert_eq!(meta.display_size(), Some((3000, 4000)));
        let motion = meta.motion_clip().expect("clip");
        let range = motion.range.start as usize..motion.range.end as usize;
        assert_eq!(&file[range], clip.as_slice());
        assert!(!meta.has_gain_map);

        // Its head and ranges of the rest say the same of it.
        let mut rest = file.as_slice();
        let from = read_still_from(&file[..file.len() - clip.len() / 2], &mut rest);
        assert_eq!(from, meta);
        // Cut short, it says it has a clip it hasn't.
        let cut = &file[..file.len() - 8];
        assert!(read_still(cut).parts_unread);
    }

    #[test]
    fn a_plain_or_broken_file_is_just_a_photo() {
        assert_eq!(read_still(b"not an image"), StillMetadata::default());
        assert_eq!(read_still(&[]), StillMetadata::default());
    }

    #[test]
    fn ignores_impossible_places() {
        assert!(GeoPoint::new(91.0, 0.0, None).is_none());
        assert!(GeoPoint::new(0.0, 0.0, Some(10.0)).is_none());
        assert_eq!(
            GeoPoint::new(48.85, 2.35, Some(f64::NAN)).map(|p| p.altitude),
            Some(None)
        );
    }
}
