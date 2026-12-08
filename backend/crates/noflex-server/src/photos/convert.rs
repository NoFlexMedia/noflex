// SPDX-License-Identifier: AGPL-3.0-only

//! Converting a library's files after its owner changes whether they're
//! encrypted on disk: each photo's files are written again in the new form
//! at fresh paths, read back and checked, and put in place of the old ones
//! in one transaction that checks they haven't changed meanwhile; only then
//! are the old ones queued for removal. So a stop at any point leaves every
//! photo readable, and the next run carries on from what's left: the store
//! knows which files are kept otherwise than the library says by their
//! names alone. Once nothing is sealed under a library's data key any more,
//! the key goes too.
//!
//! The Locked Folder is left alone: its files are sealed under its own key
//! whatever the library says.

use std::{collections::HashSet, io::Read as _, path::PathBuf, sync::Arc, time::Duration};

use noflex_core::{LibraryId, WorkId};
use noflex_graphql::PhotoConversionWake;
use noflex_plugin_host::{
    BackgroundGate, BackgroundStep, BackgroundTaskHandle, BackgroundTaskKind, PressureHandle,
    RunGuard, pressure::Resource,
};
use noflex_storage::{PhotoAsset, ResealedFile, StorageError};
use sha2::{Digest as _, Sha256};

use super::{
    files::{FileKey, form_of},
    ingest::{Ingest, IngestError},
    locked::reseal_plan,
};

/// Assets taken from the queue at a time.
const BATCH: u32 = 16;
/// Times a library is gone over in one run while photos change under it.
const PASSES: u32 = 3;

#[derive(Debug, thiserror::Error)]
pub enum ConvertError {
    #[error(transparent)]
    Ingest(#[from] IngestError),
    #[error("{0} read back differently from what was written")]
    Mismatch(String),
}

impl ConvertError {
    /// Whether the photo or the library changed while it was written, so
    /// it's worth trying again.
    fn raced(&self) -> bool {
        matches!(
            self,
            Self::Ingest(IngestError::Storage(StorageError::Conflict(_)))
        )
    }
}

impl From<StorageError> for ConvertError {
    fn from(error: StorageError) -> Self {
        Self::Ingest(error.into())
    }
}

impl From<std::io::Error> for ConvertError {
    fn from(error: std::io::Error) -> Self {
        Self::Ingest(error.into())
    }
}

/// Converts libraries' files in the background, woken when an owner
/// changes the setting and as uploads land.
pub struct Converter {
    ingest: Arc<Ingest>,
    wake: PhotoConversionWake,
    pressure: PressureHandle,
    task: BackgroundTaskHandle,
    events: Option<Arc<noflex_graphql::PhotoEventsBus>>,
}

/// How a run went.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Converted {
    /// Photos whose files were written again.
    pub assets: usize,
    /// Photos that couldn't be, left as they were.
    pub failed: usize,
    /// Whether a library still waits on uploads or imports that will land
    /// in the form it's leaving.
    pub waiting: bool,
}

impl Converter {
    pub fn new(ingest: Arc<Ingest>, wake: PhotoConversionWake) -> Self {
        Self {
            ingest,
            wake,
            pressure: PressureHandle::unmonitored(),
            task: BackgroundTaskHandle::unlisted(BackgroundTaskKind::PhotoEncryption),
            events: None,
        }
    }

    /// Hold back between photos while the host is under pressure.
    pub fn with_pressure(mut self, pressure: PressureHandle) -> Self {
        self.pressure = pressure;
        self
    }

    pub fn with_task(mut self, task: BackgroundTaskHandle) -> Self {
        self.task = task;
        self
    }

    pub fn with_events(mut self, events: Arc<noflex_graphql::PhotoEventsBus>) -> Self {
        self.events = Some(events);
        self
    }

