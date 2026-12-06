// SPDX-License-Identifier: AGPL-3.0-only

//! Cleaning ISO base media files: a HEIF's (HEIC's, AVIF's) EXIF and XMP
//! items rewritten across their extents; an MP4's or QuickTime file's
//! location atoms and keys, or every metadata box, renamed `free`, which
//! nothing points into by offset; and JPEG XL's boxes, which work the same.

use std::collections::HashSet;

use super::{Patches, StripError, StripLevel, read, tiff, xmp};
use crate::{
    heif::{self, Box_},
    source::Source,
    xmp::{CAMERA, Xmp},
};

const XMP_UUID: [u8; 16] = [
    0xBE, 0x7A, 0xCF, 0xCB, 0x97, 0xA9, 0x42, 0xE8, 0x9C, 0x71, 0x99, 0x94, 0x91, 0xE3, 0xAF, 0xAC,
];
/// The largest `moov` read; past it the header isn't a phone's.
const MAX_MOOV: u64 = 64 << 20;
/// The largest `meta` box, EXIF or XMP item or XMP box read.
const MAX_META: u64 = 16 << 20;
/// Top-level boxes walked at most.
const MAX_BOXES: usize = 100_000;
/// Boxes nested deeper than this aren't looked into.
const MAX_DEPTH: u8 = 12;
/// Chunks of a freed track zeroed at most.
const MAX_CHUNKS: usize = 1 << 20;
/// Atoms that say where a video was taken: QuickTime's and Android's
/// `©xyz`, 3GPP's `loci`, and the `gps ` some cameras write.
const LOCATION_ATOMS: &[[u8; 4]] = &[*b"\xA9xyz", *b"loci", *b"gps ", *b"\xA9lox"];

/// A top-level box of the file.
#[derive(Debug, Clone)]
struct Top {
    kind: [u8; 4],
    start: u64,
    body: u64,
    end: u64,
}

fn top_boxes(src: &mut dyn Source, start: u64, end: u64) -> Result<Vec<Top>, StripError> {
    let mut out = Vec::new();
    let mut at = start;
    while at + 8 <= end {
        if out.len() >= MAX_BOXES {
            return Err(StripError::Malformed("too many boxes"));
        }
        let head = src.read_at(at, 16)?;
        let word = |i: usize| {
            u64::from(u32::from_be_bytes([
                head[i],
                head[i + 1],
                head[i + 2],
                head[i + 3],
            ]))
        };
        let (size, header) = match word(0) {
            0 => (end - at, 8),
            1 if head.len() >= 16 => ((word(8) << 32) | word(12), 16),
            1 => return Err(StripError::Malformed("a box ends early")),
            size => (size, 8),
        };
        if size < header || at.checked_add(size).is_none_or(|e| e > end) {
            return Err(StripError::Malformed("a box runs past the file"));
        }
        out.push(Top {
            kind: [head[4], head[5], head[6], head[7]],
            start: at,
            body: at + header,
            end: at + size,
        });
        at += size;
    }
    Ok(out)
}

/// Rename the box starting at `at` to `free`.
fn free(patches: &mut Patches, at: u64) {
    patches.push((at + 4, b"free".to_vec()));
}

/// Patches cleaning an ISO base media file: a HEIF still's items, a
/// video's header, and the clip a motion photo carries.
pub(super) fn isobmff(src: &mut dyn Source, level: StripLevel) -> Result<Patches, StripError> {
    let len = src.len();
    let top = top_boxes(src, 0, len)?;
    if let Some(ftyp) = top.iter().find(|b| &b.kind == b"ftyp") {
        let brands = read(src, ftyp.body, (ftyp.end - ftyp.body).min(256))?;
        if brands.chunks(4).any(|brand| brand == b"crx ") {
            return Err(StripError::Unsupported);
        }
    }
    let mut patches = Patches::new();
    let mut packet = None;
    let mut done = HashSet::new();
    let mut heif_meta = false;
    for b in &top {
        match &b.kind {
            b"meta" if top.iter().all(|t| &t.kind != b"moov") || is_heif_meta(src, b)? => {
                heif_meta = true;
                packet = heif_items(src, b, level, &mut patches)?;
            }
            b"mpvd" => {
                done.insert(b.body);
                patches.extend(video(src, b.body, b.end, level)?);
            }
            _ => {}
        }
    }
    patches.extend(video_boxes(src, &top, level, heif_meta, 0)?);
    let xmp = packet.map(|p| Xmp::parse(&p)).unwrap_or_default();
    if !xmp.directory.is_empty() || xmp.get(CAMERA, "MotionPhoto") == Some("1") {
        patches.extend(super::jpeg::carried(src, &xmp, level, &mut done)?);
    }
    Ok(patches)
}

