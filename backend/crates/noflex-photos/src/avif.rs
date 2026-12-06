// SPDX-License-Identifier: AGPL-3.0-only

//! Writing an AVIF around AV1 an encoder streamed out.
//!
//! An encoder writing to a pipe can't go back to fill in a container's
//! offsets, so it writes bare OBUs ([`Av1Image::from_obus`]) and the HEIF
//! around them is written here, laid out as libavif lays one out: `ftyp`,
//! `meta`, then one `mdat` holding the metadata items, the gain map and
//! the picture, in that order. The photo's EXIF and XMP are items
//! describing the primary image, and its ICC profile a `colr` beside the
//! `nclx` one.
//!
//! A gain map ([`GainMapItem`]) is a hidden AV1 item that a `tmap` derived
//! item combines with the primary one, as ISO/IEC 23008-12:2024 Amd 1 and
//! AVIF 1.2 lay out: `dimg` from the `tmap` to the primary and the map, in
//! that order; an `altr` group preferring the `tmap` to the primary; and
//! the `tmap` brand. Readers that don't know it show the primary image.

use crate::{
    Embedded,
    gainmap::GainMapMetadata,
    heif::{full_box, new_box, put_uint},
};

/// Why OBUs couldn't be made an AVIF.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AvifError {
    #[error("not an AV1 still: {0}")]
    Malformed(&'static str),
    #[error("too large for an AVIF's 32-bit offsets")]
    TooLarge,
}

type Result<T> = std::result::Result<T, AvifError>;

/// What an `av1C` property says of a sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Av1Config {
    profile: u8,
    level: u8,
    tier: u8,
    high_bitdepth: bool,
    twelve_bit: bool,
    monochrome: bool,
    subsampling_x: bool,
    subsampling_y: bool,
    chroma_sample_position: u8,
}

impl Av1Config {
    fn depth(&self) -> u8 {
        match (self.high_bitdepth, self.twelve_bit) {
            (false, _) => 8,
            (true, false) => 10,
            (true, true) => 12,
        }
    }

    fn property(&self) -> Vec<u8> {
        new_box(
            b"av1C",
            &[
                0x81,
                (self.profile << 5) | (self.level & 0x1F),
                (self.tier << 7)
                    | (u8::from(self.high_bitdepth) << 6)
                    | (u8::from(self.twelve_bit) << 5)
                    | (u8::from(self.monochrome) << 4)
                    | (u8::from(self.subsampling_x) << 3)
                    | (u8::from(self.subsampling_y) << 2)
                    | (self.chroma_sample_position & 3),
                0,
            ],
        )
    }
}

/// One AV1 still: the OBUs of its one temporal unit, and what its sequence
/// header says of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Av1Image {
    obus: Vec<u8>,
    config: Av1Config,
    pub width: u32,
    pub height: u32,
}

impl Av1Image {
    /// The first temporal unit of an OBU stream, as ffmpeg's `obu` muxer
    /// writes it: temporal delimiters and padding are left out, as AVIF's
    /// items carry neither.
    ///
    /// # Errors
    /// [`AvifError::Malformed`] when an OBU runs past the stream or lacks
    /// its size, or there's no sequence header or frame.
    pub fn from_obus(stream: &[u8]) -> Result<Self> {
        const SEQUENCE_HEADER: u8 = 1;
        const TEMPORAL_DELIMITER: u8 = 2;
        const PADDING: u8 = 15;
        let mut obus = Vec::with_capacity(stream.len());
        let mut sequence = None;
        let mut frames = 0;
        let mut at = 0;
        while at < stream.len() {
            let header = stream[at];
            let kind = (header >> 3) & 0x0F;
            let extension = usize::from(header & 0x04 != 0);
            if header & 0x02 == 0 {
                return Err(AvifError::Malformed("an OBU without its size"));
            }
            let (size, leb_len) = leb128(stream.get(at + 1 + extension..).unwrap_or_default())
                .ok_or(AvifError::Malformed("an OBU's size is cut off"))?;
            let payload = at + 1 + extension + leb_len;
            let end = usize::try_from(size)
                .ok()
                .and_then(|size| payload.checked_add(size))
                .filter(|&end| end <= stream.len())
                .ok_or(AvifError::Malformed("an OBU runs past the stream"))?;
            match kind {
                // A second temporal unit is another frame, which a still
                // doesn't have.
                TEMPORAL_DELIMITER if frames > 0 => break,
                TEMPORAL_DELIMITER | PADDING => {}
                _ => {
                    if kind == SEQUENCE_HEADER && sequence.is_none() {
                        sequence = Some(parse_sequence_header(&stream[payload..end])?);
                    }
                    frames += usize::from(matches!(kind, 3 | 6));
                    obus.extend_from_slice(&stream[at..end]);
                }
            }
            at = end;
        }
        let (config, width, height) = sequence.ok_or(AvifError::Malformed("no sequence header"))?;
        if frames == 0 {
            return Err(AvifError::Malformed("no frame"));
        }
        Ok(Self {
            obus,
            config,
            width,
            height,
        })
    }

