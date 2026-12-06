// SPDX-License-Identifier: AGPL-3.0-only

//! A photo's EXIF, XMP and colour profile, to carry over to its optimized
//! AVIF copy, and the HEIF (ISOBMFF) boxes they and gain maps are read from.
//!
//! [`Embedded::read_from`] takes them from a JPEG's APP segments or a HEIF's
//! items (HEIC and AVIF share the container), reading only those parts of
//! the file, each capped: never the picture itself. [`crate::avif`] writes
//! them into the copy.

use std::ops::Range;

use crate::source::Source;

/// Why a HEIF file couldn't be read.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum HeifError {
    #[error("not a HEIF file: {0}")]
    Malformed(&'static str),
    #[error("reading the file failed: {0}")]
    Read(String),
}

impl From<std::io::Error> for HeifError {
    fn from(error: std::io::Error) -> Self {
        Self::Read(error.to_string())
    }
}

pub(crate) type Result<T> = std::result::Result<T, HeifError>;

pub(crate) fn malformed<T>(why: &'static str) -> Result<T> {
    Err(HeifError::Malformed(why))
}

/// The most of a `meta` box that's read: an iPhone's is tens of kilobytes.
pub(crate) const META_LIMIT: u64 = 4 << 20;
/// The most of an EXIF or XMP item that's read.
const METADATA_ITEM_LIMIT: u64 = 4 << 20;
/// JPEG segments looked at before giving up on finding the picture's start.
const JPEG_SEGMENT_LIMIT: usize = 1024;

/// The metadata a picture carries beside its pixels.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Embedded {
    /// EXIF, from its TIFF header on.
    pub exif: Option<Vec<u8>>,
    /// An XMP packet.
    pub xmp: Option<Vec<u8>>,
    /// An ICC colour profile.
    pub icc: Option<Vec<u8>>,
}

impl Embedded {
    /// What a JPEG or HEIF file carries; anything else carries nothing.
    pub fn read(mut bytes: &[u8]) -> Self {
        Self::read_from(&mut bytes)
    }

