// SPDX-License-Identifier: AGPL-3.0-only

//! Cleaning a JPEG: its APP segments before the picture, then the
//! pictures and clip it carries after it (an Ultra HDR gain map, Top
//! Shot's frames, a motion photo's clip), each in place.

use std::collections::{BTreeMap, HashSet};

use super::{Patches, StripError, StripLevel, isobmff, read, tiff, xmp};
use crate::{
    container::{self, ComponentKind},
    source::Source,
    xmp::{CAMERA, Xmp},
};

const EXIF: &[u8] = b"Exif\0";
const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const EXTENDED_XMP: &[u8] = b"http://ns.adobe.com/xmp/extension/\0";
const PHOTOSHOP: &[u8] = b"Photoshop 3.0\0";
const MPF: &[u8] = b"MPF\0";
/// Segments looked at before the picture's start at most.
const MAX_SEGMENTS: usize = 4096;

/// A segment taken out: its marker becomes `APP15`, which no reader
/// claims, and its contents zeroes.
fn filler(patches: &mut Patches, segment: u64, len: u16) {
    let mut bytes = vec![0xFF, 0xEF];
    bytes.extend_from_slice(&len.to_be_bytes());
    bytes.resize(2 + usize::from(len), 0);
    patches.push((segment, bytes));
}

/// One piece of an extended XMP packet.
struct Piece {
    offset: u32,
    data_at: u64,
    len: u64,
    segment: u64,
    segment_len: u16,
}

/// Patches cleaning the JPEG from `start` to `end` in `src`; with `parts`,
/// the pictures and clip it carries after its own too.
pub(super) fn jpeg(
    src: &mut dyn Source,
    start: u64,
    end: u64,
    level: StripLevel,
    parts: bool,
) -> Result<Patches, StripError> {
    if read(src, start, 2)? != [0xFF, 0xD8] {
        return Err(StripError::Malformed("a JPEG without its start"));
    }
    let mut patches = Patches::new();
    let mut packet: Option<Vec<u8>> = None;
    let mut mpf: Option<(u64, Vec<u8>)> = None;
    let mut extended: BTreeMap<Vec<u8>, (u32, Vec<Piece>)> = BTreeMap::new();
    let mut at = start + 2;
    for _ in 0..MAX_SEGMENTS {
        if at + 4 > end {
            return Err(StripError::Malformed("a JPEG ends among its segments"));
        }
        let head = read(src, at, 4)?;
        if head[0] != 0xFF {
            return Err(StripError::Malformed("a JPEG segment without its marker"));
        }
        if head[1] == 0xFF {
            // Fill bytes before a marker.
            at += 1;
            continue;
        }
        let marker = head[1];
        if matches!(marker, 0xDA | 0xD9) {
            break;
        }
        if marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            at += 2;
            continue;
        }
        let len = u16::from_be_bytes([head[2], head[3]]);
        let body = at + 4;
        let next = at + 2 + u64::from(len);
        if len < 2 || next > end {
            return Err(StripError::Malformed("a JPEG segment runs past the file"));
        }
        let body_len = u64::from(len) - 2;
        let mut contents = || read(src, body, body_len);
        match marker {
            0xE1 => {
                let bytes = contents()?;
                if bytes.starts_with(EXIF) && bytes.len() > 6 {
                    let tiff = &bytes[6..];
                    let cleaned = match level {
                        StripLevel::Location => tiff::exif_without_location(tiff),
                        StripLevel::All => tiff::minimal(tiff),
                    };
                    if cleaned != tiff {
                        patches.push((body + 6, cleaned));
                    }
                } else if bytes.starts_with(XMP) {
                    let original = &bytes[XMP.len()..];
                    match xmp::rewrite(original, level) {
                        Some(cleaned) if cleaned != original => {
                            patches.push((body + XMP.len() as u64, cleaned));
                        }
                        Some(_) => {}
                        None => filler(&mut patches, at, len),
                    }
                    packet.get_or_insert_with(|| original.to_vec());
                } else if bytes.starts_with(EXTENDED_XMP) && bytes.len() >= EXTENDED_XMP.len() + 40
                {
                    if level == StripLevel::All {
                        filler(&mut patches, at, len);
                    } else {
                        let h = EXTENDED_XMP.len();
                        let guid = bytes[h..h + 32].to_vec();
                        let full = u32::from_be_bytes(
                            bytes[h + 32..h + 36].try_into().unwrap_or_default(),
                        );
                        let offset = u32::from_be_bytes(
                            bytes[h + 36..h + 40].try_into().unwrap_or_default(),
                        );
                        let entry = extended.entry(guid).or_insert((full, Vec::new()));
                        entry.1.push(Piece {
                            offset,
                            data_at: body + h as u64 + 40,
                            len: body_len - h as u64 - 40,
                            segment: at,
                            segment_len: len,
                        });
                    }
                } else if level == StripLevel::All {
                    filler(&mut patches, at, len);
                }
            }
            0xED => {
                let bytes = contents()?;
                match (level, bytes.strip_prefix(PHOTOSHOP)) {
                    (StripLevel::Location, Some(resources)) => {
                        match tiff::irb_location(resources) {
                            Some(cleaned) if cleaned != resources => {
                                patches.push((body + PHOTOSHOP.len() as u64, cleaned));
                            }
                            Some(_) => {}
                            None => filler(&mut patches, at, len),
                        }
                    }
                    (StripLevel::Location, None) => {}
                    (StripLevel::All, _) => filler(&mut patches, at, len),
                }
            }
            0xE2 => {
                let bytes = contents()?;
                if bytes.starts_with(MPF) {
                    mpf = Some((body + MPF.len() as u64, bytes[MPF.len()..].to_vec()));
                }
            }
            // JUMBF (C2PA content credentials): what made it and when, and
            // sometimes where.
            0xEB => {
                let bytes = contents()?;
                let lower = bytes.to_ascii_lowercase();
                let places = [b"gps".as_slice(), b"location", b"latitude"]
                    .iter()
                    .any(|needle| crate::xmp::find(&lower, needle).is_some());
                if level == StripLevel::All || places {
                    filler(&mut patches, at, len);
                }
            }
            // Comments, and other applications' segments; Adobe's (APP14)
            // says how its colours are stored, and APP2 holds the colour
            // profile and the gain map's metadata.
            0xFE | 0xE3..=0xED | 0xEF if level == StripLevel::All => {
                filler(&mut patches, at, len);
            }
            _ => {}
        }
        at = next;
    }
    for (_, (full, mut pieces)) in extended {
        clean_extended(src, &mut patches, full, &mut pieces)?;
    }
    if !parts {
        return Ok(patches);
    }
    let mut done = HashSet::new();
    if let Some((base, mpf)) = mpf {
        for (offset, size) in mpf_images(&mpf) {
            let image = base + u64::from(offset);
            let image_end = image + u64::from(size);
            if offset == 0 || image_end > end || !done.insert(image) {
                continue;
            }
            if read(src, image, 2)? == [0xFF, 0xD8] {
                patches.extend(jpeg(src, image, image_end, level, false)?);
            }
        }
    }
    let xmp = packet.map(|p| Xmp::parse(&p)).unwrap_or_default();
    let says_parts = !xmp.directory.is_empty()
        || xmp.get(CAMERA, "MotionPhoto") == Some("1")
        || xmp.get(CAMERA, "MicroVideo") == Some("1")
        || end >= 8 && read(src, end - 4, 4)? == *b"SEFT";
    if says_parts && start == 0 && end == src.len() {
        patches.extend(carried(src, &xmp, level, &mut done)?);
    }
    Ok(patches)
}

