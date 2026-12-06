// SPDX-License-Identifier: AGPL-3.0-only

//! HDR gain maps: finding a photo's, and its ISO 21496-1 metadata.
//!
//! [`find`] reads, without holding the file whole:
//!
//! - **Ultra HDR JPEGs** (Pixel, Samsung, libultrahdr): the gain map is a
//!   second JPEG, found through the primary's MPF index or its XMP
//!   container directory. Its metadata is the ISO 21496-1 APP2 segment
//!   where there is one, else Adobe's `hdrgm` XMP, converted as libavif
//!   converts it.
//! - **HEIF with a `tmap` item** (iOS 18 on, AVIF from libavif): the map is
//!   the item the `tmap` derives from after the primary one, and the
//!   `tmap`'s payload is the metadata already.
//! - **Apple's earlier HEIC and JPEG gain maps** (iOS 14 to 17): an
//!   auxiliary image `urn:com:apple:photo:2020:aux:hdrgainmap`, applied as
//!   `hdr = sdr * (1 + (headroom - 1) * map)` with the map linear after
//!   Rec. 709's transfer is undone, and the headroom from the maker note
//!   ([`Encoding::Apple`]). That is ISO 21496-1 with no offsets and a gain
//!   of 0 to log2(headroom) stops once each of the map's values is
//!   converted, which [`Encoding::Apple`]'s `to_iso` does.
//!
//! The map is returned as a picture to decode, a JPEG or a HEIF holding
//! only the map, with how the primary image is turned, which the map has
//! to be turned to match.

use crate::{
    heif::{
        self, Cursor, Iloc, Ipma, boxes, find as find_box, full_box, infe_boxes, new_box,
        parse_infe, parse_meta, put_uint,
    },
    source::Source,
    xmp::{self, Xmp},
};

/// The most of a gain map's picture that's read: Ultra HDR's are a quarter
/// of the photo a side, a few hundred kilobytes.
pub const MAX_GAIN_MAP_BYTES: u64 = 32 << 20;
const ISO_NAMESPACE: &[u8] = b"urn:iso:std:iso:ts:21496:-1\0";
const APPLE_AUXILIARY: &[u8] = b"urn:com:apple:photo:2020:aux:hdrgainmap";
const APPLE_XMP: &str = "http://ns.apple.com/HDRGainMap/1.0/";
/// How much of a gain map JPEG's head is read for its metadata segments.
const JPEG_HEAD: usize = 256 << 10;

/// A ratio, as ISO 21496-1 writes an unsigned number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnsignedFraction {
    pub n: u32,
    pub d: u32,
}

/// A ratio, as ISO 21496-1 writes a signed number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignedFraction {
    pub n: i32,
    pub d: u32,
}

/// The denominator closest to a million that keeps `value`'s numerator in
/// 31 bits.
fn denominator(value: f64) -> Option<u32> {
    let mut d = 1_000_000u32;
    while d > 1 && (value * f64::from(d)).abs() >= f64::from(i32::MAX) {
        d /= 10;
    }
    ((value * f64::from(d)).abs() < f64::from(i32::MAX)).then_some(d)
}

impl SignedFraction {
    fn from_f64(value: f64) -> Option<Self> {
        let d = denominator(value).filter(|_| value.is_finite())?;
        Some(Self {
            n: (value * f64::from(d)).round() as i32,
            d,
        })
    }

    pub fn to_f64(self) -> f64 {
        f64::from(self.n) / f64::from(self.d)
    }
}

impl UnsignedFraction {
    fn from_f64(value: f64) -> Option<Self> {
        let d = denominator(value).filter(|_| value.is_finite() && value >= 0.0)?;
        Some(Self {
            n: (value * f64::from(d)).round() as u32,
            d,
        })
    }

    pub fn to_f64(self) -> f64 {
        f64::from(self.n) / f64::from(self.d)
    }
}

/// One channel's mapping: the log2 gains the map's 0 and 1 stand for, the
/// map's gamma, and the offsets added to each rendition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GainMapChannel {
    pub min: SignedFraction,
    pub max: SignedFraction,
    pub gamma: UnsignedFraction,
    pub base_offset: SignedFraction,
    pub alternate_offset: SignedFraction,
}

/// ISO 21496-1's gain map metadata (`GainMapMetadata`, from
/// `minimum_version` on).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GainMapMetadata {
    pub use_base_colour_space: bool,
    /// log2 of the headroom each rendition is meant for.
    pub base_hdr_headroom: UnsignedFraction,
    pub alternate_hdr_headroom: UnsignedFraction,
    /// One channel for all three, or red, green and blue.
    pub channels: Vec<GainMapChannel>,
}

