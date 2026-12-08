// SPDX-License-Identifier: AGPL-3.0-only

//! The storage saver: making each photo's optimized copy, and discarding its
//! original once the grace period is over and the copy is known good.
//!
//! - A still kept optimized gets a copy in its library's format and size:
//!   a 10-bit AVIF ([`avif::optimized_still`]) or a JPEG
//!   ([`jpeg_copy::optimized_jpeg`]), upright, carrying the original's EXIF,
//!   XMP, colour profile and gain map. [`saver`] says when it keeps its
//!   original instead: a RAW, a photo already in the copy's format and
//!   size or compressed about as far, one with transparency, one too large
//!   to decode safely, and one whose copy saves too little. Why is
//!   recorded ([`Optimization::Kept`]).
//! - A video kept optimized, or a Live Photo's clip, gets a copy in AV1 or
//!   H.264, made on the processor or the graphics hardware as its library
//!   chose within what the administrator allows, only where one may stand
//!   in for it ([`video::VideoProbe::copy`]). It's kept at two thirds of
//!   the original's size or less, or, converting a codec few browsers play
//!   (HEVC) or an old one, whenever it's smaller. Every video is probed, so
//!   the stream stack can choose what to send a browser.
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
use noflex_plugin_host::{
    BackgroundGate, BackgroundStep, BackgroundTaskHandle, BackgroundTaskKind, PressureHandle,
    RunGuard, pressure::Resource,
};
use noflex_storage::{
    Optimization, PhotoAsset, PhotoFidelity, PhotoFile, PhotoFileOrigin, PhotoFileRole,
    PhotoImageFormat, PhotoKeptReason, PhotoMedia,
};
use time::OffsetDateTime;

use super::{
    avif, encode,
    files::FileKey,
    ingest::{Ingest, IngestError},
    jpeg_copy, saver,
    still::{self, Still},
    video,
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
    encoders: video::VideoEncoders,
    pressure: PressureHandle,
    task: BackgroundTaskHandle,
    deriving: Option<tokio::sync::watch::Receiver<bool>>,
}

impl Optimizer {
    pub fn new(ingest: Arc<Ingest>) -> Self {
        Self {
            ingest,
            encoders: video::VideoEncoders::software(),
            pressure: PressureHandle::unmonitored(),
            task: BackgroundTaskHandle::unlisted(BackgroundTaskKind::PhotoOptimize),
            deriving: None,
        }
    }

