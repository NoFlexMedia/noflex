// SPDX-License-Identifier: AGPL-3.0-only

//! Making each photo's thumbnail, preview and ThumbHash.
//!
//! JPEG, PNG and WebP are read in process. Anything else a camera writes
//! (HEIC, AVIF, the RAW formats' previews) goes through ffmpeg, which is
//! handed the decrypted bytes through a memory-only file on Linux and its
//! stdin elsewhere, never a file on disk.

use std::{
    io::{Cursor, Read as _},
    path::PathBuf,
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use image::{DynamicImage, ImageReader, Limits, imageops::FilterType};
use noflex_crypto::SecretKey;
use noflex_storage::{Derivation, PhotoAsset, PhotoDerivative, PhotoDerivativeKind};
#[cfg(not(target_os = "linux"))]
use tokio::io::AsyncWriteExt as _;

use super::ingest::{Ingest, IngestError};

/// Thumbnails' long edge, for grids at twice their size on dense screens.
pub const THUMB_EDGE: u32 = 640;
/// Previews' long edge, for viewing on a screen.
pub const PREVIEW_EDGE: u32 = 2048;
const THUMB_QUALITY: u8 = 80;
const PREVIEW_QUALITY: u8 = 85;
/// The side the ThumbHash is taken from; it can't use more than 100.
const HASH_EDGE: u32 = 100;
/// The largest picture decoded in process, in pixels a side.
const MAX_SIDE: u32 = 20_000;
const MAX_ALLOC: u64 = 1 << 30;
const FFMPEG_TIMEOUT: Duration = Duration::from_secs(60);
/// Assets taken from the queue at a time.
const BATCH: u32 = 8;

/// Makes pictures for whatever lacks them, woken by each upload that lands
/// and checking again every ten minutes.
pub struct Deriver {
    ingest: Arc<Ingest>,
    ffmpeg: PathBuf,
}

impl Deriver {
    pub fn new(ingest: Arc<Ingest>, ffmpeg: PathBuf) -> Self {
        Self { ingest, ffmpeg }
    }

    pub fn spawn(self) {
        tokio::spawn(async move {
            let landed = self.ingest.landed();
            loop {
                if self.run_once().await == 0 {
                    let _ = tokio::time::timeout(Duration::from_secs(600), landed.notified()).await;
                }
            }
        });
    }

    /// Work through one batch, and one of each Locked Folder open now,
    /// returning how many assets it settled.
    pub async fn run_once(&self) -> usize {
        let storage = self.ingest.storage().clone();
        let mut settled = match storage.photo_assets_to_derive(BATCH).await {
            Ok(batch) => self.settle(batch, None).await,
            Err(error) => {
                tracing::warn!(%error, "photos: listing what needs pictures failed");
                0
            }
        };
        // A locked photo's pictures are sealed under its folder's key, which
        // is only to hand while its owner has the folder open.
        for library in self.ingest.unlocks().libraries() {
            let Some(key) = self.ingest.unlocks().any_key(library) else {
                continue;
            };
            match storage.locked_photo_assets_to_derive(library, BATCH).await {
                Ok(batch) => settled += self.settle(batch, Some(&key)).await,
                Err(error) => {
                    tracing::warn!(%error, "photos: listing locked photos to picture failed");
                }
            }
        }
        settled
    }

    /// Make pictures for `batch`, sealed under `key`, or each asset's
    /// library's without one.
    async fn settle(&self, batch: Vec<PhotoAsset>, key: Option<&SecretKey>) -> usize {
        let storage = self.ingest.storage().clone();
        let mut settled = 0;
        for asset in batch {
            let key = match key {
                Some(key) => key.clone(),
                None => match self.ingest.data_key(asset.library_id).await {
                    Ok(key) => key,
                    Err(error) => {
                        tracing::warn!(work = %asset.work_id, %error, "photos: no key for pictures");
                        continue;
                    }
                },
            };
            let outcome = match self.derive(&asset, &key).await {
                Ok(derivation) => derivation,
                Err(DeriveError::Unreadable(why)) => {
                    tracing::info!(work = %asset.work_id, %why, "photos: picture couldn't be read");
                    Derivation::Unreadable
                }
                Err(DeriveError::Ingest(error)) => {
                    tracing::warn!(work = %asset.work_id, %error, "photos: making pictures failed");
                    continue;
                }
            };
            // Moved into or out of the Locked Folder meanwhile: what was made
            // is under the key it left, and is made again under the new one.
            let moved = storage
                .get_photo_asset(asset.work_id)
                .await
                .map_or(true, |now| now.is_none_or(|now| now.locked != asset.locked));
            if moved {
                if let Derivation::Made { derivatives, .. } = &outcome {
                    for derivative in derivatives {
                        let _ = tokio::fs::remove_file(&derivative.path).await;
                    }
                }
                continue;
            }
            match storage
                .record_photo_derivation(asset.work_id, &outcome)
                .await
            {
                Ok(()) => settled += 1,
                Err(error) => {
                    tracing::warn!(work = %asset.work_id, %error, "photos: recording pictures failed")
                }
            }
        }
        settled
    }

    async fn derive(&self, asset: &PhotoAsset, key: &SecretKey) -> Result<Derivation, DeriveError> {
        let storage = self.ingest.storage();
        let media = storage
            .photo_original_file(asset.work_id)
            .await
            .map_err(|e| DeriveError::Ingest(e.into()))?
            .ok_or_else(|| DeriveError::Unreadable("no original".into()))?;
        let reader = self.ingest.open(key, &media).await?;
        let bytes = tokio::task::spawn_blocking(move || {
            let mut reader = reader;
            let mut bytes = Vec::with_capacity(reader.len() as usize);
            reader.read_to_end(&mut bytes).map(|_| bytes)
        })
        .await
        .map_err(|e| DeriveError::Ingest(std::io::Error::other(e).into()))?
        .map_err(|e| DeriveError::Ingest(e.into()))?;
        let picture = match decode_in_process(bytes.clone()).await {
            Some(picture) => picture,
            None => decode_with_ffmpeg(&self.ffmpeg, &bytes).await?,
        };
        let made = tokio::task::spawn_blocking(move || render(picture))
            .await
            .map_err(|e| DeriveError::Ingest(std::io::Error::other(e).into()))??;
        let mut derivatives = Vec::with_capacity(made.files.len());
        for (kind, jpeg, width, height) in made.files {
            let (path, file_id) =
                self.ingest
                    .derived(asset.library_id, media.id, kind, asset.locked);
            let size_bytes = jpeg.len() as u64;
            self.ingest.seal(key, path.clone(), file_id, jpeg).await?;
            derivatives.push(PhotoDerivative {
                media_file_id: media.id,
                kind,
                path: path.to_string_lossy().into_owned(),
                width,
                height,
                size_bytes,
            });
        }
        Ok(Derivation::Made {
            thumbhash: made.thumbhash,
            derivatives,
        })
    }
}

#[derive(Debug, thiserror::Error)]
enum DeriveError {
    #[error("{0}")]
    Unreadable(String),
    #[error(transparent)]
    Ingest(#[from] IngestError),
}

/// JPEG, PNG and WebP, upright; `None` for anything else.
async fn decode_in_process(bytes: Vec<u8>) -> Option<DynamicImage> {
    tokio::task::spawn_blocking(move || {
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        limits.max_alloc = Some(MAX_ALLOC);
        let mut reader = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .ok()?;
        reader.limits(limits);
        let mut decoder = reader.into_decoder().ok()?;
        let orientation = image::ImageDecoder::orientation(&mut decoder).ok()?;
        let mut picture = DynamicImage::from_decoder(decoder).ok()?;
        picture.apply_orientation(orientation);
        Some(picture)
    })
    .await
    .ok()
    .flatten()
}

/// Whatever ffmpeg can read, upright and no larger than a preview, as RGB.
async fn decode_with_ffmpeg(
    ffmpeg: &std::path::Path,
    bytes: &[u8],
) -> Result<DynamicImage, DeriveError> {
    let unreadable = |why: &str| DeriveError::Unreadable(why.to_string());
    // Shrinks to a preview's size, never grows.
    let filter = format!(
        "scale=w='min(iw,{PREVIEW_EDGE})':h='min(ih,{PREVIEW_EDGE})':force_original_aspect_ratio=decrease:flags=lanczos+accurate_rnd+full_chroma_int,format=rgb24"
    );
    let mut command = crate::subprocess::background_command(ffmpeg);
    command.args(["-nostdin", "-hide_banner", "-loglevel", "error"]);
    // Kept alive until ffmpeg is done with it.
    #[cfg(target_os = "linux")]
    let memory = {
        use std::{io::Write as _, os::fd::AsRawFd as _};
        let memory = memfd::MemfdOptions::default()
            .create("noflex-photo")
            .map_err(|_| unreadable("no memory file"))?;
        memory
            .as_file()
            .write_all(bytes)
            .map_err(|_| unreadable("no memory file"))?;
        let path = format!(
            "/proc/{}/fd/{}",
            std::process::id(),
            memory.as_file().as_raw_fd()
        );
        command
            .args(["-protocol_whitelist", "file", "-i"])
            .arg(path)
            .stdin(Stdio::null());
        memory
    };
    #[cfg(not(target_os = "linux"))]
    command
        .args(["-protocol_whitelist", "pipe", "-i", "pipe:0"])
        .stdin(Stdio::piped());
    command
        .args(["-frames:v", "1", "-vf", &filter])
        .args(crate::subprocess::FRAME_TO_STDOUT)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = command
        .spawn()
        .map_err(|_| unreadable("ffmpeg didn't start"))?;
    #[cfg(not(target_os = "linux"))]
    let mut child = child;
    #[cfg(not(target_os = "linux"))]
    if let Some(mut stdin) = child.stdin.take() {
        let bytes = bytes.to_vec();
        tokio::spawn(async move {
            let _ = stdin.write_all(&bytes).await;
        });
    }
    let output = tokio::time::timeout(FFMPEG_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| unreadable("ffmpeg took too long"))?
        .map_err(|_| unreadable("ffmpeg failed"))?;
    #[cfg(target_os = "linux")]
    drop(memory);
    if !output.status.success() || output.stdout.is_empty() {
        tracing::debug!(stderr = %String::from_utf8_lossy(&output.stderr), "photos: ffmpeg couldn't read a picture");
        return Err(unreadable("not a picture ffmpeg reads"));
    }
    image::load_from_memory_with_format(&output.stdout, image::ImageFormat::Pnm)
        .map_err(|_| unreadable("ffmpeg's frame didn't read"))
}

struct Rendered {
    thumbhash: Vec<u8>,
    files: Vec<(PhotoDerivativeKind, Vec<u8>, u32, u32)>,
}

/// The preview, the thumbnail made from it, and the ThumbHash from that.
fn render(picture: DynamicImage) -> Result<Rendered, DeriveError> {
    let fit = |picture: &DynamicImage, edge: u32| {
        if picture.width().max(picture.height()) > edge {
            picture.resize(edge, edge, FilterType::Lanczos3)
        } else {
            picture.clone()
        }
    };
    let jpeg = |picture: &DynamicImage, quality: u8| {
        let rgb = picture.to_rgb8();
        noflex_core::jpeg::encode_rgb(rgb.as_raw(), rgb.width(), rgb.height(), quality)
            .map_err(|e| DeriveError::Unreadable(format!("encoding: {e}")))
    };
    let preview = fit(&picture, PREVIEW_EDGE);
    drop(picture);
    let thumb = fit(&preview, THUMB_EDGE);
    let small = thumb
        .resize(HASH_EDGE, HASH_EDGE, FilterType::Triangle)
        .to_rgba8();
    let thumbhash = thumbhash::rgba_to_thumb_hash(
        small.width() as usize,
        small.height() as usize,
        small.as_raw(),
    );
    Ok(Rendered {
        thumbhash,
        files: vec![
            (
                PhotoDerivativeKind::Thumb,
                jpeg(&thumb, THUMB_QUALITY)?,
                thumb.width(),
                thumb.height(),
            ),
            (
                PhotoDerivativeKind::Preview,
                jpeg(&preview, PREVIEW_QUALITY)?,
                preview.width(),
                preview.height(),
            ),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_a_preview_a_thumbnail_and_a_hash() {
        let picture = DynamicImage::ImageRgb8(image::RgbImage::from_fn(3000, 2000, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        }));
        let made = render(picture).expect("rendered");
        assert!(!made.thumbhash.is_empty() && made.thumbhash.len() < 40);
        let sizes: Vec<_> = made.files.iter().map(|(k, _, w, h)| (*k, *w, *h)).collect();
        assert_eq!(
            sizes,
            vec![
                (PhotoDerivativeKind::Thumb, 640, 427),
                (PhotoDerivativeKind::Preview, 2048, 1365),
            ]
        );
        for (_, jpeg, _, _) in &made.files {
            assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
        }
    }

    #[test]
    fn leaves_small_pictures_their_size() {
        let picture = DynamicImage::ImageRgb8(image::RgbImage::new(300, 200));
        let made = render(picture).expect("rendered");
        assert!(made.files.iter().all(|(_, _, w, h)| (*w, *h) == (300, 200)));
    }
}