impl GainMapMetadata {
    /// Parse `bytes` as ISO 21496-1 writes the metadata: libavif's layout,
    /// and the published standard's common denominator. A map applied
    /// backwards (an HDR base) isn't read: copies are SDR.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let mut c = Cursor::new(bytes);
        let minimum_version = c.u16().ok()?;
        let writer_version = c.u16().ok()?;
        if minimum_version != 0 || writer_version < minimum_version {
            return None;
        }
        let flags = c.u8().ok()?;
        if flags & 0x04 != 0 {
            return None;
        }
        let common = (flags & 0x08 != 0).then(|| c.u32()).transpose().ok()?;
        let mut unsigned = || -> Option<UnsignedFraction> {
            let n = c.u32().ok()?;
            let d = match common {
                Some(d) => d,
                None => c.u32().ok()?,
            };
            (d != 0).then_some(UnsignedFraction { n, d })
        };
        let base_hdr_headroom = unsigned()?;
        let alternate_hdr_headroom = unsigned()?;
        let count = if flags & 0x80 != 0 { 3 } else { 1 };
        let mut channels = Vec::with_capacity(count);
        for _ in 0..count {
            let mut fraction = || -> Option<(u32, u32)> {
                let n = c.u32().ok()?;
                let d = match common {
                    Some(d) => d,
                    None => c.u32().ok()?,
                };
                (d != 0).then_some((n, d))
            };
            let signed = |(n, d): (u32, u32)| SignedFraction { n: n as i32, d };
            let min = signed(fraction()?);
            let max = signed(fraction()?);
            let (n, d) = fraction()?;
            let gamma = UnsignedFraction { n, d };
            let base_offset = signed(fraction()?);
            let alternate_offset = signed(fraction()?);
            if gamma.n == 0 || max.to_f64() < min.to_f64() {
                return None;
            }
            channels.push(GainMapChannel {
                min,
                max,
                gamma,
                base_offset,
                alternate_offset,
            });
        }
        Some(Self {
            use_base_colour_space: flags & 0x40 != 0,
            base_hdr_headroom,
            alternate_hdr_headroom,
            channels,
        })
    }

    /// The metadata as libavif writes it in a `tmap` item, after its
    /// version byte.
    pub fn write(&self) -> Vec<u8> {
        let mut out = vec![0, 0, 0, 0];
        out.push(
            (u8::from(self.channels.len() == 3) << 7) | (u8::from(self.use_base_colour_space) << 6),
        );
        for f in [self.base_hdr_headroom, self.alternate_hdr_headroom] {
            out.extend_from_slice(&f.n.to_be_bytes());
            out.extend_from_slice(&f.d.to_be_bytes());
        }
        for channel in &self.channels {
            let signed = |out: &mut Vec<u8>, f: SignedFraction| {
                out.extend_from_slice(&f.n.to_be_bytes());
                out.extend_from_slice(&f.d.to_be_bytes());
            };
            signed(&mut out, channel.min);
            signed(&mut out, channel.max);
            out.extend_from_slice(&channel.gamma.n.to_be_bytes());
            out.extend_from_slice(&channel.gamma.d.to_be_bytes());
            signed(&mut out, channel.base_offset);
            signed(&mut out, channel.alternate_offset);
        }
        out
    }

    /// Adobe's `hdrgm` XMP, converted as libavif's JPEG reader converts it:
    /// its values are log2 already, its defaults the specification's.
    fn from_hdrgm(xmp: &Xmp) -> Option<Self> {
        let ns = xmp::GAIN_MAP;
        xmp.get(ns, "Version")?;
        let values = |name: &str, default: f64| -> Option<[f64; 3]> {
            let all = xmp.get_all(ns, name);
            let parsed: Vec<f64> = all
                .iter()
                .map(|v| v.trim().parse().ok())
                .collect::<Option<_>>()?;
            Some(match parsed.as_slice() {
                [] => [default; 3],
                [one] => [*one; 3],
                [r, g, b] => [*r, *g, *b],
                _ => return None,
            })
        };
        let one = |name: &str, default: f64| values(name, default).map(|v| v[0]);
        let base_headroom = one("HDRCapacityMin", 0.0)?;
        let alternate_headroom = one("HDRCapacityMax", 1.0)?;
        let base_offset = values("OffsetSDR", 1.0 / 64.0)?;
        let alternate_offset = values("OffsetHDR", 1.0 / 64.0)?;
        let min = values("GainMapMin", 0.0)?;
        let max = values("GainMapMax", 1.0)?;
        let gamma = values("Gamma", 1.0)?;
        match xmp.get(ns, "BaseRenditionIsHDR") {
            None | Some("False") => {}
            // An HDR base isn't kept: copies are SDR.
            Some(_) => return None,
        }
        if alternate_headroom <= base_headroom || base_headroom < 0.0 {
            return None;
        }
        let mut channels = Vec::with_capacity(3);
        for c in 0..3 {
            if max[c] < min[c]
                || gamma[c] <= 0.0
                || base_offset[c] < 0.0
                || alternate_offset[c] < 0.0
            {
                return None;
            }
            channels.push(GainMapChannel {
                min: SignedFraction::from_f64(min[c])?,
                max: SignedFraction::from_f64(max[c])?,
                gamma: UnsignedFraction::from_f64(gamma[c])?,
                base_offset: SignedFraction::from_f64(base_offset[c])?,
                alternate_offset: SignedFraction::from_f64(alternate_offset[c])?,
            });
        }
        if channels.iter().all(|c| *c == channels[0]) {
            channels.truncate(1);
        }
        Some(Self {
            use_base_colour_space: true,
            base_hdr_headroom: UnsignedFraction::from_f64(base_headroom)?,
            alternate_hdr_headroom: UnsignedFraction::from_f64(alternate_headroom)?,
            channels,
        })
    }

    /// The metadata an Apple gain map has once [`Encoding::Apple`]'s values
    /// are converted: gains of 0 to log2(`headroom`) stops, gamma 1, no
    /// offsets, for a display of up to `headroom`.
    fn apple(headroom: f64) -> Option<Self> {
        let stops = headroom.log2();
        (stops > 0.0).then_some(())?;
        let zero = SignedFraction { n: 0, d: 1 };
        Some(Self {
            use_base_colour_space: true,
            base_hdr_headroom: UnsignedFraction { n: 0, d: 1 },
            alternate_hdr_headroom: UnsignedFraction::from_f64(stops)?,
            channels: vec![GainMapChannel {
                min: zero,
                max: SignedFraction::from_f64(stops)?,
                gamma: UnsignedFraction { n: 1, d: 1 },
                base_offset: zero,
                alternate_offset: zero,
            }],
        })
    }
}

