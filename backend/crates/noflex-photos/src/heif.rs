// SPDX-License-Identifier: AGPL-3.0-only

//! Carrying a photo's EXIF, XMP and colour profile over to its optimized
//! AVIF copy.
//!
//! [`Embedded::read`] takes them from a JPEG's APP segments or a HEIF's
//! items (HEIC and AVIF share the container). [`Embedded::attach`] adds them
//! to an AVIF whose encoder wrote none: EXIF and XMP as items describing
//! the primary image, the profile as its `colr` property. The picture's own
//! bytes don't move, only the offsets that point at them.

use std::ops::Range;

/// Why metadata couldn't be added to an AVIF.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum HeifError {
    #[error("not a HEIF file: {0}")]
    Malformed(&'static str),
}

type Result<T> = std::result::Result<T, HeifError>;

fn malformed<T>(why: &'static str) -> Result<T> {
    Err(HeifError::Malformed(why))
}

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
    pub fn read(bytes: &[u8]) -> Self {
        if bytes.starts_with(&[0xFF, 0xD8]) {
            return jpeg(bytes);
        }
        heif(bytes).unwrap_or_default()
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

    /// `avif` with this metadata added to its primary image.
    ///
    /// # Errors
    /// `avif` isn't a HEIF file this can follow: no `meta`, `iloc`, `iinf`
    /// or primary item.
    pub fn attach(&self, avif: &[u8]) -> Result<Vec<u8>> {
        if self.is_empty() {
            return Ok(avif.to_vec());
        }
        attach(avif, self)
    }
}

fn jpeg(bytes: &[u8]) -> Embedded {
    const EXIF: &[u8] = b"Exif\0\0";
    const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
    const ICC: &[u8] = b"ICC_PROFILE\0";
    let mut out = Embedded::default();
    let mut icc_chunks: Vec<(u8, &[u8])> = Vec::new();
    let mut at = 2;
    while let Some(&[0xFF, marker, high, low]) = bytes.get(at..at + 4) {
        // Start of scan: the metadata is all before it.
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        let len = usize::from(u16::from_be_bytes([high, low]));
        let Some(body) = bytes.get(at + 4..at + 2 + len) else {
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
                icc_chunks.push((body[ICC.len()], &body[ICC.len() + 2..]));
            }
            _ => {}
        }
        at += 2 + len;
    }
    if !icc_chunks.is_empty() {
        icc_chunks.sort_by_key(|(seq, _)| *seq);
        out.icc = Some(
            icc_chunks
                .iter()
                .flat_map(|(_, chunk)| chunk.iter().copied())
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
struct Box_ {
    kind: [u8; 4],
    whole: Range<usize>,
    body: Range<usize>,
}

fn boxes(bytes: &[u8], within: Range<usize>) -> Result<Vec<Box_>> {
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

fn find<'a>(list: &'a [Box_], kind: &[u8; 4]) -> Option<&'a Box_> {
    list.iter().find(|b| &b.kind == kind)
}

fn new_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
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

fn full_box(kind: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let mut head = flags.to_be_bytes();
    head[0] = version;
    let mut all = head.to_vec();
    all.extend_from_slice(body);
    new_box(kind, &all)
}

/// A reader over a box's contents.
struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let Some(out) = self.bytes.get(self.at..self.at + n) else {
            return malformed("a box ends early");
        };
        self.at += n;
        Ok(out)
    }

    fn uint(&mut self, size: usize) -> Result<u64> {
        Ok(self
            .take(size)?
            .iter()
            .fold(0u64, |acc, &b| (acc << 8) | u64::from(b)))
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(self.uint(2)? as u16)
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(self.uint(4)? as u32)
    }

    fn cstring(&mut self) -> Result<&'a [u8]> {
        let rest = &self.bytes[self.at.min(self.bytes.len())..];
        let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
        self.at += (end + 1).min(rest.len());
        Ok(&rest[..end])
    }
}

fn put_uint(out: &mut Vec<u8>, value: u64, size: usize) {
    out.extend_from_slice(&value.to_be_bytes()[8 - size..]);
}

#[derive(Debug, Clone)]
struct Extent {
    index: u64,
    offset: u64,
    length: u64,
}

#[derive(Debug, Clone)]
struct IlocItem {
    id: u32,
    method: u16,
    data_ref: u16,
    base: u64,
    extents: Vec<Extent>,
}

#[derive(Debug, Clone)]
struct Iloc {
    version: u8,
    offset_size: usize,
    length_size: usize,
    base_size: usize,
    index_size: usize,
    items: Vec<IlocItem>,
}