    /// Make video copies with `encoders`, rather than SVT-AV1 and x264
    /// alone.
    pub fn with_video_encoders(mut self, encoders: video::VideoEncoders) -> Self {
        self.encoders = encoders;
        self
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
            let mut gate = self.pressure.gate(&[Resource::Cpu, Resource::Disk]);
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
            let ok = !matches!(outcome, Optimization::Failed);
            match storage
                .record_photo_optimization(asset.work_id, key.sealed_under(), &outcome)
                .await
            {
                Ok(()) => {
                    settled += 1;
                    if let Optimization::Made(files) = &outcome {
                        self.probe_copies(&asset, &key, files).await;
                    }
                }
                // Moved into or out of the Locked Folder meanwhile, or its
                // folder reset: what was made is under a key the asset left,
                // and is made again under the new one.
                Err(noflex_storage::StorageError::Conflict(_)) => {
                    remove_made(&outcome).await;
                }
                // Taken into another asset while its copies were made, or
                // gone. Only what was just made goes: copies made before
                // may have gone with it into the asset that took it in.
                Err(noflex_storage::StorageError::NotFound) => {
                    remove_made(&outcome).await;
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
    async fn optimize(&self, asset: &PhotoAsset, key: &FileKey) -> Optimization {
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
        let mut kept = None;
        let mut failed = false;
        let cut_clip = |f: &PhotoFile| {
            f.origin == PhotoFileOrigin::Extracted && f.role == PhotoFileRole::Motion
        };
        for upload in files
            .iter()
            .filter(|f| (f.origin == PhotoFileOrigin::Upload || cut_clip(f)) && !copied(f))
        {
            let video = upload.mime.starts_with("video/");
            let mut accept = None;
            let copy = match (upload.role, asset.media) {
                (PhotoFileRole::Primary, PhotoMedia::Still) if optimized => {
                    match self.still(asset, key, upload).await {
                        Ok(Ok((copy, kept))) => {
                            accept = Some(kept);
                            Ok(copy)
                        }
                        Ok(Err(why)) => {
                            tracing::info!(work = %asset.work_id, file = %upload.media_file_id, why = why.as_str(), "photos: a still keeps its original");
                            kept = Some(why);
                            continue;
                        }
                        Err(error) => Err(error),
                    }
                }
                // A clip cut out of its still has no copy: it would replace
                // nothing.
                (PhotoFileRole::Primary, PhotoMedia::Video) | (PhotoFileRole::Motion, _)
                    if video =>
                {
                    let wanted = optimized && upload.origin == PhotoFileOrigin::Upload;
                    match self.video(asset, key, upload, wanted).await {
                        Ok(Some(copy)) => Ok(copy),
                        Ok(None) => continue,
                        Err(error) => Err(error),
                    }
                }
                _ => continue,
            };
            match copy {
                // A still's copy must be worth what re-encoding loses.
                Ok(copy)
                    if accept.is_some_and(|a| !a.keeps(copy.size_bytes, upload.size_bytes)) =>
                {
                    tracing::info!(work = %asset.work_id, file = %upload.media_file_id, copy = copy.size_bytes, original = upload.size_bytes, why = "small_saving", "photos: a still keeps its original");
                    kept = Some(PhotoKeptReason::SmallSaving);
                    let _ = tokio::fs::remove_file(&copy.path).await;
                }
                // A copy no smaller saves nothing; the upload stays as it is.
                Ok(copy) if accept.is_none() && copy.size_bytes >= upload.size_bytes => {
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
        match kept {
            Some(why) => Optimization::Kept { made, why },
            None if failed && made.is_empty() => Optimization::Failed,
            None => Optimization::Made(made),
        }
    }

    /// The still `upload`'s copy in its library's format and size, or why
    /// its original is kept instead.
    async fn still(
        &self,
        asset: &PhotoAsset,
        key: &FileKey,
        upload: &PhotoFile,
    ) -> Result<Result<(PhotoFile, saver::Accept), PhotoKeptReason>, OptimizeError> {
        let library = self
            .ingest
            .storage()
            .get_photo_library(asset.library_id)
            .await?
            .ok_or(noflex_storage::StorageError::NotFound)?;
        let settings = saver::Settings::of(&library);
        let accept = match saver::plan(asset, upload, settings) {
            saver::Plan::Keep(why) => return Ok(Err(why)),
            saver::Plan::Copy(accept) => accept,
        };
        let still = Still::open(&self.ingest, key, upload).await?;
        let pixels = asset
            .width
            .zip(asset.height)
            .map(|(w, h)| u64::from(w) * u64::from(h));
        let copy_pixels = pixels.map(|p| settings.max_pixels.map_or(p, |max| p.min(max)));
        let _budget = still::admit(still::copy_cost(
            still.len,
            pixels,
            copy_pixels,
            settings.format,
        ))
        .await;
        // Neither copy keeps transparency.
        if saver::may_be_transparent(&upload.mime)
            && encode::has_transparency(self.ingest.ffmpeg(), still.input(&[]).await?).await?
        {
            return Ok(Err(PhotoKeptReason::Transparent));
        }
        let shown = shown_size(asset);
        let mut copy = self
            .encode_still(&still, shown, settings, saver::Quality::Shipped)
            .await?;
        // A conversion that comes out much larger is made again at the
        // quality its original was compressed to, near enough.
        if matches!(accept, saver::Accept::NotMuchLarger(_))
            && !accept.keeps(copy.bytes.len() as u64, upload.size_bytes)
        {
            tracing::info!(work = %asset.work_id, file = %upload.media_file_id, copy = copy.bytes.len(), original = upload.size_bytes, "photos: a converted still is made again at a lower quality");
            copy = self
                .encode_still(&still, shown, settings, saver::Quality::Converted)
                .await?;
        }
        let (width, height, bytes) = (copy.width, copy.height, copy.bytes);
        let id = MediaFileId::new();
        let path = self.ingest.made_path(
            asset.library_id,
            asset.work_id,
            &format!("optimized-{id}.{}", settings.format.extension()),
            key.writes(),
        );
        let size_bytes = bytes.len() as u64;
        self.ingest
            .store(key, path.clone(), super::ingest::media_file_id(id), bytes)
            .await?;
        let copy = copy_of(
            upload,
            id,
            settings.format.mime(),
            (width, height),
            size_bytes,
            path,
        );
        Ok(Ok((copy, accept)))
    }

    /// `still`'s copy as `settings` and `quality` say.
    async fn encode_still(
        &self,
        still: &Still,
        shown: Option<(u32, u32)>,
        settings: saver::Settings,
        quality: saver::Quality,
    ) -> Result<avif::Copy, OptimizeError> {
        let ffmpeg = self.ingest.ffmpeg();
        Ok(match settings.format {
            PhotoImageFormat::Avif => {
                avif::optimized_still(ffmpeg, still, shown, settings.max_pixels, quality.avif())
                    .await?
            }
            PhotoImageFormat::Jpeg => {
                jpeg_copy::optimized_jpeg(ffmpeg, still, shown, settings.max_pixels, quality.jpeg())
                    .await?
            }
        })
    }

    /// Probe `upload` for the stream stack, and when a copy is `wanted`,
    /// its copy if it gets one ([`video::VideoProbe::copy`]) and it comes
    /// out small enough to stand in for it.
    async fn video(
        &self,
        asset: &PhotoAsset,
        key: &FileKey,
        upload: &PhotoFile,
        wanted: bool,
    ) -> Result<Option<PhotoFile>, OptimizeError> {
        let lease = self.ingest.lend(key, upload).await?;
        let probe = video::probe_video(self.ingest.ffprobe(), &lease).await?;
        self.keep_probe(asset, upload.media_file_id, &probe).await;
        if !wanted {
            return Ok(None);
        }
        let Some(encoder) = self.video_encoder(asset).await? else {
            tracing::info!(work = %asset.work_id, file = %upload.media_file_id, "photos: a video keeps its original, as its library keeps videos' originals");
            return Ok(None);
        };
        let plan = probe.copy(encoder.codec());
        if let video::CopyPlan::Keep(why) = plan {
            tracing::info!(work = %asset.work_id, file = %upload.media_file_id, why, "photos: a video keeps its original, uncopied");
            return Ok(None);
        }
        let shape = probe.shape;
        let id = MediaFileId::new();
        let path = self.ingest.made_path(
            asset.library_id,
            asset.work_id,
            &format!("optimized-{id}.mp4"),
            key.writes(),
        );
        let dir = path
            .parent()
            .ok_or_else(|| std::io::Error::other("no folder"))?
            .to_path_buf();
        tokio::fs::create_dir_all(&dir).await?;
        let temp = key.place(dir.join(format!(".{}.tmp", uuid::Uuid::now_v7())));
        let mut writer = key.create(&temp, id.into_uuid().as_bytes())?;
        let mut size_bytes = 0u64;
        let encoded = video::video_copy(
            self.ingest.ffmpeg(),
            &lease,
            &probe,
            &encoder,
            plan,
            |chunk| {
                size_bytes += chunk.len() as u64;
                writer.write_all(chunk)
            },
        )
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
        if !plan.keeps(size_bytes, upload.size_bytes) {
            tracing::info!(work = %asset.work_id, file = %upload.media_file_id, size_bytes, "photos: a video's copy came out too large to stand in, so the original is kept");
            let _ = tokio::fs::remove_file(&path).await;
            return Ok(None);
        }
        let copy = copy_of(
            upload,
            id,
            "video/mp4",
            (shape.width, shape.height),
            size_bytes,
            path,
        );
        Ok(Some(copy))
    }

    /// What makes `asset`'s video copies, as its library chose within the
    /// administrator's policy; `None` when its videos keep their originals.
    async fn video_encoder(
        &self,
        asset: &PhotoAsset,
    ) -> Result<Option<video::CopyEncoder>, OptimizeError> {
        let storage = self.ingest.storage();
        let library = storage
            .get_photo_library(asset.library_id)
            .await?
            .ok_or(noflex_storage::StorageError::NotFound)?;
        let policy = storage.photo_video_policy().await?;
        let (encoding, effort) =
            self.encoders
                .summary()
                .resolve(&policy, library.video_encoding, library.video_effort);
        Ok(self.encoders.encoder(encoding, effort))
    }

    /// Keep what the video copies among `files` were probed as.
    async fn probe_copies(&self, asset: &PhotoAsset, key: &FileKey, files: &[PhotoFile]) {
        for file in files.iter().filter(|f| f.mime.starts_with("video/")) {
            let probed = match self.ingest.lend(key, file).await {
                Ok(lease) => video::probe_video(self.ingest.ffprobe(), &lease)
                    .await
                    .map_err(|e| e.to_string()),
                Err(error) => Err(error.to_string()),
            };
            match probed {
                Ok(probe) => self.keep_probe(asset, file.media_file_id, &probe).await,
                Err(error) => {
                    tracing::warn!(work = %asset.work_id, %error, "photos: probing a video's copy failed");
                }
            }
        }
    }

    /// Keep what `file` was probed as, for browsers to be asked whether
    /// they play it. Losing it costs only that.
    async fn keep_probe(&self, asset: &PhotoAsset, file: MediaFileId, probe: &video::VideoProbe) {
        if let Err(error) = self
            .ingest
            .storage()
            .record_photo_file_probe(file, &probe.stored())
            .await
        {
            tracing::warn!(work = %asset.work_id, %error, "photos: keeping a video's probe failed");
        }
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
            f.origin == PhotoFileOrigin::Optimized
                && f.source_id.is_some()
                && !f.verified
                && stands_in(f, &files)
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
        key: &FileKey,
        copy: &PhotoFile,
    ) -> Result<(), OptimizeError> {
        let expected = copy.width.zip(copy.height);
        let size = if copy.mime.starts_with("image/") {
            let still = Still::open(&self.ingest, key, copy).await?;
            let size = if copy.mime == "image/avif" {
                still
                    .read_with(noflex_photos::Embedded::primary_size_from)
                    .await?
                    .ok_or_else(|| OptimizeError::Mismatch("the AVIF has no size".into()))?
            } else {
                // A JPEG that decodes to as many pixels as it was made with
                // is that size: decoding fails on a short or broken one.
                expected.ok_or_else(|| OptimizeError::Mismatch("a copy of no size".into()))?
            };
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
            let probe = video::probe_video(self.ingest.ffprobe(), &lease).await?;
            video::decodes(self.ingest.ffmpeg(), &lease).await?;
            (probe.shape.width, probe.shape.height)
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

/// Remove the files `outcome` made, which weren't recorded.
async fn remove_made(outcome: &Optimization) {
    if let Optimization::Made(files) | Optimization::Kept { made: files, .. } = outcome {
        for file in files {
            let _ = tokio::fs::remove_file(&file.path).await;
        }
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

/// Whether `copy` stands in for the upload it was made from, which then
/// goes: a still's always, a video's only when it's smaller, as the store
/// judges it too (`replaces!` in its `photo_saver.rs`). A video's copy is
/// kept only once [`video::CopyPlan::keeps`] it, which may ask for more.
fn stands_in(copy: &PhotoFile, files: &[PhotoFile]) -> bool {
    !copy.mime.starts_with("video/")
        || files
            .iter()
            .find(|u| Some(u.media_file_id) == copy.source_id)
            .is_some_and(|u| copy.size_bytes < u.size_bytes)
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
