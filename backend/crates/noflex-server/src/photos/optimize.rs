// SPDX-License-Identifier: AGPL-3.0-only

//! The storage saver: making each photo's optimized copy, and discarding its
//! original once the grace period is over and the copy is known good.
//!
//! - A still kept optimized gets a 10-bit AVIF ([`avif::optimized_still`]),
//!   upright, carrying the original's EXIF, XMP, colour profile and gain
//!   map. One too large to decode safely ([`still::optimizable`]) keeps
//!   its original.
//! - Every video gets an AV1 copy, which is also what browsers play, and so
//!   does every motion clip, a Live Photo's or one cut out of a motion
//!   photo, whose HEVC browsers mostly can't. A clip cut out of its still
//!   keeps its copy whatever its size, as that replaces nothing.
//! - Once an asset's `original_discard_at` passes, each copy is decoded
//!   whole and its size checked before the upload it stands for goes.
//! - An original goes only when its copies keep the whole capture: an
//!   animation keeps its original, and so does a photo whose clip or frames
//!   haven't been cut out of it yet.
//!
//! A locked photo's files are sealed under its Locked Folder's key, so it's
//! optimized, and its original discarded, only while its owner has the
//! folder open; until then it waits.

use std::{io::Write as _, sync::Arc, time::Duration};

use noflex_core::MediaFileId;
use noflex_crypto::SecretKey;
use noflex_plugin_host::{
    BackgroundGate, BackgroundStep, BackgroundTaskHandle, BackgroundTaskKind, PressureHandle,
    RunGuard,
};
use noflex_storage::{
    Optimization, PhotoAsset, PhotoFidelity, PhotoFile, PhotoFileOrigin, PhotoFileRole, PhotoMedia,
};
use time::OffsetDateTime;

use super::{
    avif, encode,
    ingest::{Ingest, IngestError, sealed_under},
    still::{self, Still},
};

/// Assets taken from the queue at a time.
const BATCH: u32 = 4;