    /// [`read`](Self::read), reading only the file's metadata from
    /// `source`: at most 64 KiB of EXIF and XMP and 16 MiB of profile from
    /// a JPEG, and [`META_LIMIT`] and 4 MiB an item from a HEIF.
    pub fn read_from(source: &mut dyn Source) -> Self {
        match source.read_at(0, 2) {
            Ok(head) if head == [0xFF, 0xD8] => jpeg(source),
            Ok(_) => heif(source).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    /// [`primary_size`](Self::primary_size), reading only the `meta` box.
    pub fn primary_size_from(source: &mut dyn Source) -> Option<(u32, u32)> {
        Self::primary_size(&read_meta_box(source).ok()?)
    }

    /// The size of a HEIF's primary image, as its `ispe` says.
    pub fn primary_size(bytes: &[u8]) -> Option<(u32, u32)> {
        let meta = parse_meta(bytes).ok()?;
        let iprp = find(&meta.children, b"iprp")?;
        let parts = boxes(bytes, iprp.body.clone()).ok()?;
        let properties = boxes(bytes, find(&parts, b"ipco")?.body.clone()).ok()?;
        let ipma = Ipma::parse(&bytes[find(&parts, b"ipma")?.body.clone()]).ok()?;
        let (_, associations) = ipma.entries.iter().find(|(id, _)| *id == meta.primary)?;
        associations.iter().find_map(|&(_, index)| {
            let property = properties.get(usize::from(index).checked_sub(1)?)?;
            let body = bytes.get(property.body.clone())?;
            (&property.kind == b"ispe").then(|| {
                let width = u32::from_be_bytes(body.get(4..8)?.try_into().ok()?);
                let height = u32::from_be_bytes(body.get(8..12)?.try_into().ok()?);
                Some((width, height))
            })?
        })
    }

    pub fn is_empty(&self) -> bool {
        self.exif.is_none() && self.xmp.is_none() && self.icc.is_none()
    }

    /// Mark the EXIF as upright, for a copy whose pixels were turned to
    /// match it: otherwise a reader would turn them again.
    pub fn set_upright(&mut self) {
        if let Some(exif) = self.exif.as_mut() {
            set_orientation(exif, 1);
        }
    }

    /// `jpeg`, whose encoder wrote no EXIF, carrying this EXIF upright and
    /// without its thumbnail, for a picture made from the one it was read
    /// from: an edit keeps when, where and with what it was taken, but its
    /// pixels are turned already and the thumbnail would show it unedited.
    /// XMP and the colour profile aren't carried: an XMP's container
    /// directory describes parts the new picture doesn't have. Without EXIF,
    /// or with more than one APP1 segment holds, `jpeg` is returned as it is.
    pub fn exif_into_jpeg(&self, jpeg: &[u8]) -> Vec<u8> {
        const EXIF: &[u8] = b"Exif\0\0";
        let Some(mut tiff) = self.exif.clone() else {
            return jpeg.to_vec();
        };
        let Some(length) = u16::try_from(2 + EXIF.len() + tiff.len())
            .ok()
            .filter(|_| jpeg.starts_with(&[0xFF, 0xD8]))
        else {
            return jpeg.to_vec();
        };
        set_orientation(&mut tiff, 1);
        drop_thumbnail(&mut tiff);
        // After JFIF's APP0, which must come first, if there is one.
        let mut at = 2;
        if let Some(&[0xFF, 0xE0, high, low]) = jpeg.get(2..6) {
            at += 2 + usize::from(u16::from_be_bytes([high, low]));
        }
        let at = at.min(jpeg.len());
        let mut out = Vec::with_capacity(jpeg.len() + usize::from(length) + 2);
        out.extend_from_slice(&jpeg[..at]);
        out.extend_from_slice(&[0xFF, 0xE1]);
        out.extend_from_slice(&length.to_be_bytes());
        out.extend_from_slice(EXIF);
        out.extend_from_slice(&tiff);
        out.extend_from_slice(&jpeg[at..]);
        out
    }
}

/// A JPEG's segments before its picture: each marker, and where its
/// contents lie. Stops at the start of scan.
pub(crate) fn jpeg_segments(source: &mut dyn Source) -> Vec<(u8, Range<u64>)> {
    let mut out = Vec::new();
    let mut at = 2u64;
    while out.len() < JPEG_SEGMENT_LIMIT {
        let Ok(head) = source.read_at(at, 4) else {
            break;
        };
        let &[0xFF, marker, high, low] = head.as_slice() else {
            break;
        };
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        let len = u64::from(u16::from_be_bytes([high, low]));
        if len < 2 || at + 2 + len > source.len() {
            break;
        }
        out.push((marker, at + 4..at + 2 + len));
        at += 2 + len;
    }
    out
}

fn jpeg(source: &mut dyn Source) -> Embedded {
    const EXIF: &[u8] = b"Exif\0\0";
    const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
    const ICC: &[u8] = b"ICC_PROFILE\0";
    let mut out = Embedded::default();
    let mut icc_chunks: Vec<(u8, Vec<u8>)> = Vec::new();
    for (marker, range) in jpeg_segments(source) {
        if !matches!(marker, 0xE1 | 0xE2) {
            continue;
        }
        let Ok(body) = source.read_at(range.start, (range.end - range.start) as usize) else {
            break;
        };
        match marker {
            0xE1 if body.starts_with(EXIF) && out.exif.is_none() => {
                out.exif = Some(body[EXIF.len()..].to_vec());
            }
            0xE1 if body.starts_with(XMP) && out.xmp.is_none() => {
                out.xmp = Some(body[XMP.len()..].to_vec());
            }
            0xE2 if body.starts_with(ICC) && body.len() > ICC.len() + 2 => {
                icc_chunks.push((body[ICC.len()], body[ICC.len() + 2..].to_vec()));
            }
            _ => {}
        }
    }
    if !icc_chunks.is_empty() {
        icc_chunks.sort_by_key(|(seq, _)| *seq);
        out.icc = Some(
            icc_chunks
                .into_iter()
                .flat_map(|(_, chunk)| chunk)
                .collect(),
        );
    }
    out
}

/// Unlink IFD1, the EXIF thumbnail, by ending the chain at IFD0. Its bytes
/// stay, unread.
fn drop_thumbnail(tiff: &mut [u8]) {
    let big = match tiff.get(..2) {
        Some(b"MM") => true,
        Some(b"II") => false,
        _ => return,
    };
    let read = |at: usize, n: usize| -> Option<usize> {
        let b = tiff.get(at..at + n)?;
        Some(b.iter().enumerate().fold(0usize, |v, (i, &byte)| {
            let shift = if big { (n - 1 - i) * 8 } else { i * 8 };
            v | (usize::from(byte) << shift)
        }))
    };
    let Some(ifd) = read(4, 4) else {
        return;
    };
    let Some(count) = read(ifd, 2) else {
        return;
    };
    if let Some(next) = tiff.get_mut(ifd + 2 + count * 12..ifd + 6 + count * 12) {
        next.fill(0);
    }
}

/// Set EXIF orientation (IFD0's tag 0x0112) to `value`, where it's there.
fn set_orientation(tiff: &mut [u8], value: u16) {
    let big = match tiff.get(..2) {
        Some(b"MM") => true,
        Some(b"II") => false,
        _ => return,
    };
    let read16 = |b: &[u8], at: usize| -> Option<u16> {
        let v: [u8; 2] = b.get(at..at + 2)?.try_into().ok()?;
        Some(if big {
            u16::from_be_bytes(v)
        } else {
            u16::from_le_bytes(v)
        })
    };
    let read32 = |b: &[u8], at: usize| -> Option<u32> {
        let v: [u8; 4] = b.get(at..at + 4)?.try_into().ok()?;
        Some(if big {
            u32::from_be_bytes(v)
        } else {
            u32::from_le_bytes(v)
        })
    };
    let Some(ifd) = read32(tiff, 4).map(|o| o as usize) else {
        return;
    };
    let Some(count) = read16(tiff, ifd) else {
        return;
    };
    for entry in 0..usize::from(count) {
        let at = ifd + 2 + entry * 12;
        if read16(tiff, at) == Some(0x0112) && read16(tiff, at + 2) == Some(3) {
            let bytes = if big {
                value.to_be_bytes()
            } else {
                value.to_le_bytes()
            };
            if let Some(slot) = tiff.get_mut(at + 8..at + 10) {
                slot.copy_from_slice(&bytes);
            }
            return;
        }
    }
}

// ---- ISOBMFF ---------------------------------------------------------------

/// A box: its type, and where its whole and its contents lie in the buffer
/// it was read from.
#[derive(Debug, Clone)]
pub(crate) struct Box_ {
    pub(crate) kind: [u8; 4],
    pub(crate) whole: Range<usize>,
    pub(crate) body: Range<usize>,
}

pub(crate) fn boxes(bytes: &[u8], within: Range<usize>) -> Result<Vec<Box_>> {
    let mut out = Vec::new();
    let mut at = within.start;
    while at + 8 <= within.end {
        let size = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap_or_default()) as usize;
        let kind: [u8; 4] = bytes[at + 4..at + 8].try_into().unwrap_or_default();
        let (size, head) = match size {
            0 => (within.end - at, 8),
            1 => {
                let Some(wide) = bytes.get(at + 8..at + 16) else {
                    return malformed("a box runs past the file");
                };
                let wide = u64::from_be_bytes(wide.try_into().unwrap_or_default());
                (usize::try_from(wide).unwrap_or(usize::MAX), 16)
            }
            size => (size, 8),
        };
        if size < head || at + size > within.end {
            return malformed("a box runs past its parent");
        }
        out.push(Box_ {
            kind,
            whole: at..at + size,
            body: at + head..at + size,
        });
        at += size;
    }
    Ok(out)
}

pub(crate) fn find<'a>(list: &'a [Box_], kind: &[u8; 4]) -> Option<&'a Box_> {
    list.iter().find(|b| &b.kind == kind)
}