/// How a found map's values code the gain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Encoding {
    /// As ISO 21496-1 and its metadata say.
    Iso,
    /// Apple's: linear after Rec. 709's transfer, scaling `1 + (headroom
    /// - 1) * map`.
    Apple { headroom: f64 },
}

impl Encoding {
    /// The ISO 21496-1 value, 0 to 1, of the 8-bit `value` of a map coded
    /// this way, to go with [`FoundGainMap::metadata`].
    pub fn to_iso(self, value: u8) -> f64 {
        match self {
            Self::Iso => f64::from(value) / 255.0,
            Self::Apple { headroom } => {
                let v = f64::from(value) / 255.0;
                let linear = if v < 0.081 {
                    v / 4.5
                } else {
                    ((v + 0.099) / 1.099).powf(1.0 / 0.45)
                };
                (1.0 + (headroom - 1.0) * linear).log2() / headroom.log2()
            }
        }
    }
}

/// A gain map's picture as it's stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GainMapPicture {
    Jpeg(Vec<u8>),
    /// A HEIF whose primary item is the map, cut out of the photo's.
    Heif(Vec<u8>),
}

/// A photo's gain map.
#[derive(Debug, Clone, PartialEq)]
pub struct FoundGainMap {
    pub picture: GainMapPicture,
    pub metadata: GainMapMetadata,
    pub encoding: Encoding,
    /// What the alternate rendition is: `colr`, `clli` and `pixi` boxes
    /// for a `tmap` item.
    pub alternate: Vec<Vec<u8>>,
    /// How the primary image is turned to show, as EXIF numbers it; the
    /// map is stored as the primary is, so it's turned the same.
    pub orientation: u8,
}

/// The gain map `source` carries, read without reading the photo's own
/// picture, or `None` if it has none this can carry.
pub fn find(source: &mut dyn Source) -> Option<FoundGainMap> {
    let head = source.read_at(0, 12).ok()?;
    if head.starts_with(&[0xFF, 0xD8]) {
        jpeg(source)
    } else if head.get(4..8) == Some(b"ftyp") {
        heif_map(source)
    } else {
        None
    }
}

/// The colour of the alternate rendition of a JPEG's map, as libavif
/// takes it: the base's profile, with PQ's transfer.
fn jpeg_alternate(icc: Option<&[u8]>) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    if let Some(icc) = icc {
        out.push(new_box(b"colr", &[b"prof".as_slice(), icc].concat()));
    }
    out.push(
        crate::avif::Nclx {
            primaries: 1,
            transfer: 16,
            matrix: 1,
            full_range: true,
        }
        .property(),
    );
    out
}

