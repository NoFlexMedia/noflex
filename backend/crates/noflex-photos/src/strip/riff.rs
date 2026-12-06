// SPDX-License-Identifier: AGPL-3.0-only

//! Cleaning formats made of chunks: PNG, WebP and GIF.

use super::{Patches, StripError, StripLevel, read, tiff, xmp};
use crate::source::Source;

/// The most of one metadata chunk that's read.
const MAX_CHUNK: u64 = 16 << 20;
/// Chunks walked in one file at most.
const MAX_CHUNKS: usize = 1 << 20;

/// EXIF as PNG's `eXIf` or WebP's `EXIF` holds it, which may or may not
/// lead with JPEG's `Exif\0\0`, cleaned for `level`.
fn clean_exif(data: &[u8], level: StripLevel) -> Vec<u8> {
    let skip = if data.starts_with(b"Exif\0\0") { 6 } else { 0 };
    let mut out = data.to_vec();
    let tiff = &data[skip..];
    let cleaned = match level {
        StripLevel::Location => tiff::exif_without_location(tiff),
        StripLevel::All => tiff::minimal(tiff),
    };
    out[skip..].copy_from_slice(&cleaned);
    out
}

/// A PNG chunk rewritten: its type and data, with their CRC after.
fn png_chunk(patches: &mut Patches, at: u64, kind: &[u8; 4], data: Vec<u8>) {
    let mut crc = crc32fast::Hasher::new();
    crc.update(kind);
    crc.update(&data);
    let mut bytes = kind.to_vec();
    bytes.extend_from_slice(&data);
    bytes.extend_from_slice(&crc.finalize().to_be_bytes());
    patches.push((at + 4, bytes));
}

/// A PNG chunk taken out: a private, ancillary, safe-to-copy chunk every
/// reader passes over, of zeroes.
fn png_filler(patches: &mut Patches, at: u64, len: u64) {
    png_chunk(patches, at, b"skIp", vec![0; len as usize]);
}

/// Patches cleaning a PNG: `eXIf`, the XMP `iTXt`, and without everything
/// its other text and `tIME`.
pub(super) fn png(src: &mut dyn Source, level: StripLevel) -> Result<Patches, StripError> {
    let len = src.len();
    let mut patches = Patches::new();
    let mut at = 8u64;
    for _ in 0..MAX_CHUNKS {
        if at + 12 > len {
            return Err(StripError::Malformed("a PNG ends among its chunks"));
        }
        let head = read(src, at, 8)?;
        let size = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
        let kind: [u8; 4] = [head[4], head[5], head[6], head[7]];
        let next = at + 12 + size;
        if next > len {
            return Err(StripError::Malformed("a PNG chunk runs past the file"));
        }
        let metadata = matches!(
            &kind,
            b"eXIf" | b"iTXt" | b"tEXt" | b"zTXt" | b"tIME" | b"caBX"
        );
        if metadata && size > MAX_CHUNK {
            return Err(StripError::Malformed("a metadata chunk too large to read"));
        }
        match &kind {
            b"IEND" => break,
            b"eXIf" => {
                let data = read(src, at + 8, size)?;
                let cleaned = clean_exif(&data, level);
                if cleaned != data {
                    png_chunk(&mut patches, at, &kind, cleaned);
                }
            }
            b"iTXt" | b"tEXt" | b"zTXt" => {
                let data = read(src, at + 8, size)?;
                let keyword_end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
                let keyword = &data[..keyword_end];
                if &kind == b"iTXt" && keyword == b"XML:com.adobe.xmp" {
                    match xmp_text(&data, keyword_end) {
                        Some(text_at) => {
                            let packet = &data[text_at..];
                            match xmp::rewrite(packet, level) {
                                Some(cleaned) if cleaned != packet => {
                                    let mut out = data[..text_at].to_vec();
                                    out.extend_from_slice(&cleaned);
                                    png_chunk(&mut patches, at, &kind, out);
                                }
                                Some(_) => {}
                                None => png_filler(&mut patches, at, size),
                            }
                        }
                        // Compressed: it can't be rewritten in place.
                        None => png_filler(&mut patches, at, size),
                    }
                } else if level == StripLevel::All || keyword.starts_with(b"Raw profile type") {
                    // ImageMagick keeps whole EXIF, IPTC and XMP blocks as
                    // text, hex-encoded.
                    png_filler(&mut patches, at, size);
                }
            }
            b"tIME" | b"caBX" if level == StripLevel::All => png_filler(&mut patches, at, size),
            _ => {}
        }
        at = next;
    }
    Ok(patches)
}