pub(crate) fn new_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 8);
    out.extend_from_slice(
        &u32::try_from(body.len() + 8)
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    out
}

pub(crate) fn full_box(kind: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let mut head = flags.to_be_bytes();
    head[0] = version;
    let mut all = head.to_vec();
    all.extend_from_slice(body);
    new_box(kind, &all)
}

/// A reader over a box's contents.
pub(crate) struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let Some(out) = self.bytes.get(self.at..self.at + n) else {
            return malformed("a box ends early");
        };
        self.at += n;
        Ok(out)
    }

    pub(crate) fn uint(&mut self, size: usize) -> Result<u64> {
        Ok(self
            .take(size)?
            .iter()
            .fold(0u64, |acc, &b| (acc << 8) | u64::from(b)))
    }

    pub(crate) fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    pub(crate) fn u16(&mut self) -> Result<u16> {
        Ok(self.uint(2)? as u16)
    }

    pub(crate) fn u32(&mut self) -> Result<u32> {
        Ok(self.uint(4)? as u32)
    }

    pub(crate) fn cstring(&mut self) -> Result<&'a [u8]> {
        let rest = &self.bytes[self.at.min(self.bytes.len())..];
        let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
        self.at += (end + 1).min(rest.len());
        Ok(&rest[..end])
    }
}