fn jpeg(source: &mut dyn Source) -> Option<FoundGainMap> {
    let embedded = crate::Embedded::read_from(source);
    let (orientation, apple_headroom) = embedded
        .exif
        .as_deref()
        .map(crate::exif::orientation_and_headroom)
        .unwrap_or_default();
    let mut candidates = Vec::new();
    let segments = heif::jpeg_segments(source);
    for (marker, range) in &segments {
        if *marker != 0xE2 || range.end - range.start < 12 {
            continue;
        }
        let Ok(body) = source.read_at(range.start, (range.end - range.start) as usize) else {
            continue;
        };
        if body.starts_with(b"MPF\0") {
            candidates.extend(mpf_images(&body[4..], range.start + 4));
        }
    }
    if candidates.is_empty() {
        let packet = embedded.xmp.as_deref().map(Xmp::parse).unwrap_or_default();
        candidates.extend(directory_gain_map(&packet, source.len()));
    }
    for range in candidates {
        let length = range.end.checked_sub(range.start)?;
        if length > MAX_GAIN_MAP_BYTES {
            continue;
        }
        let head = source
            .read_at(range.start, JPEG_HEAD.min(length as usize))
            .ok()?;
        let Some((metadata, encoding)) = jpeg_gain_map_metadata(&head, apple_headroom) else {
            continue;
        };
        let picture = source.read_at(range.start, length as usize).ok()?;
        (picture.len() as u64 == length && picture.starts_with(&[0xFF, 0xD8])).then_some(())?;
        return Some(FoundGainMap {
            picture: GainMapPicture::Jpeg(picture),
            metadata,
            encoding,
            alternate: jpeg_alternate(embedded.icc.as_deref()),
            orientation: orientation.value(),
        });
    }
    None
}

/// The other pictures an MPF index lists: `tiff` is its body after `MPF\0`,
/// which starts at `at` in the file, and offsets count from there.
fn mpf_images(tiff: &[u8], at: u64) -> Vec<std::ops::Range<u64>> {
    let big = match tiff.get(..2) {
        Some(b"MM") => true,
        Some(b"II") => false,
        _ => return Vec::new(),
    };
    let u16_at = |i: usize| -> Option<u16> {
        let b: [u8; 2] = tiff.get(i..i + 2)?.try_into().ok()?;
        Some(if big {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        })
    };
    let u32_at = |i: usize| -> Option<u32> {
        let b: [u8; 4] = tiff.get(i..i + 4)?.try_into().ok()?;
        Some(if big {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        })
    };
    let mut out = Vec::new();
    let Some(ifd) = u32_at(4).map(|o| o as usize) else {
        return out;
    };
    let count = u16_at(ifd).unwrap_or(0);
    for entry in 0..usize::from(count) {
        let e = ifd + 2 + entry * 12;
        if u16_at(e) != Some(0xB002) {
            continue;
        }
        let (Some(len), Some(offset)) = (u32_at(e + 4), u32_at(e + 8)) else {
            break;
        };
        for image in 1..(len / 16) as usize {
            let i = offset as usize + image * 16;
            let (Some(size), Some(start)) = (u32_at(i + 4), u32_at(i + 8)) else {
                break;
            };
            if start > 0 {
                let start = at + u64::from(start);
                out.push(start..start + u64::from(size));
            }
        }
    }
    out
}

/// Where a Google container directory says the gain map is: parts are
/// laid out after the primary picture in the listed order.
fn directory_gain_map(xmp: &Xmp, file_len: u64) -> Option<std::ops::Range<u64>> {
    let items = xmp.directory.get(1..)?;
    let total = items.iter().map(|i| i.length).sum::<Option<u64>>()?;
    let mut start = file_len.checked_sub(total)?;
    for item in items {
        let length = item.length?;
        if item.semantic.as_deref() == Some("GainMap") {
            return Some(start..start + length);
        }
        start += length;
    }
    None
}

/// The metadata a gain map JPEG carries in its head: ISO 21496-1's APP2
/// before `hdrgm` XMP, or Apple's XMP.
fn jpeg_gain_map_metadata(
    head: &[u8],
    apple_headroom: Option<f64>,
) -> Option<(GainMapMetadata, Encoding)> {
    const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
    let mut source: &[u8] = head;
    let mut packet = None;
    let mut iso = None;
    for (marker, range) in heif::jpeg_segments(&mut source) {
        let body = &head[range.start as usize..range.end as usize];
        if marker == 0xE2 && body.starts_with(ISO_NAMESPACE) {
            iso = GainMapMetadata::parse(&body[ISO_NAMESPACE.len()..]);
        } else if marker == 0xE1 && body.starts_with(XMP) && packet.is_none() {
            packet = Some(Xmp::parse(&body[XMP.len()..]));
        }
    }
    if let Some(metadata) = iso {
        return Some((metadata, Encoding::Iso));
    }
    let packet = packet?;
    if let Some(metadata) = GainMapMetadata::from_hdrgm(&packet) {
        return Some((metadata, Encoding::Iso));
    }
    packet.get(APPLE_XMP, "HDRGainMapVersion")?;
    let headroom = packet
        .get(APPLE_XMP, "HDRGainMapHeadroom")
        .and_then(|h| h.parse::<f64>().ok())
        .or(apple_headroom)?;
    Some((
        GainMapMetadata::apple(headroom)?,
        Encoding::Apple { headroom },
    ))
}

