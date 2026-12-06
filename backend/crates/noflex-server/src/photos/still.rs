// SPDX-License-Identifier: AGPL-3.0-only

//! A sealed still, read for ffmpeg and for its metadata without holding it
//! whole, and the ceilings that keep decoding one within memory.
//!
//! An upload can be a gigapixel panorama or a 500 MB TIFF. ffmpeg reads a
//! still as it's decrypted ([`Still::input`]); what's read here in process
//! is metadata, a range at a time ([`Still::read_with`]). Decoding is what
//! costs memory, a few bytes a pixel, so nothing is decoded past
//! [`MAX_DECODE_PIXELS`] or [`MAX_DECODE_BYTES`], and every decode waits
//! for its share of [`DECODE_BUDGET_MB`] ([`admit`]).

use std::{io::Read as _, sync::Arc};

use noflex_photos::{formats::Container, source::Seekable};
use noflex_storage::{PhotoAsset, PhotoFile};

use super::{
    encode::{self, EncodeError, Feed, StillInput},
    files::{FileKey, Reader},
    ingest::{Ingest, IngestError},
};

/// The most pixels a still is decoded whole at. ffmpeg's peak is the input
/// plus about two bytes a pixel: 290 MB for a 144 MP JPEG, against 130 MB
/// for 48 MP (measured 2026-12-05, `docs/IMAGE_ENCODING.md`). Past it a
/// JPEG is decoded at a fraction of its size (`-lowres`), and anything else
/// gets no pictures and keeps its original.
pub const MAX_DECODE_PIXELS: u64 = 150_000_000;
/// The most of a still's bytes ffmpeg is handed: an image pipe holds the
/// whole picture as one packet.
pub const MAX_DECODE_BYTES: u64 = 256 << 20;
/// The most pixels decoded in this process: 120 MB of RGB. Larger stills
/// go to ffmpeg, whose memory goes when it exits and which can decode a
/// JPEG at a fraction of its size.
pub const IN_PROCESS_PIXELS: u64 = 40_000_000;
/// Memory all decodes and encodes of stills share at once, in megabytes:
/// small photos decode many at a time, the largest one at a time. The
/// largest copy, an 88 MP AVIF, takes about 2.9 GB, and fits whole.
pub const DECODE_BUDGET_MB: u32 = 3072;

static BUDGET: tokio::sync::Semaphore =
    tokio::sync::Semaphore::const_new(DECODE_BUDGET_MB as usize);

/// Wait until `megabytes` of [`DECODE_BUDGET_MB`] are free, and hold them
/// until the permit drops. More than the budget waits for all of it.
pub async fn admit(megabytes: u64) -> tokio::sync::SemaphorePermit<'static> {
    let weight = megabytes.clamp(1, u64::from(DECODE_BUDGET_MB)) as u32;
    // The semaphore is never closed.
    BUDGET
        .acquire_many(weight)
        .await
        .unwrap_or_else(|_| unreachable!("the decode budget is never closed"))
}

/// What decoding a still of `bytes` and `pixels` costs, in megabytes.
pub fn decode_cost(bytes: u64, pixels: Option<u64>) -> u64 {
    (bytes + pixels.unwrap_or(0) * 3) >> 20
}

/// What making a copy of `copy_pixels` in `format` costs beyond decoding
/// its original of `bytes` and `pixels`, in megabytes. SVT-AV1 holds about
/// 100 MB and 30 bytes a pixel of the copy: 0.9 GB in all for a 16 MP copy
/// of a 99 MP JPEG, 1.9 GB at 50 MP and 2.9 GB at 86 MP. A JPEG copy is held
/// as RGB while zenjpeg keeps its coefficients: about 9 bytes a pixel.
pub fn copy_cost(
    bytes: u64,
    pixels: Option<u64>,
    copy_pixels: Option<u64>,
    format: noflex_storage::PhotoImageFormat,
) -> u64 {
    let copy = copy_pixels.or(pixels).unwrap_or(0);
    let encode = match format {
        noflex_storage::PhotoImageFormat::Avif => 100 + ((copy * 30) >> 20),
        noflex_storage::PhotoImageFormat::Jpeg => 32 + ((copy * 9) >> 20),
    };
    decode_cost(bytes, pixels) + encode
}

