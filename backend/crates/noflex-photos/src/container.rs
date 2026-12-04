// SPDX-License-Identifier: AGPL-3.0-only

//! The parts a still carries after the picture itself.
//!
//! - **Google motion photos** (Pixel, and every phone following Android's
//!   Motion Photo format) list their parts in an XMP `Container:Directory`.
//!   Everything after the primary picture is appended in the listed order,
//!   so the parts' lengths count back from the end of the file. A Top Shot
//!   capture carries its alternate frames the same way.
//! - **Older Pixel MicroVideos** give the clip's distance from the end of
//!   the file in `GCamera:MicroVideoOffset`.
//! - **Samsung motion photos** put the clip after a `MotionPhoto_Data`
//!   marker in their trailer.
//!
//! A clip is accepted only where an MP4 actually starts, and is cut to its
//! top-level boxes, so trailing padding or a Samsung trailer never rides
//! along.

use std::ops::Range;

use crate::xmp::{self, Xmp};

/// What a carried part is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ComponentKind {
    /// A motion photo's or Live Photo's clip.
    MotionClip,
    /// An HDR gain map, for showing the picture brighter than SDR.
    GainMap,
    /// A depth map, as portrait modes record.
    DepthMap,
    /// Another picture of the same moment, as Top Shot keeps.
    AlternateFrame,
    /// Anything else a container lists.
    Other,
}

/// One carried part: where it lies in the file and what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Component {
    pub kind: ComponentKind,
    /// Its bytes within the file.
    pub range: Range<u64>,
    pub mime: Option<String>,
}

const SAMSUNG_MARKER: &[u8] = b"MotionPhoto_Data";
const APPLE_GAIN_MAP: &[u8] = b"urn:com:apple:photo:2020:aux:hdrgainmap";
const ISO_GAIN_MAP: &[u8] = b"urn:iso:std:iso:ts:21496:-1";

/// The parts `bytes` carries, in file order.
pub(crate) fn components(bytes: &[u8], xmp: &Xmp) -> Vec<Component> {
    let mut parts = directory_components(bytes, xmp);
    if parts.is_empty() {
        parts.extend(micro_video(bytes, xmp));
    }
    if parts.is_empty() {
        parts.extend(samsung_clip(bytes));
    }
    if xmp.has_depth_map() && !parts.iter().any(|p| p.kind == ComponentKind::DepthMap) {
        // GDepth keeps the map inside the XMP itself, as base64: there's no
        // byte range to point at, but the caller should know it's there.
        parts.push(Component {
            kind: ComponentKind::DepthMap,
            range: 0..0,
            mime: None,
        });
    }
    parts
}

/// Whether a gain map is embedded where no directory lists it: an Apple
/// HEIC's auxiliary image, or an ISO 21496-1 map in a JPEG's MPF.
pub(crate) fn embeds_gain_map(bytes: &[u8]) -> bool {
    // Both are declared near the start, among the file's metadata.
    let head = &bytes[..bytes.len().min(1 << 20)];
    xmp::find(head, APPLE_GAIN_MAP).is_some() || xmp::find(head, ISO_GAIN_MAP).is_some()
}

fn kind_of(semantic: &str, mime: Option<&str>) -> ComponentKind {
    match semantic {
        "MotionPhoto" => ComponentKind::MotionClip,
        "GainMap" => ComponentKind::GainMap,
        "Depth" | "DepthMap" | "Confidence" => ComponentKind::DepthMap,
        _ if mime.is_some_and(|m| m.starts_with("image/")) => ComponentKind::AlternateFrame,
        _ => ComponentKind::Other,
    }
}

