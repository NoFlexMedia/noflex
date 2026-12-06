// SPDX-License-Identifier: AGPL-3.0-only

//! TIFF structures, which EXIF is too: taking the GPS IFD out of one in
//! place, the descriptive tags out of a TIFF file, or writing the least
//! EXIF a picture needs to show upright. IPTC-IIM and Photoshop's image
//! resources, which TIFF and JPEG both carry, are cleaned here as well.

use std::{collections::HashSet, ops::Range};

use super::{Patches, StripError, StripLevel, read};
use crate::source::Source;

const ORIENTATION: u16 = 0x0112;
const EXIF_IFD: u16 = 0x8769;
const GPS_IFD: u16 = 0x8825;
const INTEROP_IFD: u16 = 0xA005;
const MAKER_NOTE: u16 = 0x927C;
const XMP: u16 = 0x02BC;
const IPTC: u16 = 0x83BB;
const PHOTOSHOP: u16 = 0x8649;
pub(super) const DNG_VERSION: u16 = 0xC612;
const SUB_IFDS: u16 = 0x014A;
const PHOTOMETRIC: u16 = 0x0106;

/// Tags a plain TIFF file loses under [`StripLevel::All`]: who and what
/// made it, when, and every block of metadata. What lays out the pixels,
/// and the colour profile, stays.
const DESCRIPTIVE: &[u16] = &[
    0x010D, // DocumentName
    0x010E, // ImageDescription
    0x010F, // Make
    0x0110, // Model
    0x011D, // PageName
    0x0131, // Software
    0x0132, // DateTime
    0x013B, // Artist
    0x013C, // HostComputer
    0x4746, // Rating
    0x4749, // RatingPercent
    0x8298, // Copyright
    EXIF_IFD, GPS_IFD, XMP, IPTC, PHOTOSHOP, MAKER_NOTE, 0x9C9B, // XPTitle
    0x9C9C, // XPComment
    0x9C9D, // XPAuthor
    0x9C9E, // XPKeywords
    0x9C9F, // XPSubject
    0xA420, // ImageUniqueID
    0xC4A5, // PrintIM
    0xEA1C, // Padding
];

/// IFDs walked in one TIFF at most, so a looped chain ends.
const MAX_IFDS: usize = 64;
/// Entries one IFD may have.
const MAX_ENTRIES: u16 = 4096;
/// The most of an XMP, IPTC or Photoshop block that's read.
const MAX_BLOCK: u64 = 16 << 20;

#[derive(Debug, Clone)]
struct Entry {
    tag: u16,
    kind: u16,
    count: u32,
    raw: [u8; 4],
}

struct Ifd {
    entries: Vec<Entry>,
    next: u32,
}

/// A TIFF structure within a [`Source`], `len` bytes from `base`.
pub(super) struct Tiff<'a> {
    src: &'a mut dyn Source,
    base: u64,
    len: u64,
    big: bool,
    first: u32,
}

impl<'a> Tiff<'a> {
    /// The TIFF at `base`, or `None` where no TIFF header is. ORF's and
    /// RW2's own magic numbers are taken too.
    pub(super) fn open(
        src: &'a mut dyn Source,
        base: u64,
        len: u64,
    ) -> Result<Option<Self>, StripError> {
        let head = src.read_at(base, 8)?;
        if head.len() < 8 || len < 8 {
            return Ok(None);
        }
        let big = match &head[..2] {
            b"MM" => true,
            b"II" => false,
            _ => return Ok(None),
        };
        let mut tiff = Self {
            src,
            base,
            len,
            big,
            first: 0,
        };
        tiff.first = tiff.u32(&head[4..8]);
        Ok(Some(tiff))
    }

    fn u16(&self, b: &[u8]) -> u16 {
        let b = [b[0], b[1]];
        if self.big {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        }
    }

    fn u32(&self, b: &[u8]) -> u32 {
        let b = [b[0], b[1], b[2], b[3]];
        if self.big {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        }
    }

    fn put16(&self, v: u16) -> [u8; 2] {
        if self.big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    }

