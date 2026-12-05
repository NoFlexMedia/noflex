// SPDX-License-Identifier: AGPL-3.0-only

//! The JPEG a RAW file carries for showing itself.
//!
//! Cameras embed a picture of each RAW as the camera rendered it, so the
//! file can be shown without developing the sensor data:
//!
//! - **TIFF-based RAWs** (DNG, NEF, CR2, ARW, PEF, SRW, RW2) keep it in one
//!   of their IFDs, either as `JPEGInterchangeFormat` and its length, as a
//!   single JPEG strip (`Compression` 6 or 7), or, in a Panasonic RW2, as
//!   `JpgFromRaw`. DNG and NEF put the large one in a SubIFD.
//! - **Fujifilm RAF** gives its JPEG's offset and length in its header.
//! - **Canon CR3** carries a `PRVW` box in its preview `uuid` box.
//!
//! The largest baseline or progressive JPEG found is the one returned;
//! lossless JPEG (`SOF3`) is how DNG and CR2 store sensor data, not a
//! picture.

use std::ops::Range;

/// TIFF's IFDs nested deeper than this are not followed.
const MAX_DEPTH: u8 = 4;
/// Entries read from one IFD at most.
const MAX_ENTRIES: u16 = 1024;
/// IFDs read from one file at most, so a looped chain ends.
const MAX_IFDS: usize = 64;

const COMPRESSION: u16 = 0x0103;
const STRIP_OFFSETS: u16 = 0x0111;
const STRIP_BYTE_COUNTS: u16 = 0x0117;
const SUB_IFDS: u16 = 0x014A;
const JPEG_OFFSET: u16 = 0x0201;
const JPEG_LENGTH: u16 = 0x0202;
const EXIF_IFD: u16 = 0x8769;
/// Panasonic's `JpgFromRaw`, an embedded JPEG kept as the tag's value.
const RW2_JPEG: u16 = 0x002E;

const RAF_MAGIC: &[u8] = b"FUJIFILMCCD-RAW ";
const CR3_PREVIEW_UUID: [u8; 16] = [
    0xea, 0xf4, 0x2b, 0x5e, 0x1c, 0x98, 0x4b, 0x88, 0xb9, 0xfb, 0xb7, 0xdc, 0x40, 0x6e, 0x4d, 0x16,
];

/// Where in `bytes` the largest picture a RAW carries lies, if it carries
/// one: a whole JPEG, from its `FFD8` to its end.
pub fn raw_preview(bytes: &[u8]) -> Option<Range<u64>> {
    let candidates: Vec<_> = if bytes.starts_with(RAF_MAGIC) {
        raf(bytes).into_iter().collect()
    } else if bytes.get(4..8) == Some(b"ftyp") {
        cr3(bytes).into_iter().collect()
    } else {
        tiff(bytes)
    };
    candidates
        .into_iter()
        .filter(|range| is_picture(bytes, range))
        .max_by_key(|range| range.end - range.start)
}

/// Whether `range` holds a JPEG of pixels: baseline, extended or
/// progressive, not lossless.
fn is_picture(bytes: &[u8], range: &Range<u64>) -> bool {
    picture_size(bytes, range).is_some()
}

/// The width and height of the JPEG of pixels `range` holds, as stored.
fn picture_size(bytes: &[u8], range: &Range<u64>) -> Option<(u32, u32)> {
    let start = usize::try_from(range.start).ok()?;
    let end = usize::try_from(range.end).ok()?;
    let jpeg = bytes.get(start..end)?;
    if !jpeg.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut at = 2;
    while let (Some(&0xFF), Some(&marker)) = (jpeg.get(at), jpeg.get(at + 1)) {
        match marker {
            // Fill bytes before a marker.
            0xFF => at += 1,
            0xC0..=0xC2 => {
                let shape = jpeg.get(at + 5..at + 9)?;
                let height = u16::from_be_bytes([shape[0], shape[1]]);
                let width = u16::from_be_bytes([shape[2], shape[3]]);
                return Some((u32::from(width), u32::from(height)));
            }
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xDA | 0xD9 => return None,
            _ => {
                let length = jpeg.get(at + 2..at + 4)?;
                at += 2 + usize::from(u16::from_be_bytes([length[0], length[1]]));
            }
        }
    }
    None
}