/// Whether a top-level `meta` is a HEIF's, naming a primary item.
fn is_heif_meta(src: &mut dyn Source, meta: &Top) -> Result<bool, StripError> {
    let head = src.read_at(meta.body, 64)?;
    Ok(crate::xmp::find(&head, b"pitm").is_some())
}

/// Patches cleaning the EXIF and XMP items of the HEIF `meta` box `meta`;
/// returns the first XMP packet as it was, for the parts it lists.
fn heif_items(
    src: &mut dyn Source,
    meta: &Top,
    level: StripLevel,
    patches: &mut Patches,
) -> Result<Option<Vec<u8>>, StripError> {
    if meta.end - meta.start > MAX_META {
        return Err(StripError::Malformed("a meta box too large to read"));
    }
    let bytes = read(src, meta.start, meta.end - meta.start)?;
    let parsed = heif::parse_meta(&bytes).map_err(|_| StripError::Malformed("a HEIF meta box"))?;
    let idat = heif::find(&parsed.children, b"idat").map(|b| {
        (
            meta.start + b.body.start as u64,
            (b.body.end - b.body.start) as u64,
        )
    });
    let Some(iinf) = heif::find(&parsed.children, b"iinf") else {
        return Ok(None);
    };
    let infes = heif::infe_boxes(&bytes, iinf).map_err(|_| StripError::Malformed("a HEIF iinf"))?;
    let mut packet = None;
    for infe in infes {
        let Ok(infe) = heif::parse_infe(&bytes[infe.body.clone()]) else {
            continue;
        };
        let is_exif = &infe.kind == b"Exif";
        let is_xmp = &infe.kind == b"mime" && infe.content_type == b"application/rdf+xml";
        if !is_exif && !is_xmp {
            continue;
        }
        let Some(item) = parsed.iloc.items.iter().find(|i| i.id == infe.id) else {
            continue;
        };
        if item.data_ref != 0 {
            continue;
        }
        let (origin, limit) = match item.method {
            0 => (0, src.len()),
            1 => idat.ok_or(StripError::Malformed("an item in a missing idat"))?,
            _ => return Err(StripError::Unsupported),
        };
        let mut extents = Vec::new();
        for extent in &item.extents {
            let start = item
                .base
                .checked_add(extent.offset)
                .ok_or(StripError::Malformed("an item's extent"))?;
            let length = match extent.length {
                0 => limit
                    .checked_sub(start)
                    .ok_or(StripError::Malformed("an item's extent"))?,
                length => length,
            };
            if start.checked_add(length).is_none_or(|end| end > limit) {
                return Err(StripError::Malformed("an item runs past its data"));
            }
            extents.push((origin + start, length));
        }
        let total: u64 = extents.iter().map(|(_, l)| l).sum();
        if total > MAX_META {
            return Err(StripError::Malformed("a metadata item too large to read"));
        }
        let mut data = Vec::with_capacity(total as usize);
        for &(at, length) in &extents {
            data.extend(read(src, at, length)?);
        }
        let cleaned = if is_exif {
            let skip = data
                .get(..4)
                .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
                .unwrap_or(usize::MAX);
            let mut out = data.clone();
            match out.get_mut(4usize.saturating_add(skip)..) {
                Some(tiff) if !tiff.is_empty() => {
                    let cleaned = match level {
                        StripLevel::Location => tiff::exif_without_location(tiff),
                        StripLevel::All => tiff::minimal(tiff),
                    };
                    tiff.copy_from_slice(&cleaned);
                }
                // An item that doesn't say where its TIFF starts says
                // nothing after.
                _ => out.fill(0),
            }
            out
        } else {
            packet.get_or_insert_with(|| data.clone());
            xmp::rewrite(&data, level).unwrap_or_else(|| vec![b' '; data.len()])
        };
        if cleaned != data {
            let mut from = 0usize;
            for &(at, length) in &extents {
                let length = length as usize;
                patches.push((at, cleaned[from..from + length].to_vec()));
                from += length;
            }
        }
    }
    Ok(packet)
}