pub(crate) fn put_uint(out: &mut Vec<u8>, value: u64, size: usize) {
    out.extend_from_slice(&value.to_be_bytes()[8 - size..]);
}

#[derive(Debug, Clone)]
pub(crate) struct Extent {
    pub(crate) index: u64,
    pub(crate) offset: u64,
    pub(crate) length: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct IlocItem {
    pub(crate) id: u32,
    pub(crate) method: u16,
    pub(crate) data_ref: u16,
    pub(crate) base: u64,
    pub(crate) extents: Vec<Extent>,
}

#[derive(Debug, Clone)]
pub(crate) struct Iloc {
    pub(crate) version: u8,
    pub(crate) offset_size: usize,
    pub(crate) length_size: usize,
    pub(crate) base_size: usize,
    pub(crate) index_size: usize,
    pub(crate) items: Vec<IlocItem>,
}

impl Iloc {
    pub(crate) fn parse(body: &[u8]) -> Result<Self> {
        let mut c = Cursor::new(body);
        let version = c.u8()?;
        c.take(3)?;
        let sizes = c.u8()?;
        let more = c.u8()?;
        let (offset_size, length_size) = (usize::from(sizes >> 4), usize::from(sizes & 15));
        let base_size = usize::from(more >> 4);
        let index_size = if version >= 1 {
            usize::from(more & 15)
        } else {
            0
        };
        let count = if version < 2 {
            u32::from(c.u16()?)
        } else {
            c.u32()?
        };
        let mut items = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let id = if version < 2 {
                u32::from(c.u16()?)
            } else {
                c.u32()?
            };
            let method = if version >= 1 { c.u16()? & 15 } else { 0 };
            let data_ref = c.u16()?;
            let base = c.uint(base_size)?;
            let extent_count = c.u16()?;
            let mut extents = Vec::with_capacity(usize::from(extent_count));
            for _ in 0..extent_count {
                extents.push(Extent {
                    index: c.uint(index_size)?,
                    offset: c.uint(offset_size)?,
                    length: c.uint(length_size)?,
                });
            }
            items.push(IlocItem {
                id,
                method,
                data_ref,
                base,
                extents,
            });
        }
        Ok(Self {
            version,
            offset_size,
            length_size,
            base_size,
            index_size,
            items,
        })
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut body = vec![
            ((self.offset_size << 4) | self.length_size) as u8,
            ((self.base_size << 4) | self.index_size) as u8,
        ];
        if self.version < 2 {
            put_uint(&mut body, self.items.len() as u64, 2);
        } else {
            put_uint(&mut body, self.items.len() as u64, 4);
        }
        for item in &self.items {
            put_uint(
                &mut body,
                u64::from(item.id),
                if self.version < 2 { 2 } else { 4 },
            );
            if self.version >= 1 {
                put_uint(&mut body, u64::from(item.method), 2);
            }
            put_uint(&mut body, u64::from(item.data_ref), 2);
            put_uint(&mut body, item.base, self.base_size);
            put_uint(&mut body, item.extents.len() as u64, 2);
            for extent in &item.extents {
                put_uint(&mut body, extent.index, self.index_size);
                put_uint(&mut body, extent.offset, self.offset_size);
                put_uint(&mut body, extent.length, self.length_size);
            }
        }
        full_box(b"iloc", self.version, 0, &body)
    }

    /// The bytes of `item`, from `file` or from `idat`, unless they come
    /// to more than `limit`.
    pub(crate) fn read(
        &self,
        item: u32,
        file: &mut dyn Source,
        idat: Option<&[u8]>,
        limit: u64,
    ) -> Option<Vec<u8>> {
        let item = self.items.iter().find(|i| i.id == item)?;
        if item.method == 1 {
            let mut idat = idat?;
            return self.read_extents(item, &mut idat, limit);
        }
        (item.method == 0).then_some(())?;
        self.read_extents(item, file, limit)
    }