fn directory_components(bytes: &[u8], xmp: &Xmp) -> Vec<Component> {
    let items = xmp.directory.get(1..).unwrap_or_default();
    let Some(total) = items.iter().map(|item| item.length).sum::<Option<u64>>() else {
        return Vec::new();
    };
    let file_len = bytes.len() as u64;
    let Some(mut start) = file_len.checked_sub(total) else {
        return Vec::new();
    };
    let mut parts = Vec::with_capacity(items.len());
    for item in items {
        let length = item.length.unwrap_or_default();
        let semantic = item.semantic.as_deref().unwrap_or_default();
        let kind = kind_of(semantic, item.mime.as_deref());
        let mut range = start..start + length;
        if kind == ComponentKind::MotionClip {
            match mp4_extent(bytes, range.start) {
                Some(end) if end <= range.end => range.end = end,
                _ => return Vec::new(),
            }
        }
        parts.push(Component {
            kind,
            range,
            mime: item.mime.clone(),
        });
        start += length;
    }
    parts
}

fn micro_video(bytes: &[u8], xmp: &Xmp) -> Option<Component> {
    if xmp.get(xmp::CAMERA, "MicroVideo") != Some("1") {
        return None;
    }
    let offset: u64 = xmp.get(xmp::CAMERA, "MicroVideoOffset")?.parse().ok()?;
    let start = (bytes.len() as u64).checked_sub(offset)?;
    Some(Component {
        kind: ComponentKind::MotionClip,
        range: start..mp4_extent(bytes, start)?,
        mime: Some("video/mp4".to_string()),
    })
}

fn samsung_clip(bytes: &[u8]) -> Option<Component> {
    let marker = bytes
        .windows(SAMSUNG_MARKER.len())
        .rposition(|w| w == SAMSUNG_MARKER)?;
    let start = (marker + SAMSUNG_MARKER.len()) as u64;
    Some(Component {
        kind: ComponentKind::MotionClip,
        range: start..mp4_extent(bytes, start)?,
        mime: Some("video/mp4".to_string()),
    })
}