    fn bytes(&mut self, rel: u64, n: u64) -> Result<Vec<u8>, StripError> {
        if rel.checked_add(n).is_none_or(|end| end > self.len) {
            return Err(StripError::Malformed("a TIFF value lies past its end"));
        }
        read(self.src, self.base + rel, n)
    }

    fn ifd(&mut self, rel: u64) -> Result<Ifd, StripError> {
        let count = self.bytes(rel, 2)?;
        let count = self.u16(&count);
        if count > MAX_ENTRIES {
            return Err(StripError::Malformed("an IFD with too many entries"));
        }
        let body = self.bytes(rel + 2, u64::from(count) * 12 + 4)?;
        let entries = body
            .as_chunks::<12>()
            .0
            .iter()
            .map(|e| Entry {
                tag: self.u16(&e[0..2]),
                kind: self.u16(&e[2..4]),
                count: self.u32(&e[4..8]),
                raw: [e[8], e[9], e[10], e[11]],
            })
            .collect();
        let next = self.u32(&body[body.len() - 4..]);
        Ok(Ifd { entries, next })
    }

    /// Where `entry`'s value lies when it doesn't fit in the entry itself.
    fn value_range(&self, entry: &Entry) -> Option<Range<u64>> {
        let unit: u64 = match entry.kind {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 | 11 | 13 => 4,
            5 | 10 | 12 => 8,
            _ => return None,
        };
        let size = unit.checked_mul(u64::from(entry.count))?;
        if size <= 4 {
            return None;
        }
        let at = u64::from(self.u32(&entry.raw));
        Some(at..at.checked_add(size)?)
    }

    fn offset(&self, entry: &Entry) -> u64 {
        u64::from(self.u32(&entry.raw))
    }

    /// The IFD at `rel` again, without the entries `drop` names: later
    /// entries shift down, the count and next pointer follow, and the
    /// freed entries are zeroed. Its length is unchanged.
    fn without(&self, ifd: &Ifd, drop: impl Fn(&Entry) -> bool) -> Vec<u8> {
        let kept: Vec<&Entry> = ifd.entries.iter().filter(|e| !drop(e)).collect();
        let mut out = Vec::with_capacity(2 + ifd.entries.len() * 12 + 4);
        out.extend_from_slice(&self.put16(kept.len() as u16));
        for entry in kept {
            out.extend_from_slice(&self.put16(entry.tag));
            out.extend_from_slice(&self.put16(entry.kind));
            let count = if self.big {
                entry.count.to_be_bytes()
            } else {
                entry.count.to_le_bytes()
            };
            out.extend_from_slice(&count);
            out.extend_from_slice(&entry.raw);
        }
        let next = if self.big {
            ifd.next.to_be_bytes()
        } else {
            ifd.next.to_le_bytes()
        };
        out.extend_from_slice(&next);
        out.resize(2 + ifd.entries.len() * 12 + 4, 0);
        out
    }

    fn patch(&self, patches: &mut Patches, rel: u64, bytes: Vec<u8>) {
        patches.push((self.base + rel, bytes));
    }

    fn zero(&self, patches: &mut Patches, range: Range<u64>) {
        if range.end <= self.len && range.start < range.end {
            let len = usize::try_from(range.end - range.start).unwrap_or(0);
            self.patch(patches, range.start, vec![0; len]);
        }
    }

    /// Zero the IFD at `rel`, every value it points to, and the IFDs below
    /// it (an Exif IFD's interoperability IFD).
    fn zero_ifd(&mut self, patches: &mut Patches, rel: u64, depth: u8) -> Result<(), StripError> {
        if depth > 3 || rel == 0 || rel >= self.len {
            return Ok(());
        }
        let ifd = self.ifd(rel)?;
        self.zero(patches, rel..rel + 2 + ifd.entries.len() as u64 * 12 + 4);
        for entry in &ifd.entries {
            if let Some(range) = self.value_range(entry) {
                self.zero(patches, range);
            }
            if matches!(entry.tag, EXIF_IFD | GPS_IFD | INTEROP_IFD) {
                let at = self.offset(entry);
                self.zero_ifd(patches, at, depth + 1)?;
            }
        }
        Ok(())
    }

