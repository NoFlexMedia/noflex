// SPDX-License-Identifier: AGPL-3.0-only

//! Taking metadata out of a photo or video before it leaves: where it was
//! taken ([`StripLevel::Location`]), or everything that describes it
//! ([`StripLevel::All`]), never touching its pixels or samples.
//!
//! **A file is cleaned in place: never longer or shorter.** [`plan`] reads
//! only a file's metadata, a range at a time, and returns rewrites of the
//! same length ([`Plan`]) that a reader applies as the bytes stream past
//! ([`Plan::reader`]). So a cleaned download still has its length up
//! front and answers byte ranges, a zip of them can still be measured
//! before it's written, and nothing that points into a file by offset
//! breaks: a HEIF's `iloc`, the MPF offsets to an Ultra HDR gain map, a
//! motion photo's parts counted back from its end, Samsung's trailer,
//! TIFF's own offsets. What's removed becomes filler the format already
//! skips: whitespace padding in XMP (its own way of being edited in
//! place), zeroes after a minimal EXIF, a zeroed `APP15` segment in a
//! JPEG, a private ancillary `skIp` chunk in a PNG, `JUNK` in a WebP, a
//! `free` box in an ISO media file. Only the lengths of what was removed
//! survive.
//!
//! What's kept under [`StripLevel::All`] is what showing the picture
//! needs: its orientation, its colour profile, its HDR gain map and the
//! metadata that applies it, and the structure that says where a motion
//! photo's clip or a Top Shot's frames lie. Formats that can't be cleaned
//! soundly are [`StripError::Unsupported`]: RAWs other than DNG, a DNG's
//! every detail (raw processors need its camera's tags), JPEG XL with
//! compressed metadata, and video outside MP4 and QuickTime.

mod isobmff;
mod jpeg;
mod riff;
mod tiff;
mod xmp;

use std::io::{Read, Seek, SeekFrom};

pub use xmp::without_layout;

use crate::{formats::Container, source::Source};

/// How much a cleaned file leaves out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum StripLevel {
    /// Where it was taken: EXIF GPS, XMP and IPTC places, a video's
    /// location atoms and keys.
    Location,
    /// Every detail: EXIF, XMP, IPTC, comments and dates, keeping only
    /// what showing it needs.
    All,
}

/// Why a file couldn't be cleaned.
#[derive(Debug, thiserror::Error)]
pub enum StripError {
    /// It's a kind of file that can't be cleaned soundly at that level.
    #[error("this kind of file can't be cleaned")]
    Unsupported,
    /// It says it's a format that can be, but doesn't parse as one.
    #[error("the file is malformed: {0}")]
    Malformed(&'static str),
    #[error("reading the file failed: {0}")]
    Read(String),
}

impl From<std::io::Error> for StripError {
    fn from(error: std::io::Error) -> Self {
        Self::Read(error.to_string())
    }
}

/// Rewrites at offsets in a file, in the order they were found; a later
/// one wins where two overlap.
type Patches = Vec<(u64, Vec<u8>)>;

/// Same-length rewrites of a file's metadata, sorted and non-overlapping.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    patches: Vec<(u64, Vec<u8>)>,
}

impl Plan {
    /// Sort `patches` and merge those that overlap or touch, later ones
    /// written over earlier ones.
    fn new(patches: Patches) -> Self {
        let mut ordered: Vec<(usize, u64, Vec<u8>)> = patches
            .into_iter()
            .enumerate()
            .filter(|(_, (_, bytes))| !bytes.is_empty())
            .map(|(i, (at, bytes))| (i, at, bytes))
            .collect();
        ordered.sort_by_key(|(i, at, _)| (*at, *i));
        // Each merged run: where it starts, its bytes, and the patches in it.
        type Run = (u64, Vec<u8>, Vec<(usize, u64, Vec<u8>)>);
        let mut merged: Vec<Run> = Vec::new();
        for (i, at, bytes) in ordered {
            match merged.last_mut() {
                Some((start, buf, parts)) if at <= *start + buf.len() as u64 => {
                    let end = at + bytes.len() as u64;
                    if end > *start + buf.len() as u64 {
                        buf.resize((end - *start) as usize, 0);
                    }
                    parts.push((i, at, bytes));
                }
                _ => merged.push((at, vec![0; bytes.len()], vec![(i, at, bytes)])),
            }
        }
        let patches = merged
            .into_iter()
            .map(|(start, mut buf, mut parts)| {
                parts.sort_by_key(|(i, _, _)| *i);
                for (_, at, bytes) in parts {
                    let from = (at - start) as usize;
                    buf[from..from + bytes.len()].copy_from_slice(&bytes);
                }
                (start, buf)
            })
            .collect();
        Self { patches }
    }