impl Iloc {
    fn parse(body: &[u8]) -> Result<Self> {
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

    fn write(&self) -> Vec<u8> {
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

    /// The bytes of `item`, from the file or from `idat`.
    fn data(&self, item: u32, file: &[u8], idat: Option<&[u8]>) -> Option<Vec<u8>> {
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
struct Infe {
    id: u32,
    kind: [u8; 4],
    content_type: Vec<u8>,
}

fn parse_infe(body: &[u8]) -> Result<Infe> {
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
fn infe_boxes(bytes: &[u8], iinf: &Box_) -> Result<Vec<Box_>> {
    let Some(&version) = bytes.get(iinf.body.start) else {
        return malformed("an empty iinf");
    };
    let skip = 4 + if version == 0 { 2 } else { 4 };
    boxes(bytes, iinf.body.start + skip..iinf.body.end)
}

#[derive(Debug, Clone)]
struct Ipma {
    version: u8,
    flags: u32,
    /// Each item's properties: 1-based indices into `ipco`, and whether each
    /// is essential.
    entries: Vec<(u32, Vec<(bool, u16)>)>,
}

impl Ipma {
    fn parse(body: &[u8]) -> Result<Self> {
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
        Ok(Self {
            version,
            flags,
            entries,
        })
    }

    fn write(&self) -> Vec<u8> {
        let wide = self
            .entries
            .iter()
            .flat_map(|(_, a)| a.iter())
            .any(|&(_, index)| index > 0x7F);
        let flags = if wide { self.flags | 1 } else { self.flags };
        let mut body = Vec::new();
        put_uint(&mut body, self.entries.len() as u64, 4);
        for (id, associations) in &self.entries {
            put_uint(
                &mut body,
                u64::from(*id),
                if self.version < 1 { 2 } else { 4 },
            );
            body.push(associations.len() as u8);
            for &(essential, index) in associations {
                if flags & 1 == 1 {
                    put_uint(
                        &mut body,
                        u64::from(index | (u16::from(essential) << 15)),
                        2,
                    );
                } else {
                    body.push((index as u8) | (u8::from(essential) << 7));
                }
            }
        }
        full_box(b"ipma", self.version, flags, &body)
    }
}

/// The parts of a HEIF `meta` box this reads and rewrites.
struct Meta {
    meta: Box_,
    children: Vec<Box_>,
    primary: u32,
    iloc: Iloc,
}

fn parse_meta(bytes: &[u8]) -> Result<Meta> {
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
        meta,
        children,
        primary,
        iloc,
    })
}

fn heif(bytes: &[u8]) -> Result<Embedded> {
    let meta = parse_meta(bytes)?;
    let idat = find(&meta.children, b"idat").map(|b| &bytes[b.body.clone()]);
    let mut out = Embedded::default();
    if let Some(iinf) = find(&meta.children, b"iinf") {
        for infe in infe_boxes(bytes, iinf)? {
            let Ok(infe) = parse_infe(&bytes[infe.body.clone()]) else {
                continue;
            };
            let data = || meta.iloc.data(infe.id, bytes, idat);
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

fn attach(avif: &[u8], embedded: &Embedded) -> Result<Vec<u8>> {
    let meta = parse_meta(avif)?;
    let Some(iinf) = find(&meta.children, b"iinf") else {
        return malformed("no iinf");
    };
    let mut next_id = meta.iloc.items.iter().map(|i| i.id).max().unwrap_or(0) + 1;

    // New items and their payloads, laid out in an mdat after everything.
    let mut new_items: Vec<([u8; 4], &[u8], Vec<u8>)> = Vec::new();
    if let Some(exif) = &embedded.exif {
        let mut payload = vec![0u8; 4];
        payload.extend_from_slice(exif);
        new_items.push((*b"Exif", b"", payload));
    }
    if let Some(xmp) = &embedded.xmp {
        new_items.push((*b"mime", b"application/rdf+xml", xmp.clone()));
    }
    let ids: Vec<u32> = new_items
        .iter()
        .map(|_| {
            next_id += 1;
            next_id - 1
        })
        .collect();

    // iinf: the existing entries and the new ones.
    let mut infes = Vec::new();
    for infe in infe_boxes(avif, iinf)? {
        infes.extend_from_slice(&avif[infe.whole.clone()]);
    }
    for ((kind, content_type, _), id) in new_items.iter().zip(&ids) {
        let wide = *id > u32::from(u16::MAX);
        let mut body = Vec::new();
        put_uint(&mut body, u64::from(*id), if wide { 4 } else { 2 });
        body.extend_from_slice(&[0, 0]);
        body.extend_from_slice(kind);
        body.push(0);
        if kind == b"mime" {
            body.extend_from_slice(content_type);
            body.push(0);
        }
        infes.extend(full_box(b"infe", if wide { 3 } else { 2 }, 0, &body));
    }
    let entry_count = infe_boxes(avif, iinf)?.len() + new_items.len();
    let mut iinf_body = Vec::new();
    let iinf_version = u8::from(entry_count > usize::from(u16::MAX));
    put_uint(
        &mut iinf_body,
        entry_count as u64,
        if iinf_version == 0 { 2 } else { 4 },
    );
    iinf_body.extend(infes);
    let new_iinf = full_box(b"iinf", iinf_version, 0, &iinf_body);

    // iref: each new item describes the primary one.
    let wide_refs = ids
        .iter()
        .chain([&meta.primary])
        .any(|&id| id > u32::from(u16::MAX));
    let (iref_version, mut refs) = match find(&meta.children, b"iref") {
        Some(iref) => (
            avif[iref.body.start],
            avif[iref.body.start + 4..iref.body.end].to_vec(),
        ),
        None => (u8::from(wide_refs), Vec::new()),
    };
    if iref_version == 0 && wide_refs {
        return malformed("item ids too large for the existing iref");
    }
    let id_size = if iref_version == 0 { 2 } else { 4 };
    for id in &ids {
        let mut body = Vec::new();
        put_uint(&mut body, u64::from(*id), id_size);
        put_uint(&mut body, 1, 2);
        put_uint(&mut body, u64::from(meta.primary), id_size);
        refs.extend(new_box(b"cdsc", &body));
    }
    let new_iref = full_box(b"iref", iref_version, 0, &refs);

    // iprp: the profile as the primary image's colour property.
    let new_iprp = match (find(&meta.children, b"iprp"), &embedded.icc) {
        (Some(iprp), Some(icc)) => {
            let parts = boxes(avif, iprp.body.clone())?;
            let (Some(ipco), Some(ipma)) = (find(&parts, b"ipco"), find(&parts, b"ipma")) else {
                return malformed("no ipco or ipma");
            };
            let listed = boxes(avif, ipco.body.clone())?;
            let has_profile = listed.iter().any(|p| {
                &p.kind == b"colr"
                    && matches!(
                        avif.get(p.body.start..p.body.start + 4),
                        Some(b"prof" | b"rICC")
                    )
            });
            let mut properties = avif[ipco.body.clone()].to_vec();
            let mut ipma = Ipma::parse(&avif[ipma.body.clone()])?;
            // A profile the encoder wrote stays; nclx goes beside ours.
            if !has_profile {
                let mut colr = b"prof".to_vec();
                colr.extend_from_slice(icc);
                properties.extend(new_box(b"colr", &colr));
                let index = u16::try_from(listed.len() + 1)
                    .map_err(|_| HeifError::Malformed("too many properties"))?;
                match ipma.entries.iter_mut().find(|(id, _)| *id == meta.primary) {
                    Some((_, associations)) => associations.push((false, index)),
                    None => return malformed("the primary item has no properties"),
                }
            }
            let mut body = new_box(b"ipco", &properties);
            body.extend(ipma.write());
            for other in parts
                .iter()
                .filter(|p| &p.kind != b"ipco" && &p.kind != b"ipma")
            {
                body.extend_from_slice(&avif[other.whole.clone()]);
            }
            Some(new_box(b"iprp", &body))
        }
        (Some(iprp), None) => Some(avif[iprp.whole.clone()].to_vec()),
        (None, _) => return malformed("no iprp"),
    };

    // Build `meta` with the iloc it will have, measure it, and shift every
    // file offset past the old `meta` by how much it grew.
    let build = |iloc: &Iloc| -> Vec<u8> {
        let mut body = avif[meta.meta.body.start..meta.meta.body.start + 4].to_vec();
        for child in &meta.children {
            match &child.kind {
                b"iloc" => body.extend(iloc.write()),
                b"iinf" => body.extend_from_slice(&new_iinf),
                b"iprp" => body.extend_from_slice(new_iprp.as_deref().unwrap_or_default()),
                b"iref" => {}
                _ => body.extend_from_slice(&avif[child.whole.clone()]),
            }
        }
        if !ids.is_empty() {
            body.extend_from_slice(&new_iref);
        } else if let Some(iref) = find(&meta.children, b"iref") {
            body.extend_from_slice(&avif[iref.whole.clone()]);
        }
        new_box(b"meta", &body)
    };
    let mut iloc = meta.iloc.clone();
    iloc.offset_size = iloc.offset_size.max(4);
    iloc.length_size = iloc.length_size.max(4);
    for (id, (_, _, payload)) in ids.iter().zip(&new_items) {
        iloc.items.push(IlocItem {
            id: *id,
            method: 0,
            data_ref: 0,
            base: 0,
            extents: vec![Extent {
                index: 0,
                offset: 0,
                length: payload.len() as u64,
            }],
        });
    }
    let grown = build(&iloc).len() as i64 - meta.meta.whole.len() as i64;
    let after_meta = meta.meta.whole.end as u64;
    let shift = |offset: u64| -> u64 {
        if offset >= after_meta {
            (offset as i64 + grown) as u64
        } else {
            offset
        }
    };
    let existing = meta.iloc.items.len();
    for item in iloc.items.iter_mut().take(existing) {
        if item.method != 0 {
            continue;
        }
        if iloc.base_size > 0 && item.base > 0 {
            item.base = shift(item.base);
        } else {
            for extent in &mut item.extents {
                extent.offset = shift(extent.offset);
            }
        }
    }
    let mut out_len = (avif.len() as i64 + grown) as u64 + 8;
    for (item, (_, _, payload)) in iloc.items.iter_mut().skip(existing).zip(&new_items) {
        item.extents[0].offset = out_len;
        out_len += payload.len() as u64;
    }
    if iloc.offset_size == 4 && out_len > u64::from(u32::MAX) {
        return malformed("too large for 32-bit offsets");
    }
    let new_meta = build(&iloc);
    let mut out = Vec::with_capacity(out_len as usize);
    out.extend_from_slice(&avif[..meta.meta.whole.start]);
    out.extend(new_meta);
    out.extend_from_slice(&avif[meta.meta.whole.end..]);
    if !new_items.is_empty() {
        let data: Vec<u8> = new_items
            .iter()
            .flat_map(|(_, _, p)| p.iter().copied())
            .collect();
        out.extend(new_box(b"mdat", &data));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A HEIF shaped as ffmpeg writes an AVIF: `ftyp`, `meta` with one
    /// `av01` item and its properties, then `mdat` holding the item.
    fn ffmpeg_avif(payload: &[u8]) -> Vec<u8> {
        let ftyp = new_box(b"ftyp", b"avif\0\0\0\0avifmif1miaf");
        let hdlr = full_box(b"hdlr", 0, 0, b"\0\0\0\0pict\0\0\0\0\0\0\0\0\0\0\0\0\0");
        let pitm = full_box(b"pitm", 0, 0, &1u16.to_be_bytes());
        let infe = full_box(b"infe", 2, 0, b"\0\x01\0\0av01Color\0");
        let mut iinf_body = 1u16.to_be_bytes().to_vec();
        iinf_body.extend(infe);
        let iinf = full_box(b"iinf", 0, 0, &iinf_body);
        let mut ipco = new_box(b"ispe", b"\0\0\0\0\0\0\0\x10\0\0\0\x08");
        ipco.extend(new_box(b"colr", b"nclx\0\x01\0\x0D\0\x01\x80"));
        let ipma = full_box(b"ipma", 0, 0, b"\0\0\0\x01\0\x01\x02\x01\x82");
        let mut iprp_body = new_box(b"ipco", &ipco);
        iprp_body.extend(ipma);
        let iprp = new_box(b"iprp", &iprp_body);
        let iloc_for = |offset: u32| {
            let mut body = vec![0x44, 0x00];
            body.extend_from_slice(&1u16.to_be_bytes());
            body.extend_from_slice(&1u16.to_be_bytes());
            body.extend_from_slice(&0u16.to_be_bytes());
            body.extend_from_slice(&1u16.to_be_bytes());
            body.extend_from_slice(&offset.to_be_bytes());
            body.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_be_bytes());
            full_box(b"iloc", 0, 0, &body)
        };
        let meta_for = |offset| {
            let mut body = vec![0u8; 4];
            for part in [&hdlr, &pitm, &iloc_for(offset), &iinf, &iprp] {
                body.extend_from_slice(part);
            }
            new_box(b"meta", &body)
        };
        let meta_len = meta_for(0).len();
        let offset = u32::try_from(ftyp.len() + meta_len + 8).unwrap();
        let mut file = ftyp;
        file.extend(meta_for(offset));
        file.extend(new_box(b"mdat", payload));
        file
    }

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
    fn carries_exif_xmp_and_a_profile_into_an_avif() {
        let picture = b"the coded picture".to_vec();
        let avif = ffmpeg_avif(&picture);
        let mut embedded = Embedded {
            exif: Some(tiff_with_orientation(6)),
            xmp: Some(b"<x:xmpmeta>packet</x:xmpmeta>".to_vec()),
            icc: Some(b"an icc profile".to_vec()),
        };
        embedded.set_upright();
        let out = embedded.attach(&avif).expect("attached");

        // The picture is still where its iloc says.
        assert_eq!(Embedded::primary_size(&out), Some((16, 8)));
        let meta = parse_meta(&out).expect("meta");
        assert_eq!(meta.iloc.data(1, &out, None), Some(picture));
        // And everything added reads back.
        let read = Embedded::read(&out);
        assert_eq!(read, embedded);
        assert_eq!(
            read.exif.as_deref(),
            Some(tiff_with_orientation(1).as_slice())
        );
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