/// A parsed `meta` and the parts of it a gain map is found through.
struct Heif<'a> {
    bytes: &'a [u8],
    meta: heif::Meta,
    items: Vec<heif::Infe>,
    /// Each reference: its type, from, and to.
    references: Vec<([u8; 4], u32, Vec<u32>)>,
    properties: Vec<heif::Box_>,
    ipma: Ipma,
}

impl<'a> Heif<'a> {
    fn parse(bytes: &'a [u8]) -> Option<Self> {
        let meta = parse_meta(bytes).ok()?;
        let iinf = find_box(&meta.children, b"iinf")?;
        let items = infe_boxes(bytes, iinf)
            .ok()?
            .iter()
            .filter_map(|infe| parse_infe(&bytes[infe.body.clone()]).ok())
            .collect();
        let mut references = Vec::new();
        if let Some(iref) = find_box(&meta.children, b"iref") {
            let wide = bytes[iref.body.start] != 0;
            for reference in boxes(bytes, iref.body.start + 4..iref.body.end).ok()? {
                let mut c = Cursor::new(&bytes[reference.body.clone()]);
                let id = |c: &mut Cursor<'_>| {
                    if wide {
                        c.u32()
                    } else {
                        c.u16().map(u32::from)
                    }
                };
                let from = id(&mut c).ok()?;
                let count = c.u16().ok()?;
                let to = (0..count)
                    .map(|_| id(&mut c).ok())
                    .collect::<Option<Vec<_>>>()?;
                references.push((reference.kind, from, to));
            }
        }
        let iprp = find_box(&meta.children, b"iprp")?;
        let parts = boxes(bytes, iprp.body.clone()).ok()?;
        let properties = boxes(bytes, find_box(&parts, b"ipco")?.body.clone()).ok()?;
        let ipma = Ipma::parse(&bytes[find_box(&parts, b"ipma")?.body.clone()]).ok()?;
        Some(Self {
            bytes,
            meta,
            items,
            references,
            properties,
            ipma,
        })
    }

    fn item(&self, id: u32) -> Option<&heif::Infe> {
        self.items.iter().find(|i| i.id == id)
    }

    /// `id`'s properties, in order, with whether each is essential.
    fn properties_of(&self, id: u32) -> Vec<(bool, &heif::Box_)> {
        self.ipma
            .entries
            .iter()
            .filter(|(item, _)| *item == id)
            .flat_map(|(_, list)| list.iter())
            .filter_map(|&(essential, index)| {
                Some((
                    essential,
                    self.properties.get(usize::from(index).checked_sub(1)?)?,
                ))
            })
            .collect()
    }

    fn property_body(&self, property: &heif::Box_) -> &'a [u8] {
        &self.bytes[property.body.clone()]
    }

    fn references(&self, kind: &[u8; 4], from: u32) -> Option<&[u32]> {
        self.references
            .iter()
            .find(|(k, f, _)| k == kind && *f == from)
            .map(|(_, _, to)| to.as_slice())
    }

    /// How the primary image is turned, as EXIF numbers it, from its `irot`
    /// and `imir` in the order they apply; `None` if it's cropped, as a
    /// map would then need cropping too.
    fn primary_orientation(&self) -> Option<u8> {
        let mut grid = Turned::new();
        for (_, property) in self.properties_of(self.meta.primary) {
            let body = self.property_body(property);
            match &property.kind {
                b"irot" => grid = grid.turned_anticlockwise(body.first()? & 3),
                b"imir" => grid = grid.mirrored(body.first()? & 1 == 0),
                b"clap" => return None,
                _ => {}
            }
        }
        grid.orientation()
    }
}

fn heif_map(source: &mut dyn Source) -> Option<FoundGainMap> {
    let buffer = heif::read_meta_box(source).ok()?;
    let heif = Heif::parse(&buffer)?;
    let orientation = heif.primary_orientation()?;
    let idat = find_box(&heif.meta.children, b"idat").map(|b| &buffer[b.body.clone()]);

    // A tone-mapped derivation of the primary image and the map.
    for tmap in heif.items.iter().filter(|i| &i.kind == b"tmap") {
        let Some(&[base, map]) = heif.references(b"dimg", tmap.id) else {
            continue;
        };
        if base != heif.meta.primary {
            continue;
        }
        let Some(payload) = heif.meta.iloc.read(tmap.id, source, idat, 1 << 16) else {
            continue;
        };
        let Some(metadata) = payload
            .split_first()
            .filter(|(version, _)| **version == 0)
            .and_then(|(_, rest)| GainMapMetadata::parse(rest))
        else {
            continue;
        };
        let alternate = heif
            .properties_of(tmap.id)
            .into_iter()
            .filter(|(_, p)| matches!(&p.kind, b"colr" | b"clli" | b"pixi"))
            .map(|(_, p)| buffer[p.whole.clone()].to_vec())
            .collect();
        let picture = standalone(&heif, map, source, idat)?;
        return Some(FoundGainMap {
            picture: GainMapPicture::Heif(picture),
            metadata,
            encoding: Encoding::Iso,
            alternate,
            orientation,
        });
    }

    // Apple's auxiliary image, describing the primary one.
    let apple = heif.items.iter().find(|item| {
        heif.references(b"auxl", item.id) == Some(&[heif.meta.primary])
            && heif.properties_of(item.id).iter().any(|(_, p)| {
                &p.kind == b"auxC"
                    && heif
                        .property_body(p)
                        .get(4..)
                        .is_some_and(|t| t.starts_with(APPLE_AUXILIARY))
            })
    })?;
    let embedded = crate::Embedded::read_from(source);
    let headroom = embedded
        .exif
        .as_deref()
        .and_then(|exif| crate::exif::orientation_and_headroom(exif).1)?;
    let picture = standalone(&heif, apple.id, source, idat)?;
    Some(FoundGainMap {
        picture: GainMapPicture::Heif(picture),
        metadata: GainMapMetadata::apple(headroom)?,
        encoding: Encoding::Apple { headroom },
        alternate: jpeg_alternate(embedded.icc.as_deref()),
        orientation,
    })
}