    /// The IFD chain from the first, each once.
    fn chain(&mut self) -> Result<Vec<(u64, Ifd)>, StripError> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut at = u64::from(self.first);
        while at != 0 && out.len() < MAX_IFDS && seen.insert(at) {
            let ifd = self.ifd(at)?;
            let next = u64::from(ifd.next);
            out.push((at, ifd));
            at = next;
        }
        Ok(out)
    }

    /// Whether this TIFF is a DNG.
    pub(super) fn is_dng(&mut self) -> Result<bool, StripError> {
        let first = u64::from(self.first);
        Ok(self
            .ifd(first)?
            .entries
            .iter()
            .any(|e| e.tag == DNG_VERSION))
    }

    /// Whether it holds a sensor's data, a camera RAW, rather than a picture:
    /// a colour filter array or linear raw image in IFD0 or its SubIFDs.
    pub(super) fn holds_sensor_data(&mut self) -> Result<bool, StripError> {
        let first = u64::from(self.first);
        let ifd0 = self.ifd(first)?;
        let mut ifds = vec![ifd0.entries.clone()];
        if let Some(sub) = ifd0.entries.iter().find(|e| e.tag == SUB_IFDS) {
            let offsets: Vec<u64> = match self.value_range(sub) {
                Some(range) => self
                    .bytes(range.start, (range.end - range.start).min(64 * 4))?
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| u64::from(self.u32(b)))
                    .collect(),
                None => vec![self.offset(sub)],
            };
            for at in offsets.into_iter().take(16) {
                if let Ok(ifd) = self.ifd(at) {
                    ifds.push(ifd.entries);
                }
            }
        }
        Ok(ifds
            .iter()
            .flatten()
            .any(|e| e.tag == PHOTOMETRIC && matches!(u32::from(self.u16(&e.raw)), 32803 | 34892)))
    }

    /// Take where it was taken out of every IFD in the chain: the GPS IFD
    /// and the pointer to it, and the places XMP, IPTC and Photoshop's
    /// resources name.
    pub(super) fn strip_location(&mut self, patches: &mut Patches) -> Result<(), StripError> {
        for (at, ifd) in self.chain()? {
            if let Some(gps) = ifd.entries.iter().find(|e| e.tag == GPS_IFD) {
                let gps = self.offset(gps);
                // Zeroed first, so a GPS IFD overlapping its parent can't
                // undo the parent's rewrite.
                self.zero_ifd(patches, gps, 0)?;
                let rewritten = self.without(&ifd, |e| e.tag == GPS_IFD);
                self.patch(patches, at, rewritten);
            }
            self.clean_blocks(&ifd, patches, StripLevel::Location)?;
        }
        Ok(())
    }

    /// Clean the XMP, IPTC and Photoshop blocks `ifd` carries, in place.
    fn clean_blocks(
        &mut self,
        ifd: &Ifd,
        patches: &mut Patches,
        level: StripLevel,
    ) -> Result<(), StripError> {
        for entry in &ifd.entries {
            if !matches!(entry.tag, XMP | IPTC | PHOTOSHOP) {
                continue;
            }
            let Some(range) = self.value_range(entry) else {
                continue;
            };
            let len = range.end - range.start;
            if len > MAX_BLOCK {
                return Err(StripError::Malformed("a metadata block too large to read"));
            }
            let block = self.bytes(range.start, len)?;
            let cleaned = match entry.tag {
                XMP => super::xmp::rewrite(&block, level),
                IPTC => iim_location(&block),
                _ => irb_location(&block),
            };
            match cleaned {
                Some(cleaned) if cleaned != block => self.patch(patches, range.start, cleaned),
                Some(_) => {}
                None => self.zero(patches, range),
            }
        }
        Ok(())
    }

    /// Take the descriptive tags out of a plain TIFF file's every IFD,
    /// zeroing what they pointed to.
    pub(super) fn strip_details(&mut self, patches: &mut Patches) -> Result<(), StripError> {
        for (at, ifd) in self.chain()? {
            let mut zeroes = Patches::new();
            for entry in ifd.entries.iter().filter(|e| DESCRIPTIVE.contains(&e.tag)) {
                if let Some(range) = self.value_range(entry) {
                    self.zero(&mut zeroes, range);
                }
                if matches!(entry.tag, EXIF_IFD | GPS_IFD) {
                    let child = self.offset(entry);
                    self.zero_ifd(&mut zeroes, child, 0)?;
                }
            }
            patches.extend(zeroes);
            let rewritten = self.without(&ifd, |e| DESCRIPTIVE.contains(&e.tag));
            self.patch(patches, at, rewritten);
        }
        Ok(())
    }
}