/// Where an uncompressed `iTXt`'s text starts, after its keyword at
/// `keyword_end`, its compression flag and method, language and
/// translated keyword; `None` when it's compressed.
fn xmp_text(data: &[u8], keyword_end: usize) -> Option<usize> {
    let flag = *data.get(keyword_end + 1)?;
    if flag != 0 {
        return None;
    }
    let mut at = keyword_end + 3;
    for _ in 0..2 {
        at += data.get(at..)?.iter().position(|&b| b == 0)? + 1;
    }
    Some(at)
}

/// Patches cleaning a WebP: its `EXIF` and `XMP ` chunks, rewritten in
/// place, or turned to `JUNK` with VP8X's flag for them cleared.
pub(super) fn webp(src: &mut dyn Source, level: StripLevel) -> Result<Patches, StripError> {
    let len = src.len();
    let mut patches = Patches::new();
    let mut vp8x: Option<(u64, u8)> = None;
    let mut cleared = 0u8;
    let mut at = 12u64;
    for _ in 0..MAX_CHUNKS {
        if at + 8 > len {
            break;
        }
        let head = read(src, at, 8)?;
        let kind: [u8; 4] = [head[0], head[1], head[2], head[3]];
        let size = u64::from(u32::from_le_bytes([head[4], head[5], head[6], head[7]]));
        let data_at = at + 8;
        if data_at + size > len {
            return Err(StripError::Malformed("a WebP chunk runs past the file"));
        }
        if matches!(&kind, b"EXIF" | b"XMP ") && size > MAX_CHUNK {
            return Err(StripError::Malformed("a metadata chunk too large to read"));
        }
        match &kind {
            b"VP8X" if size >= 1 => vp8x = Some((data_at, read(src, data_at, 1)?[0])),
            b"EXIF" => {
                let data = read(src, data_at, size)?;
                let cleaned = clean_exif(&data, level);
                if cleaned != data {
                    patches.push((data_at, cleaned));
                }
            }
            b"XMP " => {
                let data = read(src, data_at, size)?;
                match xmp::rewrite(&data, level) {
                    Some(cleaned) if cleaned != data => patches.push((data_at, cleaned)),
                    Some(_) => {}
                    None => {
                        let mut junk = b"JUNK".to_vec();
                        junk.extend_from_slice(&head[4..8]);
                        junk.resize(8 + size as usize, 0);
                        patches.push((at, junk));
                        cleared |= 0x04;
                    }
                }
            }
            _ => {}
        }
        at = data_at + size + (size & 1);
    }
    if let Some((flags_at, flags)) = vp8x
        && cleared != 0
    {
        patches.push((flags_at, vec![flags & !cleared]));
    }
    Ok(patches)
}

/// Reads a file front to back a chunk at a time, as GIF's blocks have to
/// be walked.
struct Sequential<'a> {
    src: &'a mut dyn Source,
    buffer: Vec<u8>,
    buffer_at: u64,
    at: u64,
}

impl<'a> Sequential<'a> {
    const CHUNK: usize = 1 << 20;

    fn new(src: &'a mut dyn Source, at: u64) -> Self {
        Self {
            src,
            buffer: Vec::new(),
            buffer_at: 0,
            at,
        }
    }

    fn byte(&mut self) -> Result<u8, StripError> {
        let end = self.buffer_at + self.buffer.len() as u64;
        if self.at < self.buffer_at || self.at >= end {
            self.buffer = self.src.read_at(self.at, Self::CHUNK)?;
            self.buffer_at = self.at;
            if self.buffer.is_empty() {
                return Err(StripError::Malformed("a GIF ends early"));
            }
        }
        let b = self.buffer[(self.at - self.buffer_at) as usize];
        self.at += 1;
        Ok(b)
    }