    fn read_extents(
        &self,
        item: &IlocItem,
        source: &mut dyn Source,
        limit: u64,
    ) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        for extent in &item.extents {
            let start = item.base.checked_add(extent.offset)?;
            let length = match extent.length {
                0 => source.len().checked_sub(start)?,
                length => length,
            };
            if out.len() as u64 + length > limit {
                return None;
            }
            let read = source.read_at(start, usize::try_from(length).ok()?).ok()?;
            (read.len() as u64 == length).then_some(())?;
            out.extend(read);
        }
        Some(out)
    }

    /// The bytes of `item`, from the file or from `idat`.
    #[cfg(test)]
    pub(crate) fn data(&self, item: u32, file: &[u8], idat: Option<&[u8]>) -> Option<Vec<u8>> {
        let item = self.items.iter().find(|i| i.id == item)?;
        let source = match item.method {
            0 => file,
            1 => idat?,
            _ => return None,
        };
        let mut out = Vec::new();
        for extent in &item.extents {
            let start = usize::try_from(item.base + extent.offset).ok()?;
            let end = match extent.length {
                0 => source.len(),
                length => start.checked_add(usize::try_from(length).ok()?)?,
            };
            out.extend_from_slice(source.get(start..end)?);
        }
        Some(out)
    }
}

/// An `infe`: its id, type, and for `mime` items the content type.
pub(crate) struct Infe {
    pub(crate) id: u32,
    pub(crate) kind: [u8; 4],
    pub(crate) content_type: Vec<u8>,
}

pub(crate) fn parse_infe(body: &[u8]) -> Result<Infe> {
    let mut c = Cursor::new(body);
    let version = c.u8()?;
    c.take(3)?;
    if version < 2 {
        return malformed("an infe older than version 2");
    }
    let id = if version == 2 {
        u32::from(c.u16()?)
    } else {
        c.u32()?
    };
    c.u16()?;
    let kind: [u8; 4] = c.take(4)?.try_into().unwrap_or_default();
    c.cstring()?;
    let content_type = if &kind == b"mime" {
        c.cstring()?.to_vec()
    } else {
        Vec::new()
    };
    Ok(Infe {
        id,
        kind,
        content_type,
    })
}

/// The children of `iinf`, after its count.
pub(crate) fn infe_boxes(bytes: &[u8], iinf: &Box_) -> Result<Vec<Box_>> {
    let Some(&version) = bytes.get(iinf.body.start) else {
        return malformed("an empty iinf");
    };
    let skip = 4 + if version == 0 { 2 } else { 4 };
    boxes(bytes, iinf.body.start + skip..iinf.body.end)
}

#[derive(Debug, Clone)]
pub(crate) struct Ipma {
    /// Each item's properties: 1-based indices into `ipco`, and whether each
    /// is essential.
    pub(crate) entries: Vec<(u32, Vec<(bool, u16)>)>,
}

impl Ipma {
    pub(crate) fn parse(body: &[u8]) -> Result<Self> {
        let mut c = Cursor::new(body);
        let version = c.u8()?;
        let flags = c.uint(3)? as u32;
        let count = c.u32()?;
        let mut entries = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let id = if version < 1 {
                u32::from(c.u16()?)
            } else {
                c.u32()?
            };
            let n = c.u8()?;
            let mut associations = Vec::with_capacity(usize::from(n));
            for _ in 0..n {
                associations.push(if flags & 1 == 1 {
                    let v = c.u16()?;
                    (v & 0x8000 != 0, v & 0x7FFF)
                } else {
                    let v = c.u8()?;
                    (v & 0x80 != 0, u16::from(v & 0x7F))
                });
            }
            entries.push((id, associations));
        }
        Ok(Self { entries })
    }
}

/// The parts of a HEIF `meta` box this reads.
pub(crate) struct Meta {
    pub(crate) children: Vec<Box_>,
    pub(crate) primary: u32,
    pub(crate) iloc: Iloc,
}