/// Whether an upload of `asset` is small enough to optimize: its size is
/// known and within [`MAX_DECODE_PIXELS`], and its bytes within
/// [`MAX_DECODE_BYTES`]. One that isn't keeps its original.
pub fn optimizable(asset: &PhotoAsset, upload: &PhotoFile) -> bool {
    let pixels = asset
        .width
        .zip(asset.height)
        .map(|(w, h)| u64::from(w) * u64::from(h));
    upload.size_bytes <= MAX_DECODE_BYTES && pixels.is_some_and(|p| p <= MAX_DECODE_PIXELS)
}

/// A sealed still to read.
pub struct Still {
    ingest: Arc<Ingest>,
    key: FileKey,
    file: PhotoFile,
    /// What its first bytes say it is.
    pub container: Option<Container>,
    /// Its plaintext's length.
    pub len: u64,
}

impl Still {
    /// # Errors
    /// The file can't be opened or read.
    pub async fn open(
        ingest: &Arc<Ingest>,
        key: &FileKey,
        file: &PhotoFile,
    ) -> Result<Self, IngestError> {
        let reader = ingest.open_file(key, file).await?;
        let (container, len) = tokio::task::spawn_blocking(move || {
            let len = reader.len();
            let mut head = Vec::with_capacity(noflex_photos::formats::SNIFF_LEN);
            reader
                .take(noflex_photos::formats::SNIFF_LEN as u64)
                .read_to_end(&mut head)?;
            Ok::<_, std::io::Error>((Container::of(&head), len))
        })
        .await
        .map_err(std::io::Error::other)??;
        Ok(Self {
            ingest: ingest.clone(),
            key: key.clone(),
            file: file.clone(),
            container,
            len,
        })
    }

    /// Its plaintext, read as it's decrypted.
    pub async fn reader(&self) -> Result<Reader, IngestError> {
        self.ingest.open_file(&self.key, &self.file).await
    }

    /// Run `read` on it as a [`noflex_photos::source::Source`], away from
    /// the async workers. Each reader caps what it takes.
    pub async fn read_with<T: Send + 'static>(
        &self,
        read: impl FnOnce(&mut dyn noflex_photos::source::Source) -> T + Send + 'static,
    ) -> Result<T, IngestError> {
        let reader = self.reader().await?;
        tokio::task::spawn_blocking(move || {
            let mut source = Seekable::new(reader)?;
            Ok::<_, std::io::Error>(read(&mut source))
        })
        .await
        .map_err(std::io::Error::other)?
        .map_err(IngestError::from)
    }

    /// Its plaintext whole, if it's no longer than `limit`: for what reads
    /// a file only whole (a RAW's preview).
    pub async fn whole(&self, limit: u64) -> Result<Option<Vec<u8>>, IngestError> {
        if self.len > limit {
            return Ok(None);
        }
        self.ingest.read_file(&self.key, &self.file).await.map(Some)
    }

    /// It as ffmpeg's input, with `decoder`'s options: piped as it's
    /// decrypted, or lent where ffmpeg has to seek.
    ///
    /// # Errors
    /// It isn't a still ffmpeg reads, or can't be opened.
    pub async fn input(&self, decoder: &[String]) -> Result<StillInput, EncodeError> {
        let opened = |e: IngestError| EncodeError::Io(std::io::Error::other(e.to_string()));
        let feed = match self.container {
            Some(container) if encode::needs_seeking(container) => Feed::Lease(
                self.ingest
                    .lend(&self.key, &self.file)
                    .await
                    .map_err(opened)?,
            ),
            _ => Feed::Reader(Box::new(self.reader().await.map_err(opened)?)),
        };
        encode::still_input(self.container, feed, decoder)
    }

    pub fn ingest(&self) -> &Arc<Ingest> {
        &self.ingest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_large_decode_waits_for_the_budget() {
        let all = admit(u64::MAX).await;
        let small = tokio::time::timeout(std::time::Duration::from_millis(50), admit(1)).await;
        assert!(small.is_err(), "the budget is spent");
        drop(all);
        let _small = admit(1).await;
        assert_eq!(decode_cost(0, Some(150_000_000)), 429);
        // A 24 MP AVIF copy of a 48 MP JPEG.
        let avif = noflex_storage::PhotoImageFormat::Avif;
        assert_eq!(
            copy_cost(12 << 20, Some(48_000_000), Some(24_000_000), avif),
            12 + 137 + 100 + 686
        );
    }
}