    /// The coded bytes.
    pub fn len(&self) -> usize {
        self.obus.len()
    }

    pub fn is_empty(&self) -> bool {
        self.obus.is_empty()
    }

    pub fn depth(&self) -> u8 {
        self.config.depth()
    }
}

fn leb128(bytes: &[u8]) -> Option<(u64, usize)> {
    let mut value = 0u64;
    for (i, &byte) in bytes.iter().take(8).enumerate() {
        value |= u64::from(byte & 0x7F) << (7 * i);
        if byte & 0x80 == 0 {
            return Some((value, i + 1));
        }
    }
    None
}

struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn read(&mut self, n: u32) -> Result<u32> {
        let mut value = 0u32;
        for _ in 0..n {
            let byte = self
                .bytes
                .get(self.at / 8)
                .ok_or(AvifError::Malformed("a sequence header ends early"))?;
            value = (value << 1) | u32::from((byte >> (7 - self.at % 8)) & 1);
            self.at += 1;
        }
        Ok(value)
    }

    fn flag(&mut self) -> Result<bool> {
        Ok(self.read(1)? == 1)
    }

    fn uvlc(&mut self) -> Result<()> {
        let mut zeros = 0;
        while !self.flag()? {
            zeros += 1;
            if zeros >= 32 {
                return Err(AvifError::Malformed("a bad uvlc"));
            }
        }
        self.read(zeros)?;
        Ok(())
    }
}

/// What `av1C` needs from a sequence header, and its largest frame, which
/// is a still's size (AV1 5.5).
fn parse_sequence_header(payload: &[u8]) -> Result<(Av1Config, u32, u32)> {
    let mut b = Bits {
        bytes: payload,
        at: 0,
    };
    let profile = b.read(3)? as u8;
    let _still_picture = b.flag()?;
    let reduced = b.flag()?;
    let (level, tier);
    if reduced {
        level = b.read(5)? as u8;
        tier = 0;
    } else {
        let mut buffer_delay_length = 0;
        let timing_info = b.flag()?;
        let mut decoder_model_info = false;
        if timing_info {
            b.read(32)?;
            b.read(32)?;
            if b.flag()? {
                b.uvlc()?;
            }
            decoder_model_info = b.flag()?;
            if decoder_model_info {
                buffer_delay_length = b.read(5)? + 1;
                b.read(32)?;
                b.read(5)?;
                b.read(5)?;
            }
        }
        let initial_display_delay = b.flag()?;
        let operating_points = b.read(5)? + 1;
        let (mut first_level, mut first_tier) = (0, 0);
        for i in 0..operating_points {
            b.read(12)?;
            let level = b.read(5)? as u8;
            let tier = if level > 7 { b.read(1)? as u8 } else { 0 };
            if i == 0 {
                (first_level, first_tier) = (level, tier);
            }
            if decoder_model_info && b.flag()? {
                b.read(buffer_delay_length)?;
                b.read(buffer_delay_length)?;
                b.read(1)?;
            }
            if initial_display_delay && b.flag()? {
                b.read(4)?;
            }
        }
        (level, tier) = (first_level, first_tier);
    }
    let width_bits = b.read(4)? + 1;
    let height_bits = b.read(4)? + 1;
    let width = b.read(width_bits)? + 1;
    let height = b.read(height_bits)? + 1;
    if !reduced && b.flag()? {
        b.read(4)?;
        b.read(3)?;
    }
    b.read(3)?; // 128x128 superblocks, filter intra, intra edge filter
    if !reduced {
        b.read(4)?; // interintra, masked compound, warped motion, dual filter
        let order_hint = b.flag()?;
        if order_hint {
            b.read(2)?;
        }
        let force_screen_content = if b.flag()? { 2 } else { b.read(1)? };
        if force_screen_content > 0 && !b.flag()? {
            b.read(1)?;
        }
        if order_hint {
            b.read(3)?;
        }
    }
    b.read(3)?; // superres, cdef, restoration
    let high_bitdepth = b.flag()?;
    let twelve_bit = profile == 2 && high_bitdepth && b.flag()?;
    let monochrome = profile != 1 && b.flag()?;
    let (mut primaries, mut transfer, mut matrix) = (2, 2, 2);
    if b.flag()? {
        primaries = b.read(8)?;
        transfer = b.read(8)?;
        matrix = b.read(8)?;
    }
    let (subsampling_x, subsampling_y, chroma_sample_position);
    if monochrome {
        (subsampling_x, subsampling_y, chroma_sample_position) = (true, true, 0);
    } else if primaries == 1 && transfer == 13 && matrix == 0 {
        (subsampling_x, subsampling_y, chroma_sample_position) = (false, false, 0);
    } else {
        b.read(1)?; // colour range
        (subsampling_x, subsampling_y) = match profile {
            0 => (true, true),
            1 => (false, false),
            _ if twelve_bit => {
                let x = b.flag()?;
                (x, x && b.flag()?)
            }
            _ => (true, false),
        };
        chroma_sample_position = if subsampling_x && subsampling_y {
            b.read(2)? as u8
        } else {
            0
        };
    }
    Ok((
        Av1Config {
            profile,
            level,
            tier,
            high_bitdepth,
            twelve_bit,
            monochrome,
            subsampling_x,
            subsampling_y,
            chroma_sample_position,
        },
        width,
        height,
    ))
}