/// Patches cleaning the MP4 or QuickTime file from `start` to `end`: a
/// standalone video, or a clip a still carries.
pub(super) fn video(
    src: &mut dyn Source,
    start: u64,
    end: u64,
    level: StripLevel,
) -> Result<Patches, StripError> {
    let top = top_boxes(src, start, end)?;
    video_boxes(src, &top, level, false, start)
}

/// Patches cleaning a video's top-level boxes: its `moov`, and XMP kept in
/// a `uuid` box. A `meta` is a HEIF's own in `in_heif`, and left to it.
/// Sample offsets count from `origin`, where the file starts.
fn video_boxes(
    src: &mut dyn Source,
    top: &[Top],
    level: StripLevel,
    in_heif: bool,
    origin: u64,
) -> Result<Patches, StripError> {
    let mut patches = Patches::new();
    for b in top {
        let wanted = match &b.kind {
            b"moov" => true,
            b"uuid" => true,
            b"udta" => true,
            b"meta" => !in_heif,
            _ => false,
        };
        if !wanted {
            continue;
        }
        let size = b.end - b.start;
        if size > MAX_MOOV {
            return Err(StripError::Malformed("a video header too large to read"));
        }
        let bytes = read(src, b.start, size)?;
        let whole = Box_ {
            kind: b.kind,
            whole: 0..bytes.len(),
            body: (b.body - b.start) as usize..bytes.len(),
        };
        let mut found = Patches::new();
        match &b.kind {
            b"moov" => moov(&bytes, &whole, level, &mut found, &mut patches, origin)?,
            b"uuid" => uuid(&bytes, &whole, level, &mut found),
            b"udta" => udta(&bytes, &whole, level, &mut found, 0)?,
            _ => meta(&bytes, &whole, level, &mut found)?,
        }
        patches.extend(found.into_iter().map(|(at, bytes)| (b.start + at, bytes)));
    }
    Ok(patches)
}

fn children(bytes: &[u8], parent: &Box_, skip: usize) -> Result<Vec<Box_>, StripError> {
    heif::boxes(bytes, parent.body.start + skip..parent.body.end)
        .map_err(|_| StripError::Malformed("a box runs past its parent"))
}

fn moov(
    bytes: &[u8],
    moov: &Box_,
    level: StripLevel,
    patches: &mut Patches,
    media: &mut Patches,
    origin: u64,
) -> Result<(), StripError> {
    for child in children(bytes, moov, 0)? {
        match &child.kind {
            b"mvhd" if level == StripLevel::All => zero_times(bytes, &child, patches),
            b"trak" => trak(bytes, &child, level, patches, media, origin)?,
            b"udta" => udta(bytes, &child, level, patches, 0)?,
            b"meta" => meta(bytes, &child, level, patches)?,
            b"uuid" => uuid(bytes, &child, level, patches),
            _ => {}
        }
    }
    Ok(())
}

/// Zero when a `mvhd`, `tkhd` or `mdhd` says it was made and changed.
fn zero_times(bytes: &[u8], header: &Box_, patches: &mut Patches) {
    let at = header.body.start;
    let width = match bytes.get(at) {
        Some(1) => 8,
        Some(0) => 4,
        _ => return,
    };
    if at + 4 + 2 * width <= header.body.end {
        patches.push(((at + 4) as u64, vec![0; 2 * width]));
    }
}