/// A HEIF holding `id` alone, as its primary item, with the tiles it's a
/// grid of: properties that turn or crop it are left out, as the map is
/// turned as the photo's primary image is. Capped at [`MAX_GAIN_MAP_BYTES`].
fn standalone(
    heif: &Heif<'_>,
    id: u32,
    source: &mut dyn Source,
    idat: Option<&[u8]>,
) -> Option<Vec<u8>> {
    let item = heif.item(id)?;
    let mut ids = vec![id];
    if &item.kind == b"grid" {
        ids.extend_from_slice(heif.references(b"dimg", id)?);
    }
    let coding = heif.item(*ids.last()?)?.kind;
    let brand: &[u8; 4] = match &coding {
        b"hvc1" => b"heic",
        b"av01" => b"avif",
        _ => return None,
    };
    let mut data = Vec::with_capacity(ids.len());
    let mut total = 0u64;
    for &item in &ids {
        let bytes = heif
            .meta
            .iloc
            .read(item, source, idat, MAX_GAIN_MAP_BYTES - total)?;
        total += bytes.len() as u64;
        data.push(bytes);
    }
    let narrow = |id: u32| u16::try_from(id).ok();
    let mut iinf = Vec::new();
    put_uint(&mut iinf, ids.len() as u64, 2);
    for &item in &ids {
        let mut infe = narrow(item)?.to_be_bytes().to_vec();
        infe.extend_from_slice(&[0, 0]);
        infe.extend_from_slice(&heif.item(item)?.kind);
        infe.push(0);
        iinf.extend(full_box(b"infe", 2, 0, &infe));
    }
    let mut properties: Vec<&[u8]> = Vec::new();
    let mut ipma = Vec::new();
    put_uint(&mut ipma, ids.len() as u64, 4);
    for &item in &ids {
        let kept: Vec<_> = heif
            .properties_of(item)
            .into_iter()
            .filter(|(_, p)| !matches!(&p.kind, b"irot" | b"imir" | b"clap"))
            .collect();
        put_uint(&mut ipma, u64::from(narrow(item)?), 2);
        ipma.push(u8::try_from(kept.len()).ok()?);
        for (essential, property) in kept {
            let whole = &heif.bytes[property.whole.clone()];
            let index = match properties.iter().position(|p| *p == whole) {
                Some(index) => index + 1,
                None => {
                    properties.push(whole);
                    properties.len()
                }
            };
            ipma.push((u8::from(essential) << 7) | u8::try_from(index).ok().filter(|i| *i < 0x80)?);
        }
    }
    let mut iprp = new_box(b"ipco", &properties.concat());
    iprp.extend(full_box(b"ipma", 0, 0, &ipma));
    let iref = match ids.len() {
        1 => Vec::new(),
        n => {
            let mut dimg = narrow(id)?.to_be_bytes().to_vec();
            put_uint(&mut dimg, (n - 1) as u64, 2);
            for &tile in &ids[1..] {
                dimg.extend_from_slice(&narrow(tile)?.to_be_bytes());
            }
            full_box(b"iref", 0, 0, &new_box(b"dimg", &dimg))
        }
    };
    let ftyp = new_box(
        b"ftyp",
        &[brand.as_slice(), b"\0\0\0\0mif1", brand].concat(),
    );
    let meta_for = |base: u64| -> Option<Vec<u8>> {
        let mut iloc = Iloc {
            version: 0,
            offset_size: 4,
            length_size: 4,
            base_size: 0,
            index_size: 0,
            items: Vec::new(),
        };
        let mut at = base;
        for (&item, bytes) in ids.iter().zip(&data) {
            iloc.items.push(heif::IlocItem {
                id: item,
                method: 0,
                data_ref: 0,
                base: 0,
                extents: vec![heif::Extent {
                    index: 0,
                    offset: at,
                    length: bytes.len() as u64,
                }],
            });
            at += bytes.len() as u64;
        }
        let mut body = vec![0u8; 4];
        body.extend(full_box(
            b"hdlr",
            0,
            0,
            b"\0\0\0\0pict\0\0\0\0\0\0\0\0\0\0\0\0\0",
        ));
        body.extend(full_box(b"pitm", 0, 0, &narrow(id)?.to_be_bytes()));
        body.extend(iloc.write());
        body.extend(full_box(b"iinf", 0, 0, &iinf));
        body.extend_from_slice(&iref);
        body.extend(new_box(b"iprp", &iprp));
        Some(new_box(b"meta", &body))
    };
    let base = (ftyp.len() + meta_for(0)?.len() + 8) as u64;
    let mut out = ftyp;
    out.extend(meta_for(base)?);
    out.extend_from_slice(&u32::try_from(total + 8).ok()?.to_be_bytes());
    out.extend_from_slice(b"mdat");
    for bytes in data {
        out.extend(bytes);
    }
    Some(out)
}