    fn skip(&mut self, n: u64) -> Result<(), StripError> {
        self.at += n;
        if self.at > self.src.len() {
            return Err(StripError::Malformed("a GIF ends early"));
        }
        Ok(())
    }

    /// Walk sub-blocks to their terminator, returning where each one's
    /// data lies.
    fn sub_blocks(&mut self) -> Result<Vec<(u64, u64)>, StripError> {
        let mut out = Vec::new();
        loop {
            let n = u64::from(self.byte()?);
            if n == 0 {
                return Ok(out);
            }
            out.push((self.at, n));
            self.skip(n)?;
        }
    }
}

/// The first bytes of XMP's "magic trailer", which lets a GIF reader walk
/// raw XMP as sub-blocks.
const XMP_TRAILER: &[u8] = b"\x01\xFF\xFE\xFD\xFC";

/// Patches cleaning a GIF: its XMP rewritten in place (its trailer lets
/// any bytes stand as sub-blocks), and without everything its comments
/// blanked.
pub(super) fn gif(src: &mut dyn Source, level: StripLevel) -> Result<Patches, StripError> {
    let mut patches = Patches::new();
    let packed = read(src, 10, 1)?[0];
    let mut at = 13u64;
    if packed & 0x80 != 0 {
        at += 3 << ((packed & 7) + 1);
    }
    let mut gif = Sequential::new(src, at);
    loop {
        match gif.byte()? {
            0x3B => break,
            0x2C => {
                gif.skip(8)?;
                let packed = gif.byte()?;
                if packed & 0x80 != 0 {
                    gif.skip(3 << ((packed & 7) + 1))?;
                }
                gif.skip(1)?;
                gif.sub_blocks()?;
            }
            0x21 => match gif.byte()? {
                0xFF => {
                    let n = u64::from(gif.byte()?);
                    let id_at = gif.at;
                    gif.skip(n)?;
                    let id = read(gif.src, id_at, n)?;
                    if id == b"XMP DataXMP" {
                        let start = gif.at;
                        let window = gif.src.read_at(start, MAX_CHUNK as usize)?;
                        let Some(end) = crate::xmp::find(&window, XMP_TRAILER) else {
                            return Err(StripError::Malformed("GIF XMP without its trailer"));
                        };
                        let packet = &window[..end];
                        let cleaned = xmp::rewrite(packet, level)
                            .filter(|c| !c.contains(&0))
                            .unwrap_or_else(|| vec![b' '; packet.len()]);
                        if cleaned != packet {
                            patches.push((start, cleaned));
                        }
                    }
                    gif.sub_blocks()?;
                }
                0xFE => {
                    let label_at = gif.at - 1;
                    let blocks = gif.sub_blocks()?;
                    if level == StripLevel::All {
                        patches.extend(blank_comment(label_at, gif.at, &blocks));
                    }
                }
                _ => {
                    gif.sub_blocks()?;
                }
            },
            _ => return Err(StripError::Malformed("a GIF block without its introducer")),
        }
    }
    Ok(patches)
}

/// A GIF comment extension, from its label at `label` to its end at `end`,
/// turned into an application extension of zeroes no reader claims; one
/// too short for that keeps its shape with its text blanked.
fn blank_comment(label: u64, end: u64, blocks: &[(u64, u64)]) -> Patches {
    const ID: &[u8; 11] = b"NOFLEXBLANK";
    // The label, the identifier's block, and the terminator.
    let fixed = 1 + 1 + ID.len() as u64 + 1;
    let room = (end - label).saturating_sub(fixed);
    if end - label < fixed || room == 1 {
        return blocks
            .iter()
            .map(|&(at, n)| (at, vec![b' '; n as usize]))
            .collect();
    }
    let mut out = vec![0xFF, ID.len() as u8];
    out.extend_from_slice(ID);
    let mut left = room;
    while left > 0 {
        // Never leave a single byte, which can't be a block.
        let n = (left - 1)
            .min(255)
            .min(if left - 1 > 255 && left - 1 - 255 == 1 {
                254
            } else {
                255
            });
        out.push(n as u8);
        out.resize(out.len() + n as usize, 0);
        left -= n + 1;
    }
    out.push(0);
    vec![(label, out)]
}