/// The handler a track's `mdia/hdlr` names, and its `stsd` box.
fn handler_and_samples(
    bytes: &[u8],
    trak: &Box_,
) -> Result<(Option<[u8; 4]>, Option<Box_>), StripError> {
    let mut handler = None;
    let mut stsd = None;
    for child in children(bytes, trak, 0)? {
        if &child.kind != b"mdia" {
            continue;
        }
        for part in children(bytes, &child, 0)? {
            match &part.kind {
                b"hdlr" => {
                    handler = bytes
                        .get(part.body.start + 8..part.body.start + 12)
                        .map(|h| [h[0], h[1], h[2], h[3]]);
                }
                b"minf" => {
                    for stbl in children(bytes, &part, 0)?
                        .into_iter()
                        .filter(|b| &b.kind == b"stbl")
                    {
                        stsd = children(bytes, &stbl, 0)?
                            .into_iter()
                            .find(|b| &b.kind == b"stsd");
                    }
                }
                _ => {}
            }
        }
    }
    Ok((handler, stsd))
}

fn trak(
    bytes: &[u8],
    trak: &Box_,
    level: StripLevel,
    patches: &mut Patches,
    media: &mut Patches,
    origin: u64,
) -> Result<(), StripError> {
    let (handler, stsd) = handler_and_samples(bytes, trak)?;
    let picture_or_sound = matches!(handler.as_ref(), Some(b"vide" | b"soun"));
    if !picture_or_sound {
        // Timed metadata or text, where phones and action cameras keep a
        // track of where they were. Without everything, only one that
        // says it holds places goes.
        let places = stsd.is_some_and(|stsd| {
            let lower = bytes[stsd.whole.clone()].to_ascii_lowercase();
            [b"gpmd".as_slice(), b"location", b"gps"]
                .iter()
                .any(|needle| crate::xmp::find(&lower, needle).is_some())
        });
        if level == StripLevel::All || places {
            for (at, len) in samples(bytes, trak)? {
                media.push((origin + at, vec![0; len as usize]));
            }
            free_whole(trak, patches);
            return Ok(());
        }
    }
    for child in children(bytes, trak, 0)? {
        match &child.kind {
            b"tkhd" if level == StripLevel::All => zero_times(bytes, &child, patches),
            b"mdia" if level == StripLevel::All => {
                for part in children(bytes, &child, 0)? {
                    if &part.kind == b"mdhd" {
                        zero_times(bytes, &part, patches);
                    }
                }
            }
            b"udta" => udta(bytes, &child, level, patches, 0)?,
            b"meta" => meta(bytes, &child, level, patches)?,
            b"uuid" => uuid(bytes, &child, level, patches),
            _ => {}
        }
    }
    Ok(())
}

fn udta(
    bytes: &[u8],
    udta: &Box_,
    level: StripLevel,
    patches: &mut Patches,
    depth: u8,
) -> Result<(), StripError> {
    if level == StripLevel::All {
        free_whole(udta, patches);
        return Ok(());
    }
    if depth > MAX_DEPTH {
        return Ok(());
    }
    // QuickTime may end a `udta` with four zero bytes; they aren't a box.
    let end = if udta.body.end - udta.body.start >= 4
        && bytes[udta.body.end - 4..udta.body.end] == [0, 0, 0, 0]
    {
        udta.body.end - 4
    } else {
        udta.body.end
    };
    let list = heif::boxes(bytes, udta.body.start..end)
        .map_err(|_| StripError::Malformed("a udta runs past its parent"))?;
    for child in list {
        if LOCATION_ATOMS.contains(&child.kind) {
            free_whole(&child, patches);
        } else if &child.kind == b"XMP_" {
            let packet = &bytes[child.body.clone()];
            match xmp::rewrite(packet, level) {
                Some(cleaned) if cleaned != packet => {
                    patches.push((child.body.start as u64, cleaned));
                }
                Some(_) => {}
                None => free_whole(&child, patches),
            }
        } else if &child.kind == b"meta" {
            meta(bytes, &child, level, patches)?;
        }
    }
    Ok(())
}