/// The size of [`raw_preview`]'s picture, as stored.
pub(crate) fn raw_preview_size(bytes: &[u8]) -> Option<(u32, u32)> {
    picture_size(bytes, &raw_preview(bytes)?)
}

/// A TIFF's byte order.
#[derive(Clone, Copy)]
struct Tiff<'a> {
    bytes: &'a [u8],
    little: bool,
}

impl Tiff<'_> {
    fn u16(self, at: usize) -> Option<u16> {
        let b: [u8; 2] = self.bytes.get(at..at + 2)?.try_into().ok()?;
        Some(if self.little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    }

    fn u32(self, at: usize) -> Option<u32> {
        let b: [u8; 4] = self.bytes.get(at..at + 4)?.try_into().ok()?;
        Some(if self.little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    }
}

/// One IFD entry: its type, count, and where its value lies (inline in the
/// entry when it fits in four bytes).
struct Entry {
    kind: u16,
    count: u32,
    value_at: usize,
}

impl Entry {
    /// Its values as unsigned integers, for `SHORT`, `LONG` and `IFD`.
    fn uints(&self, tiff: Tiff<'_>) -> Vec<u32> {
        let short = match self.kind {
            3 => true,
            4 | 13 => false,
            _ => return Vec::new(),
        };
        (0..self.count.min(u32::from(MAX_ENTRIES)) as usize)
            .map_while(|i| match short {
                true => tiff.u16(self.value_at + i * 2).map(u32::from),
                false => tiff.u32(self.value_at + i * 4),
            })
            .collect()
    }

    fn uint(&self, tiff: Tiff<'_>) -> Option<u32> {
        self.uints(tiff).first().copied()
    }
}

fn tiff(bytes: &[u8]) -> Vec<Range<u64>> {
    let little = match bytes.get(0..2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => return Vec::new(),
    };
    let tiff = Tiff { bytes, little };
    let mut found = Vec::new();
    let mut seen = Vec::new();
    // The magic number differs between makers (42, ORF's "RO", RW2's 0x55),
    // so only the byte order is checked.
    let mut next = tiff.u32(4);
    while let Some(at) = next.filter(|&at| at != 0) {
        next = ifd(tiff, at as usize, 0, &mut seen, &mut found);
    }
    found
}

/// Read the IFD at `at` and what it points to, adding each JPEG it names
/// to `found`; returns the next IFD in its chain.
fn ifd(
    tiff: Tiff<'_>,
    at: usize,
    depth: u8,
    seen: &mut Vec<usize>,
    found: &mut Vec<Range<u64>>,
) -> Option<u32> {
    if depth > MAX_DEPTH || seen.len() >= MAX_IFDS || seen.contains(&at) {
        return None;
    }
    seen.push(at);
    let count = tiff.u16(at)?.min(MAX_ENTRIES);
    let mut entries = Vec::with_capacity(usize::from(count));
    for i in 0..usize::from(count) {
        let entry = at + 2 + i * 12;
        let (Some(tag), Some(kind), Some(n)) =
            (tiff.u16(entry), tiff.u16(entry + 2), tiff.u32(entry + 4))
        else {
            break;
        };
        let size = match kind {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 | 11 | 13 => 4,
            _ => 8,
        };
        let value_at = if u64::from(n) * size <= 4 {
            entry + 8
        } else {
            match tiff.u32(entry + 8) {
                Some(offset) => offset as usize,
                None => continue,
            }
        };
        entries.push((
            tag,
            Entry {
                kind,
                count: n,
                value_at,
            },
        ));
    }
    let next = tiff.u32(at + 2 + usize::from(count) * 12);
    let get = |tag: u16| entries.iter().find(|(t, _)| *t == tag).map(|(_, e)| e);
    let uint = |tag: u16| get(tag).and_then(|e| e.uint(tiff));
    let range = |start: u32, length: u32| u64::from(start)..u64::from(start) + u64::from(length);

    if let (Some(start), Some(length)) = (uint(JPEG_OFFSET), uint(JPEG_LENGTH)) {
        found.push(range(start, length));
    }
    // A single JPEG strip; DNG's full-size sensor data is a lossless one,
    // which `is_picture` turns away.
    if matches!(uint(COMPRESSION), Some(6 | 7))
        && let (Some(offsets), Some(counts)) = (get(STRIP_OFFSETS), get(STRIP_BYTE_COUNTS))
        && let ([start], [length]) = (&offsets.uints(tiff)[..], &counts.uints(tiff)[..])
    {
        found.push(range(*start, *length));
    }
    if let Some(jpeg) = get(RW2_JPEG).filter(|e| e.kind == 7) {
        let start = jpeg.value_at as u64;
        found.push(start..start + u64::from(jpeg.count));
    }
    let children = get(SUB_IFDS)
        .map(|e| e.uints(tiff))
        .unwrap_or_default()
        .into_iter()
        .chain(uint(EXIF_IFD));
    for child in children {
        ifd(tiff, child as usize, depth + 1, seen, found);
    }
    next
}

fn raf(bytes: &[u8]) -> Option<Range<u64>> {
    let read = |at: usize| -> Option<u32> {
        Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
    };
    let (start, length) = (read(84)?, read(88)?);
    Some(u64::from(start)..u64::from(start) + u64::from(length))
}

fn cr3(bytes: &[u8]) -> Option<Range<u64>> {
    let read = |at: usize| -> Option<u32> {
        Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
    };
    let mut at = 0usize;
    while let Some(size) = read(at) {
        let size = match size {
            0 => bytes.len() - at,
            // A 64-bit size follows the type.
            1 => {
                let Some(large) = bytes.get(at + 8..at + 16) else {
                    break;
                };
                usize::try_from(u64::from_be_bytes(large.try_into().unwrap_or_default()))
                    .unwrap_or(usize::MAX)
            }
            size => size as usize,
        };
        if size < 8 {
            break;
        }
        if bytes.get(at + 4..at + 8) == Some(b"uuid")
            && bytes.get(at + 8..at + 24) == Some(&CR3_PREVIEW_UUID[..])
        {
            // Eight bytes the format leaves unexplained, then the `PRVW`
            // box: four unknown, two, width, height, two more, the JPEG's
            // length, and the JPEG.
            let prvw = at + 24 + 8;
            if bytes.get(prvw + 4..prvw + 8) == Some(b"PRVW")
                && let Some(length) = read(prvw + 20)
            {
                let start = (prvw + 24) as u64;
                return Some(start..start + u64::from(length));
            }
            return None;
        }
        at = at.saturating_add(size);
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const NEW_SUBFILE_TYPE: u16 = 0x00FE;

    /// A stand-in JPEG of `body` bytes, marked `sof`.
    pub(crate) fn jpeg(sof: u8, body: usize) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 0, 0, 0xFF, sof, 0, 2];
        out.resize(out.len() + body, 0x11);
        out.extend_from_slice(&[0xFF, 0xD9]);
        out
    }

    /// One IFD entry of `kind`, with `value` inline or an offset.
    fn entry(tag: u16, kind: u16, count: u32, value: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&tag.to_le_bytes());
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&value.to_le_bytes());
        out
    }

    fn ifd(entries: &[Vec<u8>], next: u32) -> Vec<u8> {
        let mut out = (entries.len() as u16).to_le_bytes().to_vec();
        for e in entries {
            out.extend_from_slice(e);
        }
        out.extend_from_slice(&next.to_le_bytes());
        out
    }

    /// A DNG as cameras and Adobe write one: IFD0 a small uncompressed
    /// thumbnail, then SubIFDs for the lossless-JPEG sensor data and for
    /// `preview`, a baseline JPEG strip.
    pub(crate) fn dng(preview: &[u8], orientation: u16) -> Vec<u8> {
        let sensor = jpeg(0xC3, 4000);
        let thumb = vec![0x80u8; 3 * 16 * 12];
        // Header, then IFD0 (6 entries), the SubIFD list, two SubIFDs of
        // 4 entries each, then the data.
        let ifd0_at = 8u32;
        let ifd0_len = 2 + 6 * 12 + 4;
        let list_at = ifd0_at + ifd0_len;
        let raw_at = list_at + 8;
        let sub_len = 2 + 4 * 12 + 4;
        let preview_ifd_at = raw_at + sub_len;
        let thumb_at = preview_ifd_at + sub_len;
        let sensor_at = thumb_at + thumb.len() as u32;
        let preview_at = sensor_at + sensor.len() as u32;
        let mut out = b"II*\0".to_vec();
        out.extend_from_slice(&ifd0_at.to_le_bytes());
        out.extend(ifd(
            &[
                entry(NEW_SUBFILE_TYPE, 4, 1, 1),
                entry(COMPRESSION, 3, 1, 1),
                entry(STRIP_OFFSETS, 4, 1, thumb_at),
                entry(0x0112, 3, 1, u32::from(orientation)),
                entry(STRIP_BYTE_COUNTS, 4, 1, thumb.len() as u32),
                entry(SUB_IFDS, 4, 2, list_at),
            ],
            0,
        ));
        out.extend_from_slice(&raw_at.to_le_bytes());
        out.extend_from_slice(&preview_ifd_at.to_le_bytes());
        out.extend(ifd(
            &[
                entry(NEW_SUBFILE_TYPE, 4, 1, 0),
                entry(COMPRESSION, 3, 1, 7),
                entry(STRIP_OFFSETS, 4, 1, sensor_at),
                entry(STRIP_BYTE_COUNTS, 4, 1, sensor.len() as u32),
            ],
            0,
        ));
        out.extend(ifd(
            &[
                entry(NEW_SUBFILE_TYPE, 4, 1, 1),
                entry(COMPRESSION, 3, 1, 7),
                entry(STRIP_OFFSETS, 4, 1, preview_at),
                entry(STRIP_BYTE_COUNTS, 4, 1, preview.len() as u32),
            ],
            0,
        ));
        out.extend_from_slice(&thumb);
        out.extend_from_slice(&sensor);
        out.extend_from_slice(preview);
        out
    }

    fn slice(bytes: &[u8], range: Range<u64>) -> &[u8] {
        &bytes[range.start as usize..range.end as usize]
    }

    #[test]
    fn finds_a_dngs_preview_and_passes_over_its_sensor_data() {
        let preview = jpeg(0xC0, 2000);
        let file = dng(&preview, 1);
        let found = raw_preview(&file).expect("a preview");
        assert_eq!(slice(&file, found), preview.as_slice());
    }

    #[test]
    fn a_raw_is_the_size_of_the_picture_it_carries() {
        // A 1600 by 1200 baseline JPEG's frame header.
        let mut preview = vec![0xFF, 0xD8, 0xFF, 0xC0, 0, 17, 8];
        preview.extend_from_slice(&1200u16.to_be_bytes());
        preview.extend_from_slice(&1600u16.to_be_bytes());
        preview.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1, 0xFF, 0xD9]);
        let file = dng(&preview, 6);
        assert_eq!(raw_preview_size(&file), Some((1600, 1200)));
        let meta = crate::read_still(&file);
        assert_eq!((meta.width, meta.height), (Some(1600), Some(1200)));
        assert_eq!(meta.display_size(), Some((1200, 1600)));
    }

    #[test]
    fn takes_the_larger_of_a_nefs_jpegs() {
        // IFD0 names a small JPEG; its SubIFD the large one.
        let (small, large) = (jpeg(0xC0, 100), jpeg(0xC2, 900));
        let sub_at = 8 + 2 + 3 * 12 + 4;
        let small_at = sub_at + 2 + 2 * 12 + 4;
        let large_at = small_at + small.len() as u32;
        let mut file = b"MM\0*".to_vec();
        // Big-endian, as Nikon writes.
        let be = |tag: u16, kind: u16, count: u32, value: u32| {
            let mut out = tag.to_be_bytes().to_vec();
            out.extend_from_slice(&kind.to_be_bytes());
            out.extend_from_slice(&count.to_be_bytes());
            out.extend_from_slice(&value.to_be_bytes());
            out
        };
        file.extend_from_slice(&8u32.to_be_bytes());
        file.extend_from_slice(&3u16.to_be_bytes());
        file.extend(be(SUB_IFDS, 4, 1, sub_at));
        file.extend(be(JPEG_OFFSET, 4, 1, small_at));
        file.extend(be(JPEG_LENGTH, 4, 1, small.len() as u32));
        file.extend_from_slice(&0u32.to_be_bytes());
        file.extend_from_slice(&2u16.to_be_bytes());
        file.extend(be(JPEG_OFFSET, 4, 1, large_at));
        file.extend(be(JPEG_LENGTH, 4, 1, large.len() as u32));
        file.extend_from_slice(&0u32.to_be_bytes());
        file.extend_from_slice(&small);
        file.extend_from_slice(&large);
        let found = raw_preview(&file).expect("a preview");
        assert_eq!(slice(&file, found), large.as_slice());
    }

    #[test]
    fn finds_a_rafs_and_a_cr3s() {
        let preview = jpeg(0xC0, 300);
        let mut raf = RAF_MAGIC.to_vec();
        raf.resize(100, 0);
        raf[84..88].copy_from_slice(&100u32.to_be_bytes());
        raf[88..92].copy_from_slice(&(preview.len() as u32).to_be_bytes());
        raf.extend_from_slice(&preview);
        assert_eq!(slice(&raf, raw_preview(&raf).expect("raf")), preview);

        let mut cr3 = Vec::new();
        cr3.extend_from_slice(&16u32.to_be_bytes());
        cr3.extend_from_slice(b"ftypcrx \0\0\0\x01");
        let prvw_len = 24 + preview.len();
        cr3.extend_from_slice(&((24 + 8 + prvw_len) as u32).to_be_bytes());
        cr3.extend_from_slice(b"uuid");
        cr3.extend_from_slice(&CR3_PREVIEW_UUID);
        cr3.extend_from_slice(&[0; 8]);
        cr3.extend_from_slice(&(prvw_len as u32).to_be_bytes());
        cr3.extend_from_slice(b"PRVW");
        cr3.extend_from_slice(&[0; 12]);
        cr3.extend_from_slice(&(preview.len() as u32).to_be_bytes());
        cr3.extend_from_slice(&preview);
        assert_eq!(slice(&cr3, raw_preview(&cr3).expect("cr3")), preview);
    }

    #[test]
    fn finds_nothing_in_what_carries_no_picture() {
        assert_eq!(raw_preview(b"II*\0\x08\0\0\0\0\0\0\0\0\0"), None);
        assert_eq!(raw_preview(&jpeg(0xC0, 10)), None);
        assert_eq!(raw_preview(&[]), None);
        // A JPEG range running past the end of the file.
        let mut file = b"II*\0\x08\0\0\0".to_vec();
        file.extend(ifd(
            &[entry(JPEG_OFFSET, 4, 1, 100), entry(JPEG_LENGTH, 4, 1, 50)],
            0,
        ));
        assert_eq!(raw_preview(&file), None);
    }
}