/// Patches that take where it was taken out of the EXIF in `tiff`, as
/// offsets into it.
pub(super) fn exif_location(tiff: &[u8]) -> Result<Patches, StripError> {
    let mut source = tiff;
    let mut patches = Patches::new();
    if let Some(mut parsed) = Tiff::open(&mut source, 0, tiff.len() as u64)? {
        parsed.strip_location(&mut patches)?;
    }
    Ok(patches)
}

/// The EXIF in `tiff` with nothing of where it was taken, as long as it
/// was; a TIFF that doesn't parse says nothing at all after.
pub(super) fn exif_without_location(tiff: &[u8]) -> Vec<u8> {
    match exif_location(tiff) {
        Ok(patches) => {
            let mut out = tiff.to_vec();
            super::apply_patches(&patches, 0, &mut out);
            out
        }
        Err(_) => minimal(tiff),
    }
}

/// EXIF holding only what showing the picture needs, in `tiff`'s byte
/// order and padded with zeroes to its length: IFD0's orientation, and
/// the HDR headroom an Apple maker note gives its gain map. What doesn't
/// fit is left out, down to an empty IFD, or all zeroes.
pub(super) fn minimal(tiff: &[u8]) -> Vec<u8> {
    let parsed = Parsed::read(tiff);
    let big = parsed.as_ref().is_none_or(|p| p.big);
    let orientation = parsed.as_ref().and_then(|p| p.orientation);
    let headroom = parsed
        .as_ref()
        .map(|p| p.headroom.clone())
        .unwrap_or_default();
    for (orientation, headroom) in [
        (orientation, headroom.as_slice()),
        (orientation, &[][..]),
        (None, &[][..]),
    ] {
        let built = build(big, orientation, headroom);
        if built.len() <= tiff.len() {
            let mut out = built;
            out.resize(tiff.len(), 0);
            return out;
        }
    }
    vec![0; tiff.len()]
}

/// What [`minimal`] keeps of an EXIF.
struct Parsed {
    big: bool,
    orientation: Option<u16>,
    /// Apple maker note tags 33 and 48, each with its eight-byte value.
    headroom: Vec<(u16, [u8; 8])>,
}

impl Parsed {
    fn read(tiff: &[u8]) -> Option<Self> {
        let mut source = tiff;
        let mut parsed = Tiff::open(&mut source, 0, tiff.len() as u64).ok()??;
        let big = parsed.big;
        let first = u64::from(parsed.first);
        let ifd0 = parsed.ifd(first).ok()?;
        let orientation = ifd0
            .entries
            .iter()
            .find(|e| e.tag == ORIENTATION && e.kind == 3)
            .map(|e| parsed.u16(&e.raw))
            .filter(|v| (1..=8).contains(v));
        let mut headroom = Vec::new();
        if let Some(exif) = ifd0.entries.iter().find(|e| e.tag == EXIF_IFD) {
            let at = parsed.offset(exif);
            if let Ok(exif) = parsed.ifd(at)
                && let Some(note) = exif.entries.iter().find(|e| e.tag == MAKER_NOTE)
                && let Some(range) = parsed.value_range(note)
                && let Ok(note) = parsed.bytes(range.start, range.end - range.start)
            {
                headroom = apple_headroom(&note);
            }
        }
        Some(Self {
            big,
            orientation,
            headroom,
        })
    }
}