/// A `meta` box: QuickTime's `mdta` keys, the location ones' items
/// dropped; iTunes-style `mdir` items, `©xyz` dropped; all of it without
/// everything.
fn meta(
    bytes: &[u8],
    meta: &Box_,
    level: StripLevel,
    patches: &mut Patches,
) -> Result<(), StripError> {
    if level == StripLevel::All {
        free_whole(meta, patches);
        return Ok(());
    }
    // ISO's `meta` is a full box; QuickTime's isn't.
    let skip = match bytes.get(meta.body.start + 4..meta.body.start + 8) {
        Some(b"hdlr") => 0,
        _ => 4,
    };
    let list = children(bytes, meta, skip)?;
    let handler = heif::find(&list, b"hdlr")
        .and_then(|h| bytes.get(h.body.start + 8..h.body.start + 12))
        .map(|h| [h[0], h[1], h[2], h[3]]);
    let Some(ilst) = heif::find(&list, b"ilst") else {
        return Ok(());
    };
    let items = children(bytes, ilst, 0)?;
    match handler.as_ref() {
        Some(b"mdta") => {
            let Some(keys) = heif::find(&list, b"keys") else {
                return Ok(());
            };
            let mut located = HashSet::new();
            let mut at = keys.body.start + 8;
            let mut index = 1u32;
            while at + 8 <= keys.body.end {
                let size =
                    u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap_or_default()) as usize;
                if size < 8 || at + size > keys.body.end {
                    return Err(StripError::Malformed("a QuickTime key runs past its box"));
                }
                let name = bytes[at + 8..at + size].to_ascii_lowercase();
                if crate::xmp::find(&name, b"location").is_some()
                    || crate::xmp::find(&name, b"gps").is_some()
                {
                    located.insert(index);
                }
                at += size;
                index += 1;
            }
            for item in items {
                if located.contains(&u32::from_be_bytes(item.kind))
                    || LOCATION_ATOMS.contains(&item.kind)
                {
                    free_whole(&item, patches);
                }
            }
        }
        _ => {
            for item in items.iter().filter(|i| LOCATION_ATOMS.contains(&i.kind)) {
                free_whole(item, patches);
            }
        }
    }
    Ok(())
}

/// Where a track's samples lie, as offsets from the start of its file and
/// lengths, chunk by chunk.
fn samples(bytes: &[u8], trak: &Box_) -> Result<Vec<(u64, u64)>, StripError> {
    let malformed = || StripError::Malformed("a track's sample table");
    let Some(stbl) = find_path(bytes, trak, &[b"mdia", b"minf", b"stbl"])? else {
        return Ok(Vec::new());
    };
    let table = children(bytes, &stbl, 0)?;
    let word = |at: usize| -> Result<u64, StripError> {
        bytes
            .get(at..at + 4)
            .map(|b| u64::from(u32::from_be_bytes([b[0], b[1], b[2], b[3]])))
            .ok_or_else(malformed)
    };
    let (Some(stsz), Some(stsc)) = (heif::find(&table, b"stsz"), heif::find(&table, b"stsc"))
    else {
        return Ok(Vec::new());
    };
    let offsets: Vec<u64> =
        if let Some(stco) = heif::find(&table, b"stco") {
            let n = word(stco.body.start + 4)? as usize;
            (0..n.min(MAX_CHUNKS))
                .map(|i| word(stco.body.start + 8 + i * 4))
                .collect::<Result<_, _>>()?
        } else if let Some(co64) = heif::find(&table, b"co64") {
            let n = word(co64.body.start + 4)? as usize;
            (0..n.min(MAX_CHUNKS))
                .map(|i| {
                    Ok((word(co64.body.start + 8 + i * 8)? << 32)
                        | word(co64.body.start + 12 + i * 8)?)
                })
                .collect::<Result<_, StripError>>()?
        } else {
            return Ok(Vec::new());
        };
    let uniform = word(stsz.body.start + 4)?;
    let count = word(stsz.body.start + 8)? as usize;
    let size = |i: usize| -> Result<u64, StripError> {
        if uniform != 0 {
            Ok(uniform)
        } else {
            word(stsz.body.start + 12 + i * 4)
        }
    };
    let runs = word(stsc.body.start + 4)? as usize;
    let mut run_starts = Vec::with_capacity(runs.min(MAX_CHUNKS));
    for r in 0..runs.min(MAX_CHUNKS) {
        let at = stsc.body.start + 8 + r * 12;
        run_starts.push((word(at)?, word(at + 4)?));
    }
    let mut out = Vec::with_capacity(offsets.len());
    let mut sample = 0usize;
    for (i, &offset) in offsets.iter().enumerate() {
        let chunk = i as u64 + 1;
        let per_chunk = run_starts
            .iter()
            .take_while(|(first, _)| *first <= chunk)
            .last()
            .map_or(0, |(_, n)| *n as usize);
        let mut len = 0u64;
        for _ in 0..per_chunk {
            if sample >= count {
                break;
            }
            len += size(sample)?;
            sample += 1;
        }
        if len > 0 {
            out.push((offset, len));
        }
    }
    Ok(out)
}