pub(crate) fn parse_meta(bytes: &[u8]) -> Result<Meta> {
    let top = boxes(bytes, 0..bytes.len())?;
    let Some(meta) = find(&top, b"meta").cloned() else {
        return malformed("no meta box");
    };
    let children = boxes(bytes, meta.body.start + 4..meta.body.end)?;
    let Some(pitm) = find(&children, b"pitm") else {
        return malformed("no primary item");
    };
    let mut c = Cursor::new(&bytes[pitm.body.clone()]);
    let version = c.u8()?;
    c.take(3)?;
    let primary = if version == 0 {
        u32::from(c.u16()?)
    } else {
        c.u32()?
    };
    let Some(iloc) = find(&children, b"iloc") else {
        return malformed("no iloc");
    };
    let iloc = Iloc::parse(&bytes[iloc.body.clone()])?;
    Ok(Meta {
        children,
        primary,
        iloc,
    })
}

/// A HEIF's `meta` box alone, wherever it lies among the top-level boxes,
/// read from `source` as a buffer [`parse_meta`] reads.
pub(crate) fn read_meta_box(source: &mut dyn Source) -> Result<Vec<u8>> {
    let mut at = 0u64;
    // A HEIF has a handful of top-level boxes; past that it isn't one.
    for _ in 0..64 {
        let head = source.read_at(at, 16)?;
        if head.len() < 8 {
            break;
        }
        let size = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
        let size = match size {
            0 => source.len() - at,
            1 if head.len() == 16 => u64::from_be_bytes(head[8..16].try_into().unwrap_or_default()),
            size => size,
        };
        if size < 8 {
            break;
        }
        if &head[4..8] == b"meta" {
            if size > META_LIMIT {
                return malformed("a meta box too large to read");
            }
            return Ok(source.read_at(at, size as usize)?);
        }
        at = at.saturating_add(size);
    }
    malformed("no meta box")
}