/// Where a 3x2 picture's corners go as it's turned, to name the result as
/// EXIF numbers orientations.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Turned(Vec<Vec<u8>>);

impl Turned {
    fn new() -> Self {
        Self(vec![vec![1, 2, 3], vec![4, 5, 6]])
    }

    fn turned_anticlockwise(self, quarters: u8) -> Self {
        (0..quarters).fold(self, |grid, _| {
            let (rows, cols) = (grid.0.len(), grid.0[0].len());
            Self(
                (0..cols)
                    .map(|c| (0..rows).map(|r| grid.0[r][cols - 1 - c]).collect())
                    .collect(),
            )
        })
    }

    /// Mirrored left to right when `left_right`, else top to bottom.
    fn mirrored(mut self, left_right: bool) -> Self {
        if left_right {
            self.0.iter_mut().for_each(|row| row.reverse());
        } else {
            self.0.reverse();
        }
        self
    }

    /// EXIF's number for what was done.
    fn orientation(&self) -> Option<u8> {
        let start = Self::new();
        // EXIF's orientations, each as the turns that show it upright.
        let all = [
            (1, start.clone()),
            (2, start.clone().mirrored(true)),
            (3, start.clone().turned_anticlockwise(2)),
            (4, start.clone().mirrored(false)),
            (5, start.clone().turned_anticlockwise(3).mirrored(true)),
            (6, start.clone().turned_anticlockwise(3)),
            (7, start.clone().turned_anticlockwise(1).mirrored(true)),
            (8, start.clone().turned_anticlockwise(1)),
        ];
        all.into_iter().find(|(_, g)| g == self).map(|(n, _)| n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_both_layouts_of_iso_metadata() {
        let metadata = GainMapMetadata {
            use_base_colour_space: true,
            base_hdr_headroom: UnsignedFraction { n: 0, d: 1 },
            alternate_hdr_headroom: UnsignedFraction { n: 3, d: 2 },
            channels: vec![GainMapChannel {
                min: SignedFraction { n: -1, d: 4 },
                max: SignedFraction { n: 3, d: 2 },
                gamma: UnsignedFraction { n: 1, d: 1 },
                base_offset: SignedFraction { n: 1, d: 64 },
                alternate_offset: SignedFraction { n: 1, d: 64 },
            }],
        };
        assert_eq!(
            GainMapMetadata::parse(&metadata.write()),
            Some(metadata.clone())
        );

        // libultrahdr's common denominator: flags 0x48, then d, then each n.
        let mut common = vec![0, 0, 0, 0, 0x48];
        for v in [64u32, 0, 96, (-16i32) as u32, 96, 64, 1, 1] {
            common.extend_from_slice(&v.to_be_bytes());
        }
        let read = GainMapMetadata::parse(&common).expect("common denominator");
        assert_eq!(read.alternate_hdr_headroom.to_f64(), 1.5);
        assert_eq!(read.channels[0].min.to_f64(), -0.25);
        assert_eq!(read.channels[0].alternate_offset.to_f64(), 1.0 / 64.0);

        let mut backwards = metadata.write();
        backwards[4] |= 0x04;
        assert_eq!(GainMapMetadata::parse(&backwards), None, "an HDR base");
    }

    #[test]
    fn converts_hdrgm_xmp() {
        let packet = br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
            <rdf:Description xmlns:hdrgm="http://ns.adobe.com/hdr-gain-map/1.0/" hdrgm:Version="1.0"
              hdrgm:GainMapMin="0" hdrgm:Gamma="1" hdrgm:OffsetSDR="0.015625" hdrgm:OffsetHDR="0.015625"
              hdrgm:HDRCapacityMin="0" hdrgm:HDRCapacityMax="2.3">
              <hdrgm:GainMapMax><rdf:Seq><rdf:li>2.3</rdf:li><rdf:li>2.1</rdf:li><rdf:li>2.0</rdf:li></rdf:Seq></hdrgm:GainMapMax>
            </rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let metadata = GainMapMetadata::from_hdrgm(&Xmp::parse(packet)).expect("hdrgm");
        assert_eq!(metadata.channels.len(), 3);
        assert_eq!(metadata.channels[1].max.to_f64(), 2.1);
        assert_eq!(metadata.alternate_hdr_headroom.to_f64(), 2.3);
        assert_eq!(metadata.channels[0].base_offset.to_f64(), 0.015625);
        let base_hdr = String::from_utf8_lossy(packet)
            .replace("hdrgm:Gamma", "hdrgm:BaseRenditionIsHDR=\"True\" hdrgm:G");
        assert_eq!(
            GainMapMetadata::from_hdrgm(&Xmp::parse(base_hdr.as_bytes())),
            None
        );
    }

    #[test]
    fn converts_apple_s_linear_gain() {
        let apple = Encoding::Apple { headroom: 4.0 };
        assert_eq!(apple.to_iso(0), 0.0);
        assert!((apple.to_iso(255) - 1.0).abs() < 1e-12);
        // Halfway in linear light is 1 + 3 / 2 = 2.5 times, log4(2.5) of
        // the way to 4.
        let half = ((0.5f64.powf(0.45) * 1.099 - 0.099) * 255.0).round() as u8;
        assert!((apple.to_iso(half) - 2.5f64.log(4.0)).abs() < 0.01);
        let metadata = GainMapMetadata::apple(4.0).expect("apple");
        assert_eq!(metadata.channels[0].max.to_f64(), 2.0);
        assert_eq!(metadata.alternate_hdr_headroom.to_f64(), 2.0);
    }

    #[test]
    fn names_heif_turns_as_exif_does() {
        assert_eq!(Turned::new().orientation(), Some(1));
        // irot turns anticlockwise; EXIF 6 is shown turned clockwise.
        assert_eq!(Turned::new().turned_anticlockwise(3).orientation(), Some(6));
        assert_eq!(Turned::new().turned_anticlockwise(1).orientation(), Some(8));
        assert_eq!(Turned::new().turned_anticlockwise(2).orientation(), Some(3));
        assert_eq!(Turned::new().mirrored(true).orientation(), Some(2));
        assert_eq!(
            Turned::new()
                .turned_anticlockwise(1)
                .mirrored(false)
                .orientation(),
            Some(5)
        );
    }

    /// A JPEG of `segments`, then a scan.
    fn jpeg_of(segments: &[(u8, Vec<u8>)]) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8];
        for (marker, body) in segments {
            out.extend_from_slice(&[0xFF, *marker]);
            out.extend_from_slice(&u16::try_from(body.len() + 2).unwrap().to_be_bytes());
            out.extend_from_slice(body);
        }
        out.extend_from_slice(&[0xFF, 0xDA, 0, 2, 0xFF, 0xD9]);
        out
    }