/// Patches cleaning what a container directory, a MicroVideo offset or
/// Samsung's trailer says a still carries after its picture: JPEG frames
/// and gain maps, and the clip.
pub(super) fn carried(
    src: &mut dyn Source,
    xmp: &Xmp,
    level: StripLevel,
    done: &mut HashSet<u64>,
) -> Result<Patches, StripError> {
    let mut patches = Patches::new();
    for part in container::components(src, xmp).found {
        let range = part.range;
        if range.is_empty() || !done.insert(range.start) {
            continue;
        }
        if part.kind == ComponentKind::MotionClip {
            patches.extend(isobmff::video(src, range.start, range.end, level)?);
        } else if read(src, range.start, 2.min(range.end - range.start))? == [0xFF, 0xD8] {
            patches.extend(jpeg(src, range.start, range.end, level, false)?);
        }
    }
    Ok(patches)
}

/// The pieces of one extended XMP packet put together, cleaned of where it
/// was taken, and cut back into the same pieces; taken out whole when they
/// don't make one packet.
fn clean_extended(
    src: &mut dyn Source,
    patches: &mut Patches,
    full: u32,
    pieces: &mut [Piece],
) -> Result<(), StripError> {
    pieces.sort_by_key(|p| p.offset);
    let mut whole = Vec::new();
    let mut fits = true;
    for piece in pieces.iter() {
        if u64::from(piece.offset) != whole.len() as u64 {
            fits = false;
            break;
        }
        whole.extend(read(src, piece.data_at, piece.len)?);
    }
    let cleaned = if fits && whole.len() as u64 == u64::from(full) {
        xmp::rewrite(&whole, StripLevel::Location)
    } else {
        None
    };
    match cleaned {
        Some(cleaned) if cleaned != whole => {
            let mut from = 0usize;
            for piece in pieces.iter() {
                let len = piece.len as usize;
                patches.push((piece.data_at, cleaned[from..from + len].to_vec()));
                from += len;
            }
        }
        Some(_) => {}
        None => {
            for piece in pieces.iter() {
                filler(patches, piece.segment, piece.segment_len);
            }
        }
    }
    Ok(())
}

/// The offset (from the MPF header's TIFF) and size of each image an MPF
/// segment's index lists.
fn mpf_images(tiff: &[u8]) -> Vec<(u32, u32)> {
    let big = match tiff.get(..2) {
        Some(b"MM") => true,
        Some(b"II") => false,
        _ => return Vec::new(),
    };
    let u16_at = |at: usize| -> Option<u16> {
        let b: [u8; 2] = tiff.get(at..at + 2)?.try_into().ok()?;
        Some(if big {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        })
    };
    let u32_at = |at: usize| -> Option<u32> {
        let b: [u8; 4] = tiff.get(at..at + 4)?.try_into().ok()?;
        Some(if big {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        })
    };
    let Some(ifd) = u32_at(4).map(|v| v as usize) else {
        return Vec::new();
    };
    let count = u16_at(ifd).unwrap_or(0).min(64);
    for i in 0..usize::from(count) {
        let entry = ifd + 2 + i * 12;
        if u16_at(entry) != Some(0xB002) {
            continue;
        }
        let (Some(n), Some(at)) = (u32_at(entry + 4), u32_at(entry + 8)) else {
            return Vec::new();
        };
        let at = at as usize;
        return (0..(n as usize / 16).min(64))
            .filter_map(|k| {
                let e = at + k * 16;
                Some((u32_at(e + 8)?, u32_at(e + 4)?))
            })
            .collect();
    }
    Vec::new()
}
