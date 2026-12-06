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
//!
//! Everything is read by ranges ([`Source`]), so a file is never held
//! whole however large it is. Where a file says it carries a part that
//! can't be found ([`Parts::unread`]), its original has to be kept.

use std::ops::Range;

use crate::{
    source::Source,
    xmp::{self, Xmp},
};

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

/// What a still carries after its picture.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Parts {
    pub found: Vec<Component>,
    /// Whether the file says it carries a part that couldn't be found or
    /// read: a listed part past its end, a clip that isn't an MP4, a
    /// trailer cut short.
    pub unread: bool,
}

/// MP4 boxes walked before a clip is taken as malformed.
const MAX_BOXES: usize = 10_000;
/// How much of the file is read at a time looking for Samsung's marker.
const SCAN_CHUNK: usize = 1 << 20;
/// The most of a Samsung trailer's index that's read.
const MAX_SEF_BYTES: u64 = 1 << 20;

/// The parts `source` carries, in file order, as `xmp` lists them or as
/// their trailers say.
pub(crate) fn components(source: &mut dyn Source, xmp: &Xmp) -> Parts {
    let mut parts = directory_components(source, xmp);
    if parts.found.is_empty() && !parts.unread {
        match micro_video(source, xmp) {
            Ok(Some(clip)) => parts.found.push(clip),
            Ok(None) => {}
            Err(()) => parts.unread = true,
        }
    }
    if parts.found.is_empty() && !parts.unread {
        let (clip, unread) = samsung_clip(source);
        parts.found.extend(clip);
        parts.unread |= unread;
    }
    let says_motion = xmp.get(xmp::CAMERA, "MotionPhoto") == Some("1")
        || xmp.get(xmp::CAMERA, "MicroVideo") == Some("1");
    if says_motion
        && !parts
            .found
            .iter()
            .any(|p| p.kind == ComponentKind::MotionClip)
    {
        parts.unread = true;
    }
    if xmp.has_depth_map()
        && !parts
            .found
            .iter()
            .any(|p| p.kind == ComponentKind::DepthMap)
    {
        // GDepth keeps the map inside the XMP itself, as base64: there's no
        // byte range to point at, but the caller should know it's there.
        parts.found.push(Component {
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

fn directory_components(source: &mut dyn Source, xmp: &Xmp) -> Parts {
    let items = xmp.directory.get(1..).unwrap_or_default();
    if items.is_empty() {
        return Parts::default();
    }
    let unread = Parts {
        found: Vec::new(),
        unread: true,
    };
    let Some(total) = items.iter().map(|item| item.length).sum::<Option<u64>>() else {
        return unread;
    };
    let Some(mut start) = source.len().checked_sub(total) else {
        return unread;
    };
    let mut found = Vec::with_capacity(items.len());
    for item in items {
        let length = item.length.unwrap_or_default();
        let semantic = item.semantic.as_deref().unwrap_or_default();
        let kind = kind_of(semantic, item.mime.as_deref());
        let mut range = start..start + length;
        if kind == ComponentKind::MotionClip {
            match mp4_extent(source, range.start) {
                Ok(Some(end)) if end <= range.end => range.end = end,
                _ => return unread,
            }
        }
        found.push(Component {
            kind,
            range,
            mime: item.mime.clone(),
        });
        start += length;
    }
    Parts {
        found,
        unread: false,
    }
}

fn micro_video(source: &mut dyn Source, xmp: &Xmp) -> Result<Option<Component>, ()> {
    if xmp.get(xmp::CAMERA, "MicroVideo") != Some("1") {
        return Ok(None);
    }
    let offset: u64 = xmp
        .get(xmp::CAMERA, "MicroVideoOffset")
        .and_then(|o| o.parse().ok())
        .ok_or(())?;
    let start = source.len().checked_sub(offset).ok_or(())?;
    let end = mp4_extent(source, start)?.ok_or(())?;
    Ok(Some(Component {
        kind: ComponentKind::MotionClip,
        range: start..end,
        mime: Some("video/mp4".to_string()),
    }))
}

/// A Samsung motion photo's clip, after the last `MotionPhoto_Data` marker:
/// found through the trailer's index where there is one, else by looking
/// back through the file a chunk at a time; and whether anything it says
/// it has went unread. A trailer that doesn't read is unread whether or
/// not the clip is found anyway.
fn samsung_clip(source: &mut dyn Source) -> (Option<Component>, bool) {
    let (indexed, mut unread) = match sef_marker(source) {
        Ok(at) => (at, false),
        Err(()) => (None, true),
    };
    let marker = match indexed {
        Some(at) => Some(at),
        None => match scan_back(source, SAMSUNG_MARKER) {
            Ok(at) => at,
            Err(()) => return (None, true),
        },
    };
    let Some(marker) = marker else {
        return (None, unread);
    };
    let start = marker + SAMSUNG_MARKER.len() as u64;
    match mp4_extent(source, start) {
        Ok(Some(end)) => (
            Some(Component {
                kind: ComponentKind::MotionClip,
                range: start..end,
                mime: Some("video/mp4".to_string()),
            }),
            unread,
        ),
        _ => {
            unread = true;
            (None, unread)
        }
    }
}

/// Where Samsung's trailer says its `MotionPhoto_Data` marker is. The file
/// ends with the index's length and `SEFT`; the index (`SEFH`, a version, a
/// count, then 12 bytes an entry) gives each block's distance back from
/// itself, and a block starts with its name.
fn sef_marker(source: &mut dyn Source) -> Result<Option<u64>, ()> {
    let len = source.len();
    let Some(tail_at) = len.checked_sub(8) else {
        return Ok(None);
    };
    let tail = source.read_at(tail_at, 8).map_err(|_| ())?;
    if tail.get(4..8) != Some(b"SEFT") {
        return Ok(None);
    }
    let size = u64::from(u32::from_le_bytes(tail[..4].try_into().map_err(|_| ())?));
    if !(12..=MAX_SEF_BYTES).contains(&size) {
        return Err(());
    }
    let index_at = tail_at.checked_sub(size).ok_or(())?;
    let index = source.read_at(index_at, size as usize).map_err(|_| ())?;
    if !index.starts_with(b"SEFH") || index.len() as u64 != size {
        return Err(());
    }
    let u32_at = |i: usize| -> Option<u32> {
        Some(u32::from_le_bytes(index.get(i..i + 4)?.try_into().ok()?))
    };
    let count = u32_at(8).ok_or(())? as usize;
    for entry in 0..count {
        let at = 12 + entry * 12;
        let (Some(offset), Some(length)) = (u32_at(at + 4), u32_at(at + 8)) else {
            return Err(());
        };
        let Some(block) = index_at.checked_sub(u64::from(offset)) else {
            return Err(());
        };
        let head = source
            .read_at(block, (u64::from(length)).min(64) as usize)
            .map_err(|_| ())?;
        if let Some(i) = xmp::find(&head, SAMSUNG_MARKER) {
            return Ok(Some(block + i as u64));
        }
    }
    Ok(None)
}

/// The last place `needle` starts in `source`, read a chunk at a time from
/// the end.
fn scan_back(source: &mut dyn Source, needle: &[u8]) -> Result<Option<u64>, ()> {
    let overlap = needle.len() as u64 - 1;
    let mut end = source.len();
    while end > 0 {
        let start = end.saturating_sub(SCAN_CHUNK as u64);
        let read_end = (end + overlap).min(source.len());
        let chunk = source
            .read_at(start, (read_end - start) as usize)
            .map_err(|_| ())?;
        if let Some(i) = chunk.windows(needle.len()).rposition(|w| w == needle) {
            return Ok(Some(start + i as u64));
        }
        end = start;
    }
    Ok(None)
}

/// Where the MP4 starting at `start` ends, walking its top-level boxes;
/// `None` unless one starts there with an `ftyp`.
fn mp4_extent(source: &mut dyn Source, start: u64) -> Result<Option<u64>, ()> {
    let len = source.len();
    let first = source.read_at(start, 8).map_err(|_| ())?;
    if first.get(4..8) != Some(b"ftyp") {
        return Ok(None);
    }
    let mut at = start;
    for _ in 0..MAX_BOXES {
        if at + 8 > len {
            break;
        }
        let head = source.read_at(at, 16).map_err(|_| ())?;
        let kind = &head[4..8];
        if !kind.iter().all(u8::is_ascii_graphic) {
            break;
        }
        let word = |i: usize| {
            u64::from(u32::from_be_bytes(
                head[i..i + 4].try_into().unwrap_or_default(),
            ))
        };
        let size = match word(0) {
            0 => len - at,
            1 if head.len() == 16 => (word(8) << 32) | word(12),
            1 => break,
            size => size,
        };
        if size < 8 || at + size > len {
            // A box can't run past the file; a ragged tail isn't part of it.
            break;
        }
        at += size;
    }
    Ok((at > start).then_some(at))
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
        let parts = components(
            &mut file.as_slice(),
            &Xmp::parse(xmp::find_packet(&file).unwrap()),
        )
        .found;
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
    fn a_directory_that_doesnt_point_at_a_clip_leaves_it_unread() {
        let xmp = Xmp::parse(xmp::find_packet(MOTION_PHOTO_XMP.as_bytes()).unwrap());
        for tail in [&[0u8; 60][..], &[0u8; 10]] {
            let file = jpeg_with_xmp(MOTION_PHOTO_XMP, tail);
            let parts = components(&mut file.as_slice(), &xmp);
            assert!(parts.found.is_empty(), "{parts:?}");
            assert!(parts.unread, "it says it has a clip");
        }
        let plain = jpeg_with_xmp("", &[]);
        assert_eq!(
            components(&mut plain.as_slice(), &Xmp::default()),
            Parts::default()
        );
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
        let parts = components(
            &mut file.as_slice(),
            &Xmp::parse(xmp::find_packet(&file).unwrap()),
        )
        .found;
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
        let parts = components(
            &mut file.as_slice(),
            &Xmp::parse(xmp::find_packet(&file).unwrap()),
        )
        .found;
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
        let read = components(&mut file.as_slice(), &Xmp::default());
        assert!(read.unread, "a trailer whose index doesn't read");
        let parts = read.found;
        assert_eq!(parts.len(), 1);
        let range = parts[0].range.clone();
        assert_eq!(
            &file[range.start as usize..range.end as usize],
            clip.as_slice()
        );
    }

    #[test]
    fn finds_a_samsung_clip_through_its_trailer_index() {
        let clip = mp4(&[3; 100]);
        // A block: two bytes, its type, its name's length, then its name.
        let mut block = vec![0, 0, 0x30, 0x0A];
        block.extend_from_slice(&u32::try_from(SAMSUNG_MARKER.len()).unwrap().to_le_bytes());
        block.extend_from_slice(SAMSUNG_MARKER);
        block.extend_from_slice(&clip);
        let mut file = jpeg_with_xmp("", &block);
        let block_at = (file.len() - block.len()) as u32;
        let index_at = file.len() as u32;
        let mut index = b"SEFH".to_vec();
        index.extend_from_slice(&106u32.to_le_bytes());
        index.extend_from_slice(&1u32.to_le_bytes());
        index.extend_from_slice(&[0, 0, 0x30, 0x0A]);
        index.extend_from_slice(&(index_at - block_at).to_le_bytes());
        index.extend_from_slice(&u32::try_from(block.len()).unwrap().to_le_bytes());
        let size = u32::try_from(index.len()).unwrap();
        file.extend_from_slice(&index);
        file.extend_from_slice(&size.to_le_bytes());
        file.extend_from_slice(b"SEFT");
        let parts = components(&mut file.as_slice(), &Xmp::default());
        assert!(!parts.unread);
        let range = parts.found[0].range.clone();
        assert_eq!(
            &file[range.start as usize..range.end as usize],
            clip.as_slice()
        );

        // A trailer whose index runs off the file is a part unread, and a
        // clip that isn't an MP4 too.
        let mut cut = file.clone();
        let at = cut.len() - 8;
        cut[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(components(&mut cut.as_slice(), &Xmp::default()).unread);
        let mut broken = file.clone();
        let clip_at = broken.len() - 8 - index.len() - clip.len();
        broken[clip_at + 4..clip_at + 8].copy_from_slice(b"junk");
        let parts = components(&mut broken.as_slice(), &Xmp::default());
        assert!(parts.unread && parts.found.is_empty());
    }

    #[test]
    fn spots_embedded_gain_maps() {
        let mut heic = b"\0\0\0\x18ftypheic".to_vec();
        heic.extend_from_slice(APPLE_GAIN_MAP);
        assert!(embeds_gain_map(&heic));
        assert!(!embeds_gain_map(b"\xFF\xD8 plain old jpeg"));
    }
}