    pub fn spawn(self: Arc<Self>) {
        tokio::spawn(async move {
            let mut landed = self.ingest.landed();
            let mut gate = self.pressure.gate(&[Resource::Cpu, Resource::Disk]);
            loop {
                let run = self.task.start();
                let converted = self.run_with(Some((&run, &mut gate)), None).await;
                drop(run);
                // Something that lands in the old form is converted when it
                // does; otherwise only a change of setting brings work.
                let landing = async {
                    if converted.waiting {
                        let _ = landed.changed().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                };
                tokio::select! {
                    () = self.wake.woken() => {}
                    () = landing => {}
                    () = tokio::time::sleep(Duration::from_secs(60 * 60)) => {}
                }
            }
        });
    }

    /// Convert what's to convert, at most `limit` photos of it.
    pub async fn run_once(&self, limit: Option<usize>) -> Converted {
        self.run_with(None, limit).await
    }

    async fn run_with(
        &self,
        mut gated: Option<(&RunGuard<'_>, &mut BackgroundGate)>,
        mut limit: Option<usize>,
    ) -> Converted {
        let mut converted = Converted::default();
        let libraries = match self.ingest.storage().photo_libraries_to_convert().await {
            Ok(libraries) => libraries,
            Err(error) => {
                tracing::warn!(%error, "photos: listing libraries to convert failed");
                return converted;
            }
        };
        if let (Some((run, _)), false) = (gated.as_ref(), libraries.is_empty()) {
            run.step(BackgroundStep::ConvertingPhotos, None);
        }
        for library in libraries {
            let gated = gated.as_mut().map(|(run, gate)| (*run, &mut **gate));
            if let Err(error) = self
                .convert_library(library, gated, &mut limit, &mut converted)
                .await
            {
                tracing::warn!(%library, %error, "photos: converting a library failed");
            }
            if limit == Some(0) {
                break;
            }
        }
        converted
    }

    async fn convert_library(
        &self,
        library: LibraryId,
        mut gated: Option<(&RunGuard<'_>, &mut BackgroundGate)>,
        limit: &mut Option<usize>,
        converted: &mut Converted,
    ) -> Result<(), ConvertError> {
        let storage = self.ingest.storage();
        let mut failed: HashSet<WorkId> = HashSet::new();
        let mut key = self.ingest.library_key(library).await?;
        // A photo that changed while it was written (a picture made, the
        // setting changed again) is tried again with the key as it is now.
        for pass in 1..=PASSES {
            let mut raced: HashSet<WorkId> = HashSet::new();
            loop {
                let skip = failed.len() + raced.len();
                let take = BATCH.saturating_add(u32::try_from(skip).unwrap_or(u32::MAX));
                let batch: Vec<PhotoAsset> = storage
                    .photo_assets_to_convert(library, take)
                    .await?
                    .into_iter()
                    .filter(|asset| {
                        !failed.contains(&asset.work_id) && !raced.contains(&asset.work_id)
                    })
                    .collect();
                if batch.is_empty() {
                    break;
                }
                for asset in batch {
                    if *limit == Some(0) {
                        return Ok(());
                    }
                    if let Some((run, gate)) = gated.as_mut() {
                        run.admit(gate).await;
                    }
                    let done = self.convert_asset(&key, &asset).await;
                    if let Some((run, _)) = gated.as_ref() {
                        run.finished(done.is_ok());
                    }
                    match done {
                        Ok(()) => {
                            converted.assets += 1;
                            if let Some(events) = &self.events {
                                events.emit_conversion_changed(library);
                            }
                        }
                        Err(error) => {
                            if error.raced() && pass < PASSES {
                                tracing::debug!(work = %asset.work_id, %error, "photos: a photo changed while converting");
                                raced.insert(asset.work_id);
                            } else {
                                tracing::warn!(work = %asset.work_id, %error, "photos: converting a photo's files failed");
                                converted.failed += 1;
                                failed.insert(asset.work_id);
                            }
                        }
                    }
                    if let Some(left) = limit.as_mut() {
                        *left -= 1;
                    }
                }
            }
            if raced.is_empty() {
                break;
            }
            key = self.ingest.library_key(library).await?;
        }
        if !failed.is_empty() {
            return Ok(());
        }
        // Nothing is sealed under the key once it's released; it stays while
        // uploads or imports begun sealed are under way.
        if !key.writes().sealed() {
            self.ingest
                .keys()
                .release(library)
                .await
                .map_err(IngestError::from)?;
        }
        converted.waiting |= storage
            .photo_libraries_to_convert()
            .await?
            .contains(&library);
        if let Some(events) = &self.events {
            events.emit_conversion_changed(library);
        }
        Ok(())
    }

    /// Write `asset`'s files kept otherwise than `key` writes again as it
    /// does, check each reads back as it was, and put them in place.
    async fn convert_asset(&self, key: &FileKey, asset: &PhotoAsset) -> Result<(), ConvertError> {
        let storage = self.ingest.storage();
        let files = storage.photo_asset_files(asset.work_id).await?;
        let recorded: std::collections::HashMap<String, String> = storage
            .photo_files(asset.work_id)
            .await?
            .into_iter()
            .filter_map(|file| Some((file.path, file.checksum?)))
            .collect();
        let mut plan = Vec::new();
        let mut written = Vec::new();
        let result = async {
            for (file, file_id) in reseal_plan(&files, key.writes()) {
                if form_of(PathBuf::from(&file.from).as_path()) == key.writes() {
                    plan.push(ResealedFile {
                        to: file.from.clone(),
                        from: file.from,
                    });
                    continue;
                }
                let hash = self
                    .ingest
                    .rewrite(
                        key,
                        PathBuf::from(&file.from),
                        key,
                        PathBuf::from(&file.to),
                        file_id.clone(),
                    )
                    .await?;
                written.push(file.to.clone());
                let read_back = self.hash(key, &file.to, file_id).await?;
                let expected = recorded.get(&file.from).map(String::as_str);
                if read_back != hash || expected.is_some_and(|sum| sum != hex::encode(hash)) {
                    return Err(ConvertError::Mismatch(file.to));
                }
                plan.push(file);
            }
            storage
                .convert_photo_asset(asset.work_id, key.sealed_under(), &plan)
                .await?;
            Ok(())
        }
        .await;
        if result.is_err() {
            for path in written {
                let _ = tokio::fs::remove_file(path).await;
            }
        }
        result
    }

    /// The SHA-256 of the file at `path`'s plaintext, read in full.
    async fn hash(
        &self,
        key: &FileKey,
        path: &str,
        file_id: Vec<u8>,
    ) -> Result<[u8; 32], ConvertError> {
        let mut reader = self
            .ingest
            .open_at(key, PathBuf::from(path), file_id)
            .await?;
        let hash = tokio::task::spawn_blocking(move || {
            let mut hasher = Sha256::new();
            let mut buffer = vec![0u8; 1 << 20];
            loop {
                let n = reader.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buffer[..n]);
            }
            Ok::<_, std::io::Error>(<[u8; 32]>::from(hasher.finalize()))
        })
        .await
        .map_err(std::io::Error::other)??;
        Ok(hash)
    }
}