/// Tags 33 and 48 of an Apple maker note, which say how bright its gain
/// map's HDR rendition is.
fn apple_headroom(note: &[u8]) -> Vec<(u16, [u8; 8])> {
    if !note.starts_with(b"Apple iOS\0") || note.len() < 16 {
        return Vec::new();
    }
    let big = &note[12..14] == b"MM";
    let u16_at = |at: usize| -> Option<u16> {
        let b: [u8; 2] = note.get(at..at + 2)?.try_into().ok()?;
        Some(if big {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        })
    };
    let u32_at = |at: usize| -> Option<u32> {
        let b: [u8; 4] = note.get(at..at + 4)?.try_into().ok()?;
        Some(if big {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        })
    };
    let mut out = Vec::new();
    let count = u16_at(14).unwrap_or(0).min(512);
    for entry in 0..usize::from(count) {
        let at = 16 + entry * 12;
        let (Some(tag), Some(kind)) = (u16_at(at), u16_at(at + 2)) else {
            break;
        };
        if kind != 10 || !matches!(tag, 0x0021 | 0x0030) {
            continue;
        }
        let Some(offset) = u32_at(at + 8) else {
            continue;
        };
        let offset = offset as usize;
        let (Some(n), Some(d)) = (u32_at(offset), u32_at(offset + 4)) else {
            continue;
        };
        // Written back big-endian, as the note built below is.
        let mut value = [0u8; 8];
        value[..4].copy_from_slice(&n.to_be_bytes());
        value[4..].copy_from_slice(&d.to_be_bytes());
        out.push((tag, value));
    }
    out
}