/// A picture's colour as `nclx` codes it (ITU-T H.273).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nclx {
    pub primaries: u16,
    pub transfer: u16,
    pub matrix: u16,
    pub full_range: bool,
}

impl Nclx {
    /// The colour the optimized copies are tagged with: BT.709 primaries and
    /// matrix, sRGB's transfer, full range.
    pub const SRGB: Self = Self {
        primaries: 1,
        transfer: 13,
        matrix: 1,
        full_range: true,
    };

    pub(crate) fn property(&self) -> Vec<u8> {
        let mut body = b"nclx".to_vec();
        body.extend_from_slice(&self.primaries.to_be_bytes());
        body.extend_from_slice(&self.transfer.to_be_bytes());
        body.extend_from_slice(&self.matrix.to_be_bytes());
        body.push(u8::from(self.full_range) << 7);
        new_box(b"colr", &body)
    }
}

/// A gain map to carry: its picture, and how it maps the primary image to
/// the alternate rendition.
#[derive(Debug, Clone)]
pub struct GainMapItem {
    pub image: Av1Image,
    /// The gain map's own colour; ISO 21496-1 leaves its primaries and
    /// transfer unspecified.
    pub nclx: Nclx,
    pub metadata: GainMapMetadata,
    /// What the alternate rendition is: `colr`, `clli` and `pixi`
    /// properties for the `tmap` item, as whole boxes.
    pub alternate: Vec<Vec<u8>>,
}

/// An item as it's laid out.
struct Item {
    id: u16,
    kind: [u8; 4],
    name: &'static [u8],
    content_type: Option<&'static [u8]>,
    hidden: bool,
    data: Vec<u8>,
    properties: Vec<(bool, Vec<u8>)>,
}