#[derive(Debug, thiserror::Error)]
pub enum OptimizeError {
    #[error(transparent)]
    Encode(#[from] encode::EncodeError),
    #[error(transparent)]
    Ingest(#[from] IngestError),
    #[error("the copy doesn't match its original: {0}")]
    Mismatch(String),
}

impl From<std::io::Error> for OptimizeError {
    fn from(error: std::io::Error) -> Self {
        Self::Ingest(error.into())
    }
}

impl From<noflex_storage::StorageError> for OptimizeError {
    fn from(error: noflex_storage::StorageError) -> Self {
        Self::Ingest(error.into())
    }
}

/// Makes optimized copies and discards originals, in the background.
pub struct Optimizer {
    ingest: Arc<Ingest>,
    pressure: PressureHandle,
    task: BackgroundTaskHandle,
    deriving: Option<tokio::sync::watch::Receiver<bool>>,
}

impl Optimizer {
    pub fn new(ingest: Arc<Ingest>) -> Self {
        Self {
            ingest,
            pressure: PressureHandle::unmonitored(),
            task: BackgroundTaskHandle::unlisted(BackgroundTaskKind::PhotoOptimize),
            deriving: None,
        }
    }

    /// Hold back between assets while the host is under pressure.
    pub fn with_pressure(mut self, pressure: PressureHandle) -> Self {
        self.pressure = pressure;
        self
    }

    pub fn with_task(mut self, task: BackgroundTaskHandle) -> Self {
        self.task = task;
        self
    }

    /// Wait while `deriving` says new uploads' pictures are being made.
    pub fn after(mut self, deriving: tokio::sync::watch::Receiver<bool>) -> Self {
        self.deriving = Some(deriving);
        self
    }

    pub fn spawn(self: Arc<Self>) {
        tokio::spawn(async move {
            let mut landed = self.ingest.landed();
            let mut gate = self.pressure.gate();
            loop {
                let run = self.task.start();
                let made = self.optimize_with(Some((&run, &mut gate))).await;
                // An indexed look at what's due; only due assets cost more.
                self.discard_with(OffsetDateTime::now_utc(), Some((&run, &mut gate)))
                    .await;
                drop(run);
                if made == 0 {
                    let _ = tokio::time::timeout(Duration::from_secs(600), landed.changed()).await;
                }
            }
        });
    }

    /// Make one batch's copies, returning how many assets it settled.
    pub async fn optimize_once(&self) -> usize {
        self.optimize_with(None).await
    }

    /// Discard the originals due by `now` whose copies prove good, returning
    /// how many files went.
    pub async fn discard_due(&self, now: OffsetDateTime) -> usize {
        self.discard_with(now, None).await
    }

    async fn wait_for_pictures(&self) {
        if let Some(mut deriving) = self.deriving.clone() {
            while *deriving.borrow_and_update() {
                if deriving.changed().await.is_err() {
                    return;
                }
            }
        }
    }

    async fn optimize_with(
        &self,
        mut gated: Option<(&RunGuard<'_>, &mut BackgroundGate)>,
    ) -> usize {
        let storage = self.ingest.storage().clone();
        let open = self.ingest.unlocks().libraries();
        let batch = match storage.photo_assets_to_optimize(BATCH, &open).await {
            Ok(batch) => batch,
            Err(error) => {
                tracing::warn!(%error, "photos: listing what to optimize failed");
                return 0;
            }
        };
        if let (Some((run, _)), false) = (gated.as_ref(), batch.is_empty()) {
            run.step(BackgroundStep::PhotoOptimizing, None);
        }
        let mut settled = 0;
        for asset in batch {
            self.wait_for_pictures().await;
            if let Some((run, gate)) = gated.as_mut() {
                run.admit(gate).await;
            }
            let key = match self.ingest.work_key(&asset).await {
                Ok(Some(key)) => key,
                // Its Locked Folder shut since it was listed.
                Ok(None) => continue,
                Err(error) => {
                    tracing::warn!(work = %asset.work_id, %error, "photos: no key for copies");
                    continue;
                }
            };
            let outcome = self.optimize(&asset, &key).await;
            let ok = matches!(outcome, Optimization::Made(_));
            match storage
                .record_photo_optimization(
                    asset.work_id,
                    sealed_under(asset.locked, &key),
                    &outcome,
                )
                .await
            {
                Ok(()) => settled += 1,
                // Moved into or out of the Locked Folder meanwhile, or its
                // folder reset: what was made is under a key the asset left,
                // and is made again under the new one.
                Err(noflex_storage::StorageError::Conflict(_)) => {
                    if let Optimization::Made(files) = &outcome {
                        for file in files {
                            let _ = tokio::fs::remove_file(&file.path).await;
                        }
                    }
                }
                // Taken into another asset while its copies were made, or
                // gone. Only what was just made goes: copies made before
                // may have gone with it into the asset that took it in.
                Err(noflex_storage::StorageError::NotFound) => {
                    if let Optimization::Made(files) = &outcome {
                        for file in files {
                            let _ = tokio::fs::remove_file(&file.path).await;
                        }
                    }
                }
                Err(error) => {
                    tracing::warn!(work = %asset.work_id, %error, "photos: recording a copy failed");
                }
            }
            if let Some((run, _)) = gated.as_ref() {
                run.finished(ok);
            }
        }
        settled
    }

    /// Make whatever copies `asset` lacks.
    async fn optimize(&self, asset: &PhotoAsset, key: &SecretKey) -> Optimization {
        let files = match self.ingest.storage().photo_files(asset.work_id).await {
            Ok(files) => files,
            Err(error) => {
                tracing::warn!(work = %asset.work_id, %error, "photos: listing files failed");
                return Optimization::Failed;
            }
        };
        let copied = |upload: &PhotoFile| {
            files.iter().any(|f| {
                f.origin == PhotoFileOrigin::Optimized && f.source_id == Some(upload.media_file_id)
            })
        };
        let optimized = asset.fidelity == PhotoFidelity::Optimized;
        let mut made = Vec::new();
        let mut failed = false;
        let cut_clip = |f: &PhotoFile| {
            f.origin == PhotoFileOrigin::Extracted && f.role == PhotoFileRole::Motion
        };
        for upload in files
            .iter()
            .filter(|f| (f.origin == PhotoFileOrigin::Upload || cut_clip(f)) && !copied(f))
        {
            let video = upload.mime.starts_with("video/");
            let copy = match (upload.role, asset.media) {
                // A RAW's sensor data has no copy ffmpeg could make: it reads
                // only the thumbnail in front of it. An animation's copy
                // would be its first frame alone, and one whose parts
                // couldn't all be read would leave them behind.
                (PhotoFileRole::Primary, PhotoMedia::Still)
                    if optimized
                        && !asset.is_animated
                        && !asset.parts_unread
                        && !noflex_photos::formats::is_raw(&upload.mime) =>
                {
                    if !still::optimizable(asset, upload) {
                        tracing::info!(work = %asset.work_id, file = %upload.media_file_id, "photos: a still too large to decode safely keeps its original");
                        continue;
                    }
                    self.still(asset, key, upload).await
                }
                (PhotoFileRole::Primary, PhotoMedia::Video) => self.video(asset, key, upload).await,
                (PhotoFileRole::Motion, _) if video => self.video(asset, key, upload).await,
                _ => continue,
            };
            match copy {
                // A copy no smaller saves nothing; the upload stays as it is.
                Ok(copy) if copy.size_bytes >= upload.size_bytes && !cut_clip(upload) => {
                    tracing::info!(work = %asset.work_id, file = %upload.media_file_id, "photos: an optimized copy came out larger, so the original is kept");
                    let _ = tokio::fs::remove_file(&copy.path).await;
                }
                Ok(copy) => made.push(copy),
                Err(error) => {
                    tracing::warn!(work = %asset.work_id, file = %upload.media_file_id, %error, "photos: making an optimized copy failed");
                    failed = true;
                }
            }
        }
        if failed && made.is_empty() {
            Optimization::Failed
        } else {
            Optimization::Made(made)
        }
    }

    async fn still(
        &self,
        asset: &PhotoAsset,
        key: &SecretKey,
        upload: &PhotoFile,
    ) -> Result<PhotoFile, OptimizeError> {
        let still = Still::open(&self.ingest, key, upload).await?;
        let pixels = asset
            .width
            .zip(asset.height)
            .map(|(w, h)| u64::from(w) * u64::from(h));
        let _budget =
            still::admit(still::decode_cost(still.len, pixels).max(u64::from(still::ENCODE_MB)))
                .await;
        let copy = avif::optimized_still(self.ingest.ffmpeg(), &still, shown_size(asset)).await?;
        let (width, height, avif) = (copy.width, copy.height, copy.bytes);
        let id = MediaFileId::new();
        let path = self.ingest.made_path(
            asset.library_id,
            asset.work_id,
            &format!("optimized-{id}"),
            asset.locked,
        );
        let size_bytes = avif.len() as u64;
        self.ingest
            .seal(key, path.clone(), super::ingest::media_file_id(id), avif)
            .await?;
        Ok(copy_of(
            upload,
            id,
            "image/avif",
            (width, height),
            size_bytes,
            path,
        ))
    }

    async fn video(
        &self,
        asset: &PhotoAsset,
        key: &SecretKey,
        upload: &PhotoFile,
    ) -> Result<PhotoFile, OptimizeError> {
        let lease = self.ingest.lend(key, upload).await?;
        let shape = encode::probe_video(self.ingest.ffprobe(), &lease).await?;
        let id = MediaFileId::new();
        let path = self.ingest.made_path(
            asset.library_id,
            asset.work_id,
            &format!("optimized-{id}"),
            asset.locked,
        );
        let dir = path
            .parent()
            .ok_or_else(|| std::io::Error::other("no folder"))?
            .to_path_buf();
        tokio::fs::create_dir_all(&dir).await?;
        let temp = dir.join(format!(".{}.tmp", uuid::Uuid::now_v7()));

        let file = std::fs::File::create(&temp)?;
        let mut writer =
            noflex_crypto::EncryptingWriter::new(key, id.into_uuid().as_bytes(), file)?;
        let mut size_bytes = 0u64;
        let encoded = encode::video_av1(self.ingest.ffmpeg(), &lease, |chunk| {
            size_bytes += chunk.len() as u64;
            writer.write_all(chunk)
        })
        .await;
        let finished = encoded.map_err(OptimizeError::from).and_then(|()| {
            writer.finish()?.sync_all()?;
            std::fs::rename(&temp, &path)?;
            Ok(())
        });
        if let Err(error) = finished {
            let _ = std::fs::remove_file(&temp);
            return Err(error);
        }
        Ok(copy_of(
            upload,
            id,
            "video/mp4",
            (shape.width, shape.height),
            size_bytes,
            path,
        ))
    }

    async fn discard_with(
        &self,
        now: OffsetDateTime,
        mut gated: Option<(&RunGuard<'_>, &mut BackgroundGate)>,
    ) -> usize {
        let storage = self.ingest.storage().clone();
        let open = self.ingest.unlocks().libraries();
        let due = match storage.photo_originals_due(now, 64, &open).await {
            Ok(due) => due,
            Err(error) => {
                tracing::warn!(%error, "photos: listing originals due to go failed");
                return 0;
            }
        };
        if let (Some((run, _)), false) = (gated.as_ref(), due.is_empty()) {
            run.step(
                BackgroundStep::PhotoDiscarding,
                u32::try_from(due.len()).ok(),
            );
        }
        let mut gone_count = 0;
        for asset in due {
            if let Some((run, gate)) = gated.as_mut() {
                run.admit(gate).await;
            }
            let ok = match self.discard(&asset, now).await {
                Ok(gone) => {
                    gone_count += gone;
                    true
                }
                Err(error) => {
                    tracing::warn!(work = %asset.work_id, %error, "photos: an original stays: its copy didn't check out");
                    false
                }
            };
            if let Some((run, _)) = gated.as_ref() {
                run.finished(ok);
            }
        }
        gone_count
    }

    async fn discard(
        &self,
        asset: &PhotoAsset,
        now: OffsetDateTime,
    ) -> Result<usize, OptimizeError> {
        let storage = self.ingest.storage();
        // Its Locked Folder shut since it was listed: it waits.
        let Some(key) = self.ingest.work_key(asset).await? else {
            return Ok(0);
        };
        let files = storage.photo_files(asset.work_id).await?;
        for copy in files.iter().filter(|f| {
            f.origin == PhotoFileOrigin::Optimized && f.source_id.is_some() && !f.verified
        }) {
            self.verify(asset, &key, copy).await?;
            storage.mark_photo_file_verified(copy.media_file_id).await?;
        }
        let gone = storage.discard_photo_originals(asset.work_id, now).await?;
        for file in &gone {
            match tokio::fs::remove_file(&file.path).await {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    tracing::warn!(path = %file.path, %error, "photos: removing a discarded original failed");
                }
                _ => {}
            }
        }
        Ok(gone.len())
    }

    /// Check `copy` decodes whole at the size it was made at, the shape of
    /// what it was made from.
    async fn verify(
        &self,
        asset: &PhotoAsset,
        key: &SecretKey,
        copy: &PhotoFile,
    ) -> Result<(), OptimizeError> {
        let expected = copy.width.zip(copy.height);
        let size = if copy.mime == "image/avif" {
            let still = Still::open(&self.ingest, key, copy).await?;
            let size = still
                .read_with(noflex_photos::Embedded::primary_size_from)
                .await?
                .ok_or_else(|| OptimizeError::Mismatch("the AVIF has no size".into()))?;
            encode::decodes_whole(self.ingest.ffmpeg(), still.input(&[]).await?, size).await?;
            if let Some(shown) = shown_size(asset)
                && !same_shape(shown, size)
            {
                return Err(OptimizeError::Mismatch(format!(
                    "{}x{} from a {}x{} photo",
                    size.0, size.1, shown.0, shown.1
                )));
            }
            size
        } else {
            let lease = self.ingest.lend(key, copy).await?;
            let shape = encode::probe_video(self.ingest.ffprobe(), &lease).await?;
            encode::decodes(self.ingest.ffmpeg(), &lease).await?;
            (shape.width, shape.height)
        };
        if expected != Some(size) {
            return Err(OptimizeError::Mismatch(format!(
                "decodes at {}x{}, made at {expected:?}",
                size.0, size.1
            )));
        }
        Ok(())
    }
}

fn copy_of(
    upload: &PhotoFile,
    id: MediaFileId,
    mime: &str,
    (width, height): (u32, u32),
    size_bytes: u64,
    path: std::path::PathBuf,
) -> PhotoFile {
    PhotoFile {
        media_file_id: id,
        work_id: upload.work_id,
        role: upload.role,
        origin: PhotoFileOrigin::Optimized,
        source_id: Some(upload.media_file_id),
        mime: mime.to_string(),
        width: Some(width),
        height: Some(height),
        size_bytes,
        path: path.to_string_lossy().into_owned(),
        checksum: None,
        verified: false,
    }
}

/// A still's size as shown, orientation applied.
fn shown_size(asset: &PhotoAsset) -> Option<(u32, u32)> {
    let (w, h) = (asset.width?, asset.height?);
    Some(if (5..=8).contains(&asset.orientation) {
        (h, w)
    } else {
        (w, h)
    })
}

/// Whether two sizes are the same shape, to within a copy's rounding to
/// even sides.
fn same_shape(a: (u32, u32), b: (u32, u32)) -> bool {
    let ratio = |(w, h): (u32, u32)| f64::from(w) / f64::from(h.max(1));
    (ratio(a) / ratio(b) - 1.0).abs() < 0.01
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_keeps_its_shape_through_rounding() {
        assert!(same_shape((4032, 3024), (4618, 3464)));
        assert!(same_shape((3025, 4033), (3024, 4032)));
        assert!(
            !same_shape((4032, 3024), (3024, 4032)),
            "turned, not the same shape"
        );
    }
}