    /// Whether there's nothing to rewrite.
    pub fn is_empty(&self) -> bool {
        self.patches.is_empty()
    }

    /// Overwrite `buf`, which holds the file's bytes starting at `offset`,
    /// with whatever patches overlap it.
    pub fn apply(&self, offset: u64, buf: &mut [u8]) {
        apply_patches(&self.patches, offset, buf);
    }

    /// `inner` read with the plan applied. Same length; seeks pass through.
    pub fn reader<R: Read + Seek>(self, inner: R) -> Patched<R> {
        Patched {
            inner,
            plan: self,
            position: 0,
        }
    }
}

/// Write `patches` (sorted by offset) over `buf`, the bytes at `offset`.
fn apply_patches(patches: &[(u64, Vec<u8>)], offset: u64, buf: &mut [u8]) {
    let end = offset + buf.len() as u64;
    let first = patches.partition_point(|(at, bytes)| at + bytes.len() as u64 <= offset);
    for (at, bytes) in &patches[first..] {
        if *at >= end {
            break;
        }
        let from = at.max(&offset) - at;
        let to = (at + bytes.len() as u64).min(end) - at;
        let into = (at + from - offset) as usize;
        buf[into..into + (to - from) as usize].copy_from_slice(&bytes[from as usize..to as usize]);
    }
}

/// A reader with a [`Plan`] applied.
pub struct Patched<R> {
    inner: R,
    plan: Plan,
    position: u64,
}

impl<R> Patched<R> {
    pub fn into_inner(self) -> R {
        self.inner
    }
}

impl<R: Read> Read for Patched<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.plan.apply(self.position, &mut buf[..n]);
        self.position += n as u64;
        Ok(n)
    }
}

impl<R: Seek> Seek for Patched<R> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.position = self.inner.seek(to)?;
        Ok(self.position)
    }
}

/// `len` bytes from `at`, or [`StripError::Malformed`] where the file ends
/// first.
fn read(source: &mut dyn Source, at: u64, len: u64) -> Result<Vec<u8>, StripError> {
    let want = usize::try_from(len).map_err(|_| StripError::Malformed("a part too large"))?;
    let bytes = source.read_at(at, want)?;
    if bytes.len() != want {
        return Err(StripError::Malformed("the file ends early"));
    }
    Ok(bytes)
}

/// Plan cleaning the file `source` reads for `level`, from what its bytes
/// say it is.
///
/// # Errors
/// [`StripError::Unsupported`] for a kind of file that can't be cleaned
/// at `level`; [`StripError::Malformed`] for one that says it's a format
/// that can be but doesn't parse, which must not be sent as it is.
pub fn plan(source: &mut dyn Source, level: StripLevel) -> Result<Plan, StripError> {
    let head = source.read_at(0, crate::formats::SNIFF_LEN)?;
    let patches = match Container::of(&head) {
        Some(Container::Jpeg) => {
            let len = source.len();
            jpeg::jpeg(source, 0, len, level, true)?
        }
        Some(Container::Png) => riff::png(source, level)?,
        Some(Container::Webp) => riff::webp(source, level)?,
        Some(Container::Gif) => riff::gif(source, level)?,
        Some(Container::Jxl) => isobmff::jxl(source, level)?,
        Some(Container::Tiff) => tiff::tiff_file(source, level)?,
        Some(Container::Isobmff) => isobmff::isobmff(source, level)?,
        Some(Container::Raf | Container::Matroska | Container::Avi | Container::MpegTs) => {
            return Err(StripError::Unsupported);
        }
        None => return Err(StripError::Malformed("not a format a library takes")),
    };
    Ok(Plan::new(patches))
}

/// Whether [`plan`] can clean a file of type `mime` at `level`, from the
/// type alone. A JPEG XL whose metadata is compressed is found out only
/// by [`plan`].
pub fn supports(mime: &str, level: StripLevel) -> bool {
    match mime {
        "image/jpeg" | "image/heic" | "image/heif" | "image/avif" | "image/png" | "image/webp"
        | "image/gif" | "image/jxl" | "image/tiff" | "video/mp4" | "video/quicktime"
        | "video/3gpp" => true,
        "image/x-adobe-dng" => level == StripLevel::Location,
        _ => false,
    }
}

#[cfg(test)]
mod tests;