/// The AVIF holding `primary`, tagged `nclx`, with `embedded`'s metadata
/// and, if there's one, a gain map.
///
/// # Errors
/// [`AvifError::TooLarge`] past 4 GiB.
pub fn write(
    primary: &Av1Image,
    nclx: Nclx,
    embedded: &Embedded,
    gain_map: Option<&GainMapItem>,
) -> Result<Vec<u8>> {
    let pixi = |image: &Av1Image| {
        let channels: u8 = if image.config.monochrome { 1 } else { 3 };
        let mut body = vec![channels];
        body.extend(std::iter::repeat_n(image.depth(), usize::from(channels)));
        full_box(b"pixi", 0, 0, &body)
    };
    let ispe = |width: u32, height: u32| {
        let mut body = width.to_be_bytes().to_vec();
        body.extend_from_slice(&height.to_be_bytes());
        full_box(b"ispe", 0, 0, &body)
    };

    let mut colour = vec![
        (false, ispe(primary.width, primary.height)),
        (false, pixi(primary)),
        (true, primary.config.property()),
    ];
    if let Some(icc) = &embedded.icc {
        colour.push((false, new_box(b"colr", &[b"prof".as_slice(), icc].concat())));
    }
    colour.push((false, nclx.property()));
    let mut items = vec![Item {
        id: 1,
        kind: *b"av01",
        name: b"Color",
        content_type: None,
        hidden: false,
        data: primary.obus.clone(),
        properties: colour,
    }];
    if let Some(map) = gain_map {
        let mut tmap = vec![(false, ispe(primary.width, primary.height))];
        tmap.extend(map.alternate.iter().map(|p| (false, p.clone())));
        let mut payload = vec![0];
        payload.extend(map.metadata.write());
        items.push(Item {
            id: 2,
            kind: *b"tmap",
            name: b"GMap",
            content_type: None,
            hidden: false,
            data: payload,
            properties: tmap,
        });
        items.push(Item {
            id: 3,
            kind: *b"av01",
            name: b"GMap",
            content_type: None,
            hidden: true,
            data: map.image.obus.clone(),
            properties: vec![
                (false, ispe(map.image.width, map.image.height)),
                (false, pixi(&map.image)),
                (true, map.image.config.property()),
                (false, map.nclx.property()),
            ],
        });
    }
    let mut next_id = items.len() as u16 + 1;
    let mut describes_primary = Vec::new();
    if let Some(exif) = &embedded.exif {
        // A four-byte offset to the TIFF header leads the item.
        let mut data = vec![0u8; 4];
        data.extend_from_slice(exif);
        describes_primary.push(next_id);
        items.push(Item {
            id: next_id,
            kind: *b"Exif",
            name: b"Exif",
            content_type: None,
            hidden: false,
            data,
            properties: Vec::new(),
        });
        next_id += 1;
    }
    if let Some(xmp) = &embedded.xmp {
        describes_primary.push(next_id);
        items.push(Item {
            id: next_id,
            kind: *b"mime",
            name: b"XMP",
            content_type: Some(b"application/rdf+xml"),
            hidden: false,
            data: xmp.clone(),
            properties: Vec::new(),
        });
        next_id += 1;
    }

    let mut brands = b"avif\0\0\0\0avifmif1miaf".to_vec();
    if primary.depth() <= 10 && primary.config.subsampling_x && primary.config.subsampling_y {
        brands.extend_from_slice(b"MA1B");
    }
    if gain_map.is_some() {
        brands.extend_from_slice(b"tmap");
    }
    let ftyp = new_box(b"ftyp", &brands);

    // Metadata first, then the gain map, then the picture, as libavif packs
    // them: a reader has what describes the picture before the picture.
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by_key(|&i| match &items[i].kind {
        b"Exif" | b"mime" | b"tmap" => 0,
        _ if items[i].hidden => 1,
        _ => 2,
    });
    let mut offsets = vec![0u64; items.len()];
    let mut at = 0u64;
    for &i in &order {
        offsets[i] = at;
        at += items[i].data.len() as u64;
    }
    let mdat_len = at + 8;

    let meta_for = |base: u64| -> Vec<u8> {
        let mut body = vec![0u8; 4];
        body.extend(full_box(
            b"hdlr",
            0,
            0,
            b"\0\0\0\0pict\0\0\0\0\0\0\0\0\0\0\0\0\0",
        ));
        body.extend(full_box(b"pitm", 0, 0, &1u16.to_be_bytes()));

        let mut iloc = vec![0x44, 0x00];
        put_uint(&mut iloc, items.len() as u64, 2);
        for (item, offset) in items.iter().zip(&offsets) {
            put_uint(&mut iloc, u64::from(item.id), 2);
            put_uint(&mut iloc, 0, 2);
            put_uint(&mut iloc, 1, 2);
            put_uint(&mut iloc, base + offset, 4);
            put_uint(&mut iloc, item.data.len() as u64, 4);
        }
        body.extend(full_box(b"iloc", 0, 0, &iloc));

        let mut iinf = Vec::new();
        put_uint(&mut iinf, items.len() as u64, 2);
        for item in &items {
            let mut infe = item.id.to_be_bytes().to_vec();
            infe.extend_from_slice(&[0, 0]);
            infe.extend_from_slice(&item.kind);
            infe.extend_from_slice(item.name);
            infe.push(0);
            if let Some(content_type) = item.content_type {
                infe.extend_from_slice(content_type);
                infe.push(0);
            }
            iinf.extend(full_box(b"infe", 2, u32::from(item.hidden), &infe));
        }
        body.extend(full_box(b"iinf", 0, 0, &iinf));

        let mut iref = Vec::new();
        if gain_map.is_some() {
            iref.extend(new_box(b"dimg", &[0, 2, 0, 2, 0, 1, 0, 3]));
        }
        for id in &describes_primary {
            let mut reference = id.to_be_bytes().to_vec();
            reference.extend_from_slice(&[0, 1, 0, 1]);
            iref.extend(new_box(b"cdsc", &reference));
        }
        if !iref.is_empty() {
            body.extend(full_box(b"iref", 0, 0, &iref));
        }

        // Properties, each written once and shared by the items it fits.
        let mut properties: Vec<&Vec<u8>> = Vec::new();
        let mut ipma = Vec::new();
        let associated: Vec<&Item> = items.iter().filter(|i| !i.properties.is_empty()).collect();
        put_uint(&mut ipma, associated.len() as u64, 4);
        for item in associated {
            put_uint(&mut ipma, u64::from(item.id), 2);
            ipma.push(item.properties.len() as u8);
            for (essential, property) in &item.properties {
                let index = match properties.iter().position(|p| *p == property) {
                    Some(index) => index + 1,
                    None => {
                        properties.push(property);
                        properties.len()
                    }
                };
                ipma.push((u8::from(*essential) << 7) | index as u8);
            }
        }
        let ipco: Vec<u8> = properties.into_iter().flatten().copied().collect();
        let mut iprp = new_box(b"ipco", &ipco);
        iprp.extend(full_box(b"ipma", 0, 0, &ipma));
        body.extend(new_box(b"iprp", &iprp));

        if gain_map.is_some() {
            let mut altr = Vec::new();
            put_uint(&mut altr, u64::from(next_id), 4);
            put_uint(&mut altr, 2, 4);
            put_uint(&mut altr, 2, 4);
            put_uint(&mut altr, 1, 4);
            body.extend(new_box(b"grpl", &full_box(b"altr", 0, 0, &altr)));
        }
        new_box(b"meta", &body)
    };
    let base = (ftyp.len() + meta_for(0).len() + 8) as u64;
    if base + mdat_len > u64::from(u32::MAX) {
        return Err(AvifError::TooLarge);
    }
    let mut out = Vec::with_capacity((base + mdat_len) as usize);
    out.extend(ftyp);
    out.extend(meta_for(base));
    out.extend_from_slice(&(mdat_len as u32).to_be_bytes());
    out.extend_from_slice(b"mdat");
    for &i in &order {
        out.extend_from_slice(&items[i].data);
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::gainmap::{GainMapChannel, SignedFraction, UnsignedFraction};

    /// A temporal delimiter, then a reduced still-picture sequence header
    /// for a `width`x`height` 10-bit 4:2:0 picture, then a frame OBU whose
    /// payload is `frame`: the shape SVT-AV1 writes with `avif=1`.
    pub(crate) fn obus(width: u32, height: u32, frame: &[u8]) -> Vec<u8> {
        let mut bits: Vec<bool> = Vec::new();
        let mut put = |value: u32, n: u32| {
            for i in (0..n).rev() {
                bits.push((value >> i) & 1 == 1);
            }
        };
        put(0, 3); // profile
        put(1, 1); // still picture
        put(1, 1); // reduced still picture header
        put(8, 5); // level 4.0
        put(15, 4);
        put(15, 4);
        put(width - 1, 16);
        put(height - 1, 16);
        put(0, 3);
        put(0, 3);
        put(1, 1); // high bit depth
        put(0, 1); // not monochrome
        put(1, 1); // colour description
        put(1, 8);
        put(13, 8);
        put(1, 8);
        put(1, 1); // full range
        put(0, 2); // chroma sample position
        put(0, 1); // separate uv delta q
        put(1, 1); // trailing bit
        let mut header = vec![0u8; bits.len().div_ceil(8)];
        for (i, bit) in bits.iter().enumerate() {
            header[i / 8] |= u8::from(*bit) << (7 - i % 8);
        }
        let mut out = vec![0x12, 0x00, 0x0A, header.len() as u8];
        out.extend(header);
        out.push(0x32);
        out.push(frame.len() as u8);
        out.extend_from_slice(frame);
        out
    }

    #[test]
    fn reads_a_still_s_obus() {
        let image = Av1Image::from_obus(&obus(640, 480, b"pixels")).expect("obus");
        assert_eq!((image.width, image.height, image.depth()), (640, 480, 10));
        assert!(image.config.subsampling_x && image.config.subsampling_y);
        assert_eq!(image.config.level, 8);
        // The temporal delimiter is left out.
        assert_eq!(image.obus[0], 0x0A);
        assert!(image.obus.ends_with(b"pixels"));
        assert!(Av1Image::from_obus(&[0x12, 0x00]).is_err());
        assert!(Av1Image::from_obus(&obus(64, 64, b"x")[..6]).is_err());
    }

    #[test]
    fn writes_metadata_a_reader_finds() {
        let image = Av1Image::from_obus(&obus(16, 8, b"the coded picture")).expect("obus");
        let embedded = Embedded {
            exif: Some(b"MM\0\x2A\0\0\0\x08\0\0\0\0\0\0".to_vec()),
            xmp: Some(b"<x:xmpmeta>packet</x:xmpmeta>".to_vec()),
            icc: Some(b"an icc profile".to_vec()),
        };
        let avif = write(&image, Nclx::SRGB, &embedded, None).expect("avif");
        assert_eq!(Embedded::primary_size(&avif), Some((16, 8)));
        assert_eq!(Embedded::read(&avif), embedded);
        let meta = crate::heif::parse_meta(&avif).expect("meta");
        assert_eq!(meta.iloc.data(1, &avif, None), Some(image.obus.clone()));
    }

    #[test]
    fn lays_out_a_gain_map_as_libavif_does() {
        let image = Av1Image::from_obus(&obus(64, 48, b"base")).expect("obus");
        let map = Av1Image::from_obus(&obus(16, 12, b"map")).expect("obus");
        let one = |n| SignedFraction { n, d: 1 };
        let metadata = GainMapMetadata {
            use_base_colour_space: true,
            base_hdr_headroom: UnsignedFraction { n: 0, d: 1 },
            alternate_hdr_headroom: UnsignedFraction { n: 2, d: 1 },
            channels: vec![GainMapChannel {
                min: one(0),
                max: one(2),
                gamma: UnsignedFraction { n: 1, d: 1 },
                base_offset: SignedFraction { n: 1, d: 64 },
                alternate_offset: SignedFraction { n: 1, d: 64 },
            }],
        };
        let item = GainMapItem {
            image: map.clone(),
            nclx: Nclx {
                primaries: 2,
                transfer: 2,
                matrix: 6,
                full_range: true,
            },
            metadata: metadata.clone(),
            alternate: vec![
                Nclx {
                    primaries: 1,
                    transfer: 16,
                    matrix: 1,
                    full_range: true,
                }
                .property(),
            ],
        };
        let avif = write(&image, Nclx::SRGB, &Embedded::default(), Some(&item)).expect("avif");
        assert!(
            avif[16..40].windows(4).any(|w| w == b"tmap"),
            "the tmap brand"
        );
        let meta = crate::heif::parse_meta(&avif).expect("meta");
        assert_eq!(meta.primary, 1);
        assert_eq!(meta.iloc.data(3, &avif, None), Some(map.obus.clone()));
        let tmap = meta.iloc.data(2, &avif, None).expect("tmap");
        assert_eq!(tmap[0], 0, "version");
        assert_eq!(GainMapMetadata::parse(&tmap[1..]), Some(metadata));
        let found = crate::gainmap::find(&mut avif.as_slice()).expect("found");
        assert_eq!(found.alternate, item.alternate);
    }
}