    #[test]
    fn finds_an_ultra_hdr_map_through_mpf() {
        let metadata = GainMapMetadata::apple(4.0).expect("metadata");
        let map = jpeg_of(&[(0xE2, [ISO_NAMESPACE, &metadata.write()].concat())]);
        // MPF: little-endian TIFF, an IFD with MPEntry, two entries.
        let mpf = |map_offset: u32| {
            let mut tiff = b"II*\0\x08\0\0\0".to_vec();
            tiff.extend_from_slice(&1u16.to_le_bytes());
            tiff.extend_from_slice(&0xB002u16.to_le_bytes());
            tiff.extend_from_slice(&7u16.to_le_bytes());
            tiff.extend_from_slice(&32u32.to_le_bytes());
            tiff.extend_from_slice(&26u32.to_le_bytes());
            tiff.extend_from_slice(&0u32.to_le_bytes());
            tiff.extend_from_slice(&[0; 16]);
            tiff.extend_from_slice(&0u32.to_le_bytes());
            tiff.extend_from_slice(&u32::try_from(map.len()).unwrap().to_le_bytes());
            tiff.extend_from_slice(&map_offset.to_le_bytes());
            tiff.extend_from_slice(&[0; 4]);
            [b"MPF\0".as_slice(), &tiff].concat()
        };
        let primary_len = jpeg_of(&[(0xE2, mpf(0))]).len();
        // The MPF's TIFF header starts after FFD8, the marker, its length
        // and `MPF\0`.
        let offset = u32::try_from(primary_len - (2 + 4 + 4)).unwrap();
        let mut photo = jpeg_of(&[(0xE2, mpf(offset))]);
        photo.extend_from_slice(&map);
        let found = find(&mut photo.as_slice()).expect("found");
        assert_eq!(found.picture, GainMapPicture::Jpeg(map));
        assert_eq!(found.metadata, metadata);
        assert_eq!(found.encoding, Encoding::Iso);
        assert_eq!(found.orientation, 1);
    }
}