fn heif(source: &mut dyn Source) -> Result<Embedded> {
    let buffer = read_meta_box(source)?;
    let bytes = buffer.as_slice();
    let meta = parse_meta(bytes)?;
    let idat = find(&meta.children, b"idat").map(|b| &bytes[b.body.clone()]);
    let mut out = Embedded::default();
    if let Some(iinf) = find(&meta.children, b"iinf") {
        for infe in infe_boxes(bytes, iinf)? {
            let Ok(infe) = parse_infe(&bytes[infe.body.clone()]) else {
                continue;
            };
            let mut data = || {
                meta.iloc
                    .read(infe.id, &mut *source, idat, METADATA_ITEM_LIMIT)
            };
            if &infe.kind == b"Exif" && out.exif.is_none() {
                // A four-byte offset to the TIFF header leads the item.
                out.exif = data().and_then(|d| {
                    let skip = u32::from_be_bytes(d.get(..4)?.try_into().ok()?) as usize;
                    d.get(4 + skip..).map(<[u8]>::to_vec)
                });
            } else if &infe.kind == b"mime"
                && infe.content_type == b"application/rdf+xml"
                && out.xmp.is_none()
            {
                out.xmp = data();
            }
        }
    }
    if let (Some(iprp), true) = (find(&meta.children, b"iprp"), out.icc.is_none()) {
        let parts = boxes(bytes, iprp.body.clone())?;
        if let (Some(ipco), Some(ipma)) = (find(&parts, b"ipco"), find(&parts, b"ipma")) {
            let properties = boxes(bytes, ipco.body.clone())?;
            let ipma = Ipma::parse(&bytes[ipma.body.clone()])?;
            let primary = ipma.entries.iter().find(|(id, _)| *id == meta.primary);
            for &(_, index) in primary.map(|(_, a)| a.as_slice()).unwrap_or_default() {
                let Some(property) = properties.get(usize::from(index).wrapping_sub(1)) else {
                    continue;
                };
                let body = &bytes[property.body.clone()];
                if &property.kind == b"colr" && matches!(body.get(..4), Some(b"prof" | b"rICC")) {
                    out.icc = Some(body[4..].to_vec());
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiff_with_orientation(value: u16) -> Vec<u8> {
        let mut tiff = b"MM\0\x2A\0\0\0\x08".to_vec();
        tiff.extend_from_slice(&1u16.to_be_bytes());
        tiff.extend_from_slice(&0x0112u16.to_be_bytes());
        tiff.extend_from_slice(&3u16.to_be_bytes());
        tiff.extend_from_slice(&1u32.to_be_bytes());
        tiff.extend_from_slice(&value.to_be_bytes());
        tiff.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        tiff
    }

    #[test]
    fn reads_what_a_jpeg_carries() {
        let mut jpeg = vec![0xFF, 0xD8];
        let mut segment = |marker: u8, body: Vec<u8>| {
            jpeg.extend_from_slice(&[0xFF, marker]);
            jpeg.extend_from_slice(&u16::try_from(body.len() + 2).unwrap().to_be_bytes());
            jpeg.extend(body);
        };
        let tiff = tiff_with_orientation(8);
        segment(0xE1, [b"Exif\0\0".as_slice(), &tiff].concat());
        segment(
            0xE2,
            [b"ICC_PROFILE\0\x02\x02".as_slice(), b"second"].concat(),
        );
        segment(
            0xE2,
            [b"ICC_PROFILE\0\x01\x02".as_slice(), b"first "].concat(),
        );
        segment(
            0xE1,
            [b"http://ns.adobe.com/xap/1.0/\0".as_slice(), b"<x/>"].concat(),
        );
        jpeg.extend_from_slice(&[0xFF, 0xDA, 0, 2, 0xFF, 0xD9]);
        let read = Embedded::read(&jpeg);
        assert_eq!(read.exif, Some(tiff));
        assert_eq!(read.icc.as_deref(), Some(b"first second".as_slice()));
        assert_eq!(read.xmp.as_deref(), Some(b"<x/>".as_slice()));
        assert_eq!(Embedded::read(b"\x89PNG"), Embedded::default());
    }

    #[test]
    fn carries_exif_into_an_edited_jpeg_upright_and_without_its_thumbnail() {
        use ::exif::{Field, In, Rational, Tag, Value};
        let ascii = |tag, text: &str| Field {
            tag,
            ifd_num: In::PRIMARY,
            value: Value::Ascii(vec![text.as_bytes().to_vec()]),
        };
        let degrees = |tag, d: u32| Field {
            tag,
            ifd_num: In::PRIMARY,
            value: Value::Rational(vec![
                Rational { num: d, denom: 1 },
                Rational { num: 0, denom: 1 },
                Rational { num: 0, denom: 1 },
            ]),
        };
        let original = crate::exif::tests::jpeg_with_exif(&[
            ascii(Tag::Make, "Google"),
            ascii(Tag::Model, "Pixel 9"),
            ascii(Tag::DateTimeOriginal, "2026:07:04 21:15:30"),
            ascii(Tag::GPSLatitudeRef, "N"),
            degrees(Tag::GPSLatitude, 37),
            ascii(Tag::GPSLongitudeRef, "W"),
            degrees(Tag::GPSLongitude, 122),
            Field {
                tag: Tag::Orientation,
                ifd_num: In::PRIMARY,
                value: Value::Short(vec![6]),
            },
        ]);
        let was = crate::read_still(&original);
        assert_eq!(was.orientation.value(), 6);

        // As an encoder writes one: JFIF first, then the picture.
        let mut edited = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16];
        edited.extend_from_slice(b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
        edited.extend_from_slice(&[0xFF, 0xDA, 0, 2, 0xFF, 0xD9]);
        let carried = Embedded::read(&original).exif_into_jpeg(&edited);
        assert_eq!(&carried[2..4], &[0xFF, 0xE0], "JFIF stays first");
        let now = crate::read_still(&carried);
        assert_eq!(now.taken_at, was.taken_at);
        assert_eq!(now.location, was.location);
        assert!(now.location.is_some());
        assert_eq!(
            (now.camera_make.as_deref(), now.camera_model.as_deref()),
            (Some("Google"), Some("Pixel 9"))
        );
        assert_eq!(now.orientation.value(), 1, "its pixels are turned already");
        assert_eq!(
            Embedded::default().exif_into_jpeg(&edited),
            edited,
            "nothing to carry"
        );

        let mut with_thumbnail = tiff_with_orientation(1);
        let next = with_thumbnail.len() - 4;
        with_thumbnail[next..].copy_from_slice(&26u32.to_be_bytes());
        drop_thumbnail(&mut with_thumbnail);
        assert_eq!(&with_thumbnail[next..], &[0, 0, 0, 0]);
    }
}