/// The box at `path` below `parent`, each step the first of its kind.
fn find_path(bytes: &[u8], parent: &Box_, path: &[&[u8; 4]]) -> Result<Option<Box_>, StripError> {
    let mut at = parent.clone();
    for kind in path {
        match children(bytes, &at, 0)?
            .into_iter()
            .find(|b| &b.kind == *kind)
        {
            Some(next) => at = next,
            None => return Ok(None),
        }
    }
    Ok(Some(at))
}

/// Rename a box `free` and zero what it held.
fn free_whole(item: &Box_, patches: &mut Patches) {
    free(patches, item.whole.start as u64);
    patches.push((item.body.start as u64, vec![0; item.body.len()]));
}

/// An XMP `uuid` box: cleaned, or without everything, freed.
fn uuid(bytes: &[u8], uuid: &Box_, level: StripLevel, patches: &mut Patches) {
    if bytes.get(uuid.body.start..uuid.body.start + 16) != Some(&XMP_UUID) {
        return;
    }
    let packet_at = uuid.body.start + 16;
    let packet = &bytes[packet_at..uuid.body.end];
    match (level, xmp::rewrite(packet, level)) {
        (StripLevel::Location, Some(cleaned)) if cleaned != packet => {
            patches.push((packet_at as u64, cleaned));
        }
        (StripLevel::Location, Some(_)) => {}
        _ => free_whole(uuid, patches),
    }
}

/// Patches cleaning a JPEG XL: its `Exif` and `xml ` boxes in place, and
/// a `jumb` (content credentials) freed. A bare codestream carries
/// nothing; metadata compressed in `brob` boxes can't be cleaned in place.
pub(super) fn jxl(src: &mut dyn Source, level: StripLevel) -> Result<Patches, StripError> {
    if read(src, 0, 2)? == [0xFF, 0x0A] {
        return Ok(Patches::new());
    }
    let len = src.len();
    let mut patches = Patches::new();
    for b in top_boxes(src, 0, len)? {
        let size = b.end - b.body;
        match &b.kind {
            b"brob" => {
                let inner = read(src, b.body, 4.min(size))?;
                if matches!(inner.as_slice(), b"Exif" | b"xml " | b"jumb") {
                    return Err(StripError::Unsupported);
                }
            }
            b"Exif" | b"xml " | b"jumb" if size > MAX_META => {
                return Err(StripError::Malformed("a metadata box too large to read"));
            }
            b"Exif" => {
                let data = read(src, b.body, size)?;
                let skip = data
                    .get(..4)
                    .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
                    .unwrap_or(usize::MAX);
                let mut out = data.clone();
                match out.get_mut(4usize.saturating_add(skip)..) {
                    Some(tiff) if !tiff.is_empty() => {
                        let cleaned = match level {
                            StripLevel::Location => tiff::exif_without_location(tiff),
                            StripLevel::All => tiff::minimal(tiff),
                        };
                        tiff.copy_from_slice(&cleaned);
                    }
                    _ => out.fill(0),
                }
                if out != data {
                    patches.push((b.body, out));
                }
            }
            b"xml " => {
                let data = read(src, b.body, size)?;
                let out = xmp::rewrite(&data, level).unwrap_or_else(|| vec![b' '; data.len()]);
                if out != data {
                    patches.push((b.body, out));
                }
            }
            b"jumb" => {
                let lower = read(src, b.body, size)?.to_ascii_lowercase();
                let places = [b"gps".as_slice(), b"location", b"latitude"]
                    .iter()
                    .any(|needle| crate::xmp::find(&lower, needle).is_some());
                if level == StripLevel::All || places {
                    free(&mut patches, b.start);
                    patches.push((b.body, vec![0; size as usize]));
                }
            }
            _ => {}
        }
    }
    Ok(patches)
}