/// Where the MP4 starting at `start` ends, walking its top-level boxes; `None`
/// unless one starts there with an `ftyp`.
fn mp4_extent(bytes: &[u8], start: u64) -> Option<u64> {
    let len = bytes.len() as u64;
    let read_u32 = |at: u64| -> Option<u64> {
        let at = usize::try_from(at).ok()?;
        Some(u64::from(u32::from_be_bytes(
            bytes.get(at..at + 4)?.try_into().ok()?,
        )))
    };
    let box_type = |at: u64| -> Option<&[u8]> {
        let at = usize::try_from(at).ok()?;
        bytes.get(at + 4..at + 8)
    };
    if box_type(start)? != b"ftyp" {
        return None;
    }
    let mut at = start;
    while at + 8 <= len {
        if !box_type(at).is_some_and(|kind| kind.iter().all(u8::is_ascii_graphic)) {
            break;
        }
        let size = match read_u32(at)? {
            0 => len - at,
            1 => {
                let high = read_u32(at + 8)?;
                let low = read_u32(at + 12)?;
                (high << 32) | low
            }
            size => size,
        };
        if size < 8 || at + size > len {
            // A box can't run past the file; a ragged tail isn't part of it.
            break;
        }
        at += size;
    }
    (at > start).then_some(at)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::xmp::tests::MOTION_PHOTO_XMP;

    /// A tiny but well-formed MP4: `ftyp`, then `mdat` holding `payload`.
    pub(crate) fn mp4(payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&16u32.to_be_bytes());
        out.extend_from_slice(b"ftypisom");
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&u32::try_from(8 + payload.len()).unwrap().to_be_bytes());
        out.extend_from_slice(b"mdat");
        out.extend_from_slice(payload);
        out
    }

    /// A JPEG carrying `xmp` in APP1, then whatever `tail` is appended.
    pub(crate) fn jpeg_with_xmp(xmp: &str, tail: &[u8]) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
        let header = b"http://ns.adobe.com/xap/1.0/\0";
        let len = u16::try_from(2 + header.len() + xmp.len()).unwrap();
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(header);
        out.extend_from_slice(xmp.as_bytes());
        out.extend_from_slice(&[0xFF, 0xD9]);
        out.extend_from_slice(tail);
        out
    }

    #[test]
    fn finds_a_google_motion_photos_parts_from_the_end() {
        let gain_map = [0xAB; 20];
        let clip = mp4(&[7; 16]);
        assert_eq!(clip.len(), 40, "the fixture's listed length");
        let mut tail = gain_map.to_vec();
        tail.extend_from_slice(&clip);
        let file = jpeg_with_xmp(MOTION_PHOTO_XMP, &tail);
        let parts = components(&file, &Xmp::parse(xmp::find_packet(&file).unwrap()));
        let len = file.len() as u64;
        assert_eq!(
            parts,
            vec![
                Component {
                    kind: ComponentKind::GainMap,
                    range: len - 60..len - 40,
                    mime: Some("image/jpeg".into()),
                },
                Component {
                    kind: ComponentKind::MotionClip,
                    range: len - 40..len,
                    mime: Some("video/mp4".into()),
                },
            ]
        );
        assert_eq!(&file[(len - 40) as usize..], clip.as_slice());
    }

    #[test]
    fn refuses_a_directory_that_doesnt_point_at_a_clip() {
        let file = jpeg_with_xmp(MOTION_PHOTO_XMP, &[0u8; 60]);
        let parts = components(&file, &Xmp::parse(xmp::find_packet(&file).unwrap()));
        assert!(parts.is_empty(), "{parts:?}");
    }

    #[test]
    fn finds_top_shot_frames_and_depth_maps_in_a_directory() {
        let xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
        <rdf:Description xmlns:Container="http://ns.google.com/photos/1.0/container/" xmlns:Item="http://ns.google.com/photos/1.0/container/item/">
        <Container:Directory><rdf:Seq>
        <rdf:li rdf:parseType="Resource"><Container:Item Item:Mime="image/jpeg" Item:Semantic="Primary"/></rdf:li>
        <rdf:li rdf:parseType="Resource"><Container:Item Item:Mime="image/jpeg" Item:Semantic="Original" Item:Length="10"/></rdf:li>
        <rdf:li rdf:parseType="Resource"><Container:Item Item:Mime="image/jpeg" Item:Semantic="Depth" Item:Length="5"/></rdf:li>
        </rdf:Seq></Container:Directory></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let file = jpeg_with_xmp(xmp, &[1; 15]);
        let parts = components(&file, &Xmp::parse(xmp::find_packet(&file).unwrap()));
        let kinds: Vec<_> = parts.iter().map(|p| p.kind).collect();
        assert_eq!(
            kinds,
            [ComponentKind::AlternateFrame, ComponentKind::DepthMap]
        );
    }

    #[test]
    fn finds_a_micro_video_by_its_offset() {
        let clip = mp4(b"clip");
        let xmp = format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
            <rdf:Description xmlns:GCamera="http://ns.google.com/photos/1.0/camera/" GCamera:MicroVideo="1" GCamera:MicroVideoVersion="1" GCamera:MicroVideoOffset="{}"/>
            </rdf:RDF></x:xmpmeta>"#,
            clip.len()
        );
        let file = jpeg_with_xmp(&xmp, &clip);
        let parts = components(&file, &Xmp::parse(xmp::find_packet(&file).unwrap()));
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].kind, ComponentKind::MotionClip);
        assert_eq!(parts[0].range.end, file.len() as u64);
    }

    #[test]
    fn finds_a_samsung_clip_and_leaves_its_trailer() {
        let clip = mp4(&[3; 100]);
        let mut tail = SAMSUNG_MARKER.to_vec();
        tail.extend_from_slice(&clip);
        tail.extend_from_slice(b"\0\0SEFH....trailer....SEFT");
        let file = jpeg_with_xmp("", &tail);
        let parts = components(&file, &Xmp::default());
        assert_eq!(parts.len(), 1);
        let range = parts[0].range.clone();
        assert_eq!(
            &file[range.start as usize..range.end as usize],
            clip.as_slice()
        );
    }

    #[test]
    fn spots_embedded_gain_maps() {
        let mut heic = b"\0\0\0\x18ftypheic".to_vec();
        heic.extend_from_slice(APPLE_GAIN_MAP);
        assert!(embeds_gain_map(&heic));
        assert!(!embeds_gain_map(b"\xFF\xD8 plain old jpeg"));
    }
}