/// A TIFF of IFD0's orientation and, under an Exif IFD, an Apple maker
/// note with only its headroom.
fn build(big: bool, orientation: Option<u16>, headroom: &[(u16, [u8; 8])]) -> Vec<u8> {
    let u16b = |v: u16| {
        if big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let u32b = |v: u32| {
        if big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let entry = |out: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: [u8; 4]| {
        out.extend_from_slice(&u16b(tag));
        out.extend_from_slice(&u16b(kind));
        out.extend_from_slice(&u32b(count));
        out.extend_from_slice(&value);
    };
    let mut out = Vec::new();
    out.extend_from_slice(if big { b"MM" } else { b"II" });
    out.extend_from_slice(&u16b(42));
    out.extend_from_slice(&u32b(8));
    let ifd0_entries = u16::from(orientation.is_some()) + u16::from(!headroom.is_empty());
    let exif_at = 8 + 2 + u32::from(ifd0_entries) * 12 + 4;
    out.extend_from_slice(&u16b(ifd0_entries));
    if let Some(value) = orientation {
        let mut raw = [0u8; 4];
        raw[..2].copy_from_slice(&u16b(value));
        entry(&mut out, ORIENTATION, 3, 1, raw);
    }
    if !headroom.is_empty() {
        entry(&mut out, EXIF_IFD, 4, 1, u32b(exif_at));
    }
    out.extend_from_slice(&[0; 4]);
    if headroom.is_empty() {
        return out;
    }
    let mut note = b"Apple iOS\0\0\x01MM".to_vec();
    note.extend_from_slice(&(headroom.len() as u16).to_be_bytes());
    let values_at = 16 + headroom.len() * 12 + 4;
    for (i, (tag, _)) in headroom.iter().enumerate() {
        note.extend_from_slice(&tag.to_be_bytes());
        note.extend_from_slice(&10u16.to_be_bytes());
        note.extend_from_slice(&1u32.to_be_bytes());
        note.extend_from_slice(&((values_at + i * 8) as u32).to_be_bytes());
    }
    note.extend_from_slice(&[0; 4]);
    for (_, value) in headroom {
        note.extend_from_slice(value);
    }
    let note_at = exif_at + 2 + 12 + 4;
    out.extend_from_slice(&u16b(1));
    entry(&mut out, MAKER_NOTE, 7, note.len() as u32, u32b(note_at));
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&note);
    out
}

/// IPTC-IIM datasets that say where a picture was taken: content location
/// code and name, city, sublocation, province or state, country code and
/// country.
const IIM_LOCATION: &[u8] = &[26, 27, 90, 92, 95, 100, 101];
/// The dataset filling the room the ones taken out leave: record 2's 9,
/// which IIM leaves unassigned, so readers pass over it.
const IIM_FILLER: u8 = 9;

/// `data`, IPTC-IIM datasets, without the ones that name a place, as long
/// as it was; `None` if it doesn't parse.
pub(super) fn iim_location(data: &[u8]) -> Option<Vec<u8>> {
    let mut kept = Vec::with_capacity(data.len());
    let mut at = 0;
    // Padding after the last dataset stays at the end.
    let mut padding: &[u8] = &[];
    while at < data.len() {
        if data[at] != 0x1C {
            padding = &data[at..];
            break;
        }
        let head = data.get(at..at + 5)?;
        let (record, dataset) = (head[1], head[2]);
        let mut len = usize::from(u16::from_be_bytes([head[3], head[4]]));
        let mut start = at + 5;
        if len & 0x8000 != 0 {
            let n = len & 0x7FFF;
            if n > 4 {
                return None;
            }
            len = data
                .get(start..start + n)?
                .iter()
                .fold(0usize, |v, &b| (v << 8) | usize::from(b));
            start += n;
        }
        let end = start.checked_add(len).filter(|&end| end <= data.len())?;
        if !(record == 2 && IIM_LOCATION.contains(&dataset)) {
            kept.extend_from_slice(&data[at..end]);
        }
        at = end;
    }
    let mut room = data.len() - kept.len() - padding.len();
    while room > 0 {
        // A dataset taken out frees at least five bytes, and fillers are
        // split only past 32 KiB, so what's left always takes one.
        if room < 5 {
            return None;
        }
        let len = (room - 5).min(0x7FFF);
        kept.extend_from_slice(&[0x1C, 2, IIM_FILLER]);
        kept.extend_from_slice(&(len as u16).to_be_bytes());
        kept.resize(kept.len() + len, 0);
        room -= 5 + len;
    }
    kept.extend_from_slice(padding);
    Some(kept)
}

/// Photoshop image resources with the IPTC-IIM among them (resource
/// 0x0404) cleaned of where it was taken, as long as they were; `None` if
/// they don't parse.
pub(super) fn irb_location(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = data.to_vec();
    let mut at = 0;
    while at + 12 <= data.len() && &data[at..at + 4] == b"8BIM" {
        let id = u16::from_be_bytes([data[at + 4], data[at + 5]]);
        let name_len = usize::from(data[at + 6]);
        let name_total = (1 + name_len + 1) & !1;
        let size_at = at + 6 + name_total;
        let size = u32::from_be_bytes(data.get(size_at..size_at + 4)?.try_into().ok()?) as usize;
        let start = size_at + 4;
        let end = start.checked_add(size).filter(|&end| end <= data.len())?;
        if id == 0x0404 {
            let cleaned = iim_location(&data[start..end])?;
            out[start..end].copy_from_slice(&cleaned);
        }
        at = end + (size & 1);
    }
    Some(out)
}

/// Patches cleaning a TIFF file for `level`: where it was taken, or (for a
/// TIFF that isn't a DNG) everything that describes it.
pub(super) fn tiff_file(src: &mut dyn Source, level: StripLevel) -> Result<Patches, StripError> {
    let len = src.len();
    let mut tiff = Tiff::open(src, 0, len)?.ok_or(StripError::Malformed("not a TIFF"))?;
    if tiff.holds_sensor_data()? && !tiff.is_dng()? {
        return Err(StripError::Unsupported);
    }
    let mut patches = Patches::new();
    match level {
        StripLevel::Location => tiff.strip_location(&mut patches)?,
        StripLevel::All if tiff.is_dng()? => return Err(StripError::Unsupported),
        StripLevel::All => tiff.strip_details(&mut patches)?,
    }
    Ok(patches)
}
