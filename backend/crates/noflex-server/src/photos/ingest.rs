// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    io::Read as _,
    path::{Path, PathBuf},
    sync::Arc,
};

use noflex_core::{EditionId, LibraryId, MediaFileId, MetadataStatus, UserId, WorkId, WorkKind};
use noflex_crypto::{DecryptingReader, SecretKey};
use noflex_photos::{CaptureTime, formats::MediaKind};
use noflex_storage::{
    Edition, MediaFile, NewPhotoAsset, PhotoAsset, PhotoDerivativeKind, PhotoFidelity,
    PhotoLocation, PhotoMedia, PhotoPolicy, PhotoUpload, Storage, StorageError, Work,
};
use sha2::{Digest as _, Sha256};
use time::{OffsetDateTime, UtcOffset};

use super::{
    keys::{PhotoKeyError, PhotoKeys},
    unlocks::Unlocks,
};

/// Stills up to this size are read whole for their metadata; past it a
/// "still" is something no camera makes, and is kept without.
const MAX_METADATA_BYTES: u64 = 256 << 20;

/// The widest offset from UTC anywhere uses.
const MAX_OFFSET_MINUTES: i64 = 14 * 60;

#[derive(Debug, thiserror::Error)]
pub enum IngestError {
    #[error("the upload is gone")]
    NotFound,
    #[error("the file isn't a kind of photo or video a library takes")]
    UnknownFormat,
    #[error("what arrived isn't what was declared")]
    ChecksumMismatch,
    #[error("the library already has this")]
    Duplicate,
    /// It's in the Locked Folder, which isn't unlocked.
    #[error("the Locked Folder isn't unlocked")]
    Locked,
    #[error(transparent)]
    Keys(#[from] PhotoKeyError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Where Photos libraries keep their files, and how an upload becomes one.
pub struct Ingest {
    storage: Arc<dyn Storage>,
    keys: Arc<PhotoKeys>,
    root: PathBuf,
    landed: Arc<tokio::sync::Notify>,
    unlocks: Arc<Unlocks>,
}

impl std::fmt::Debug for Ingest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ingest")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl Ingest {
    pub fn new(storage: Arc<dyn Storage>, keys: Arc<PhotoKeys>, root: PathBuf) -> Self {
        Self {
            storage,
            keys,
            root,
            landed: Arc::new(tokio::sync::Notify::new()),
            unlocks: Arc::default(),
        }
    }

    /// The Locked Folders open now.
    pub fn unlocks(&self) -> &Arc<Unlocks> {
        &self.unlocks
    }

    pub fn keys(&self) -> &Arc<PhotoKeys> {
        &self.keys
    }

    /// The key `asset`'s files are sealed under, as `user` in `session` may
    /// open them: its library's, or for a locked asset its Locked Folder's
    /// while that session has it unlocked.
    ///
    /// # Errors
    /// [`IngestError::Locked`] for a locked asset without an unlock.
    pub async fn asset_key(
        &self,
        asset: &PhotoAsset,
        user: noflex_core::UserId,
        session: Option<noflex_core::SessionId>,
    ) -> Result<SecretKey, IngestError> {
        if asset.locked {
            return self
                .unlocks
                .key(user, session, asset.library_id)
                .ok_or(IngestError::Locked);
        }
        Ok(self.keys.data_key(asset.library_id).await?)
    }

    /// Notified each time an upload lands, for whatever processes new
    /// assets.
    pub fn landed(&self) -> Arc<tokio::sync::Notify> {
        self.landed.clone()
    }

    pub fn storage(&self) -> &Arc<dyn Storage> {
        &self.storage
    }

    pub async fn data_key(&self, library: LibraryId) -> Result<SecretKey, PhotoKeyError> {
        self.keys.data_key(library).await
    }

    /// Where a Takeout archive is sealed while an import reads it.
    pub fn import_path(&self, import: noflex_core::PhotoImportId, position: u32) -> PathBuf {
        self.root
            .join(".imports")
            .join(format!("{import}-{position}"))
    }

    /// Where an upload's sealed bytes gather until it lands. Under the
    /// photos folder, so landing is a rename.
    pub fn upload_path(&self, upload: MediaFileId) -> PathBuf {
        self.root.join(".uploads").join(upload.to_string())
    }

    fn asset_path(&self, library: LibraryId, year: i32, file: MediaFileId) -> PathBuf {
        self.root
            .join(library.to_string())
            .join(year.to_string())
            .join(file.to_string())
    }

    /// Forget `upload` and whatever of it arrived.
    pub async fn abandon(&self, upload: MediaFileId) -> Result<(), IngestError> {
        self.storage.delete_photo_upload(upload).await?;
        match tokio::fs::remove_file(self.upload_path(upload)).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    /// Remove sealed upload files no upload owns any more: an account or
    /// library deleted mid-upload takes the row and leaves the file. Files
    /// touched in the last hour are left, in case their row is being made.
    pub async fn remove_orphaned_uploads(&self) -> Result<(), IngestError> {
        let mut entries = match tokio::fs::read_dir(self.root.join(".uploads")).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let settled = std::time::SystemTime::now() - std::time::Duration::from_secs(60 * 60);
        while let Some(entry) = entries.next_entry().await? {
            let Some(id) = entry
                .file_name()
                .to_str()
                .and_then(|name| uuid::Uuid::parse_str(name).ok())
                .map(MediaFileId::from_uuid)
            else {
                continue;
            };
            let old = entry.metadata().await?.modified()? < settled;
            if old && self.storage.get_photo_upload(id).await?.is_none() {
                tokio::fs::remove_file(entry.path()).await?;
            }
        }
        Ok(())
    }

    /// Land `upload`, whose bytes have all arrived and are sealed in
    /// [`upload_path`](Self::upload_path): check they're what was declared,
    /// read what they say, move them into the library and record the asset.
    ///
    /// # Errors
    /// A file that isn't what was declared is abandoned
    /// ([`IngestError::ChecksumMismatch`]); so is one the library got
    /// meanwhile ([`IngestError::Duplicate`]).
    pub async fn land(&self, upload: &PhotoUpload, key: &SecretKey) -> Result<WorkId, IngestError> {
        let format = noflex_photos::formats::format_of(&upload.file_name)
            .ok_or(IngestError::UnknownFormat)?;
        let key = key.clone();
        let temp = self.upload_path(upload.id);
        let still = format.kind == MediaKind::Still;
        let (checksum, metadata) = {
            let temp = temp.clone();
            let id = upload.id;
            tokio::task::spawn_blocking(move || read_sealed(&temp, &key, id, still))
                .await
                .map_err(std::io::Error::other)??
        };
        if checksum != upload.checksum {
            self.abandon(upload.id).await?;
            return Err(IngestError::ChecksumMismatch);
        }
        let library = self
            .storage
            .get_photo_library(upload.library_id)
            .await?
            .ok_or(IngestError::NotFound)?;
        let policy = self
            .storage
            .get_photo_policy(library.owner_id)
            .await?
            .unwrap_or_else(|| PhotoPolicy::default_for(library.owner_id));
        let fidelity = if policy.allow_original {
            upload.fidelity.unwrap_or(library.default_fidelity)
        } else {
            PhotoFidelity::Optimized
        };
        let now = OffsetDateTime::now_utc();
        let (taken_at, offset) =
            resolve_taken_at(metadata.taken_at, upload.taken_at_hint, upload.created_at);
        let local_year = taken_at.to_offset(offset.unwrap_or(UtcOffset::UTC)).year();
        let path = sealed_path(
            self.asset_path(upload.library_id, local_year, upload.id),
            upload.locked,
        );
        if let Some(dir) = path.parent() {
            tokio::fs::create_dir_all(dir).await?;
        }
        tokio::fs::rename(&temp, &path).await?;

        let new = build_asset(
            upload,
            library.owner_id,
            &path,
            &metadata,
            format,
            fidelity,
            taken_at,
            offset,
            now,
        );
        match self.storage.commit_photo_upload(upload.id, &new).await {
            Ok(()) => {
                self.landed.notify_one();
                Ok(new.work.id)
            }
            Err(error) => {
                let _ = tokio::fs::remove_file(&path).await;
                if matches!(error, StorageError::Conflict(_)) {
                    self.storage.delete_photo_upload(upload.id).await?;
                    return Err(IngestError::Duplicate);
                }
                Err(error.into())
            }
        }
    }

    /// Open the file of `media`, sealed under `key`, for reading as its
    /// plaintext.
    pub async fn open(
        &self,
        key: &SecretKey,
        media: &MediaFile,
    ) -> Result<DecryptingReader<std::fs::File>, IngestError> {
        self.open_sealed(key, PathBuf::from(&media.path), media_file_id(media.id))
            .await
    }

    /// Open the sealed file at `path`, named `file_id`, under `key`.
    pub async fn open_sealed(
        &self,
        key: &SecretKey,
        path: PathBuf,
        file_id: Vec<u8>,
    ) -> Result<DecryptingReader<std::fs::File>, IngestError> {
        if !path.starts_with(&self.root) {
            return Err(IngestError::NotFound);
        }
        let key = key.clone();
        tokio::task::spawn_blocking(move || {
            let file = std::fs::File::open(&path)?;
            Ok(DecryptingReader::new(&key, &file_id, file)?)
        })
        .await
        .map_err(std::io::Error::other)?
    }

    /// Where a picture made from `media` is kept, for a locked asset or
    /// not, and the id its key is derived from, which no original shares.
    pub fn derived(
        &self,
        library: LibraryId,
        media: MediaFileId,
        kind: PhotoDerivativeKind,
        locked: bool,
    ) -> (PathBuf, Vec<u8>) {
        (
            sealed_path(
                self.root
                    .join(library.to_string())
                    .join("derived")
                    .join(format!("{media}-{}", kind_name(kind))),
                locked,
            ),
            derivative_file_id(media, kind),
        )
    }

    /// Seal `bytes` under `key` to `path` as `file_id`, replacing what's
    /// there all at once.
    pub async fn seal(
        &self,
        key: &SecretKey,
        path: PathBuf,
        file_id: Vec<u8>,
        bytes: Vec<u8>,
    ) -> Result<(), IngestError> {
        let key = key.clone();
        tokio::task::spawn_blocking(move || {
            let dir = path
                .parent()
                .ok_or_else(|| std::io::Error::other("no folder"))?;
            std::fs::create_dir_all(dir)?;
            let temp = dir.join(format!(".{}.tmp", uuid::Uuid::now_v7()));
            let written = std::fs::File::create(&temp).and_then(|file| {
                let mut writer = noflex_crypto::EncryptingWriter::new(&key, &file_id, file)?;
                std::io::Write::write_all(&mut writer, &bytes)?;
                writer.finish()?.sync_all()
            });
            match written.and_then(|()| std::fs::rename(&temp, &path)) {
                Ok(()) => Ok(()),
                Err(error) => {
                    let _ = std::fs::remove_file(&temp);
                    Err(error.into())
                }
            }
        })
        .await
        .map_err(std::io::Error::other)?
    }

    /// Seal the file at `from`, under `from_key`, again at `to` under
    /// `to_key`, as the same `file_id`. The plaintext passes through memory a
    /// segment at a time and never reaches the disk; `to` appears whole or
    /// not at all, and `from` is left for the caller to remove.
    pub async fn reseal(
        &self,
        from_key: &SecretKey,
        from: PathBuf,
        to_key: &SecretKey,
        to: PathBuf,
        file_id: Vec<u8>,
    ) -> Result<(), IngestError> {
        if !from.starts_with(&self.root) || !to.starts_with(&self.root) {
            return Err(IngestError::NotFound);
        }
        let (from_key, to_key) = (from_key.clone(), to_key.clone());
        tokio::task::spawn_blocking(move || {
            let dir = to
                .parent()
                .ok_or_else(|| std::io::Error::other("no folder"))?;
            std::fs::create_dir_all(dir)?;
            let temp = dir.join(format!(".{}.tmp", uuid::Uuid::now_v7()));
            let written = std::fs::File::open(&from)
                .and_then(|source| DecryptingReader::new(&from_key, &file_id, source))
                .and_then(|mut reader| {
                    let file = std::fs::File::create(&temp)?;
                    let mut writer = noflex_crypto::EncryptingWriter::new(&to_key, &file_id, file)?;
                    std::io::copy(&mut reader, &mut writer)?;
                    writer.finish()?.sync_all()
                });
            match written.and_then(|()| std::fs::rename(&temp, &to)) {
                Ok(()) => Ok(()),
                Err(error) => {
                    let _ = std::fs::remove_file(&temp);
                    Err(error.into())
                }
            }
        })
        .await
        .map_err(std::io::Error::other)?
    }
}

/// The id a media file's key is derived from.
pub fn media_file_id(media: MediaFileId) -> Vec<u8> {
    media.into_uuid().as_bytes().to_vec()
}

fn kind_name(kind: PhotoDerivativeKind) -> &'static str {
    match kind {
        PhotoDerivativeKind::Thumb => "thumb",
        PhotoDerivativeKind::Preview => "preview",
    }
}

/// The id a picture made from `media`'s key is derived from.
pub fn derivative_file_id(media: MediaFileId, kind: PhotoDerivativeKind) -> Vec<u8> {
    format!("{media}:{}", kind_name(kind)).into_bytes()
}

/// Where a sealed file is kept for a locked asset or not: a locked one's
/// name ends `.locked`, so moving it in or out never writes over the copy
/// it leaves.
pub fn sealed_path(path: PathBuf, locked: bool) -> PathBuf {
    let text = path.to_string_lossy();
    match (locked, text.strip_suffix(LOCKED_SUFFIX)) {
        (true, None) => PathBuf::from(format!("{text}{LOCKED_SUFFIX}")),
        (false, Some(plain)) => PathBuf::from(plain),
        _ => path,
    }
}

const LOCKED_SUFFIX: &str = ".locked";

/// The SHA-256 of an upload's plaintext, as hex, and what a still says
/// about itself.
fn read_sealed(
    path: &Path,
    key: &SecretKey,
    id: MediaFileId,
    still: bool,
) -> std::io::Result<(String, noflex_photos::StillMetadata)> {
    let mut reader =
        DecryptingReader::new(key, id.into_uuid().as_bytes(), std::fs::File::open(path)?)?;
    let keep = still && reader.len() <= MAX_METADATA_BYTES;
    let mut kept = Vec::with_capacity(if keep { reader.len() as usize } else { 0 });
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
        if keep {
            kept.extend_from_slice(&buffer[..n]);
        }
    }
    let metadata = if keep {
        noflex_photos::read_still(&kept)
    } else {
        noflex_photos::StillMetadata::default()
    };
    Ok((hex::encode(hasher.finalize()), metadata))
}

/// When a photo was taken, in UTC, and the offset it was taken at, if
/// known.
///
/// The camera's own record wins. A camera that kept no offset is placed by
/// the uploading device's record of the moment, which gives the offset
/// too; failing that its wall clock is taken as UTC. With nothing from the
/// file, the device's moment, then when the upload began.
fn resolve_taken_at(
    recorded: Option<CaptureTime>,
    device: Option<OffsetDateTime>,
    fallback: OffsetDateTime,
) -> (OffsetDateTime, Option<UtcOffset>) {
    match (recorded, device) {
        (
            Some(CaptureTime {
                local,
                offset: Some(offset),
            }),
            _,
        ) => (
            local.assume_offset(offset).to_offset(UtcOffset::UTC),
            Some(offset),
        ),
        (
            Some(CaptureTime {
                local,
                offset: None,
            }),
            Some(device),
        ) => {
            let device = device.to_offset(UtcOffset::UTC);
            let minutes = (local.assume_utc() - device).whole_minutes();
            // Offsets come in quarter hours; a gap that rounds to none is a
            // clock that was wrong, not a zone.
            let rounded = (minutes as f64 / 15.0).round() as i64 * 15;
            let close = (minutes - rounded).abs() <= 2 && rounded.abs() <= MAX_OFFSET_MINUTES;
            match close
                .then(|| UtcOffset::from_whole_seconds(i32::try_from(rounded * 60).ok()?).ok())
                .flatten()
            {
                Some(offset) => (
                    local.assume_offset(offset).to_offset(UtcOffset::UTC),
                    Some(offset),
                ),
                None => (device, None),
            }
        }
        (
            Some(CaptureTime {
                local,
                offset: None,
            }),
            None,
        ) => (local.assume_utc(), None),
        (None, Some(device)) => (device.to_offset(UtcOffset::UTC), None),
        (None, None) => (fallback.to_offset(UtcOffset::UTC), None),
    }
}

#[allow(clippy::too_many_arguments)] // One record's fields, gathered once.
fn build_asset(
    upload: &PhotoUpload,
    owner: UserId,
    path: &Path,
    metadata: &noflex_photos::StillMetadata,
    format: noflex_photos::formats::Format,
    fidelity: PhotoFidelity,
    taken_at: OffsetDateTime,
    offset: Option<UtcOffset>,
    now: OffsetDateTime,
) -> NewPhotoAsset {
    let local = taken_at.to_offset(offset.unwrap_or(UtcOffset::UTC));
    let work = Work {
        id: WorkId::new(),
        kind: WorkKind::Photo,
        parent_id: None,
        library_id: upload.library_id,
        title: upload.file_name.clone(),
        sort_title: upload.file_name.to_lowercase(),
        year: Some(local.year()),
        release_date: Some(local.date().to_string()),
        overview: None,
        tagline: None,
        original_title: None,
        community_rating: None,
        external_ids: Vec::new(),
        index_number: None,
        index_end: None,
        parent_index: None,
        metadata_status: MetadataStatus::Confirmed,
        locked_fields: Vec::new(),
        metadata_provider: None,
        added_at: now,
        updated_at: now,
    };
    let edition = Edition {
        id: EditionId::new(),
        work_id: work.id,
        name: "Original".to_string(),
        runtime_ms: None,
        chapters: Vec::new(),
    };
    let media_file = MediaFile {
        id: upload.id,
        edition_id: edition.id,
        path: path.to_string_lossy().into_owned(),
        part_index: 0,
        size_bytes: upload.size_bytes,
        mtime: now,
        container: Some(format.extension.to_string()),
        probe: serde_json::json!({}).into(),
        subtitle_tracks: Vec::new(),
    };
    let asset = PhotoAsset {
        work_id: work.id,
        library_id: upload.library_id,
        owner_id: owner,
        media: match format.kind {
            MediaKind::Still => PhotoMedia::Still,
            MediaKind::Video => PhotoMedia::Video,
        },
        taken_at,
        taken_offset_minutes: offset.map(|o| i32::from(o.whole_minutes())),
        location: metadata.location.map(|p| PhotoLocation {
            latitude: p.latitude,
            longitude: p.longitude,
            altitude: p.altitude,
        }),
        width: metadata.width,
        height: metadata.height,
        orientation: metadata.orientation.value(),
        camera_make: metadata.camera_make.clone(),
        camera_model: metadata.camera_model.clone(),
        lens: metadata.lens.clone(),
        has_motion: metadata.motion_clip().is_some(),
        has_gain_map: metadata.has_gain_map,
        is_panorama: metadata.is_panorama,
        fidelity,
        original_discard_at: None,
        checksum: upload.checksum.clone(),
        device_asset_id: upload.device_asset_id.clone(),
        favorite: false,
        archived: false,
        trashed_at: None,
        taken_month: format!("{:04}-{:02}", local.year(), u8::from(local.month())),
        thumbhash: None,
        locked: upload.locked,
    };
    NewPhotoAsset {
        work,
        edition,
        media_file,
        asset,
    }
}

#[cfg(test)]
mod tests {
    use time::macros::{datetime, offset};

    use super::*;

    #[test]
    fn places_a_photo_in_time() {
        let fallback = datetime!(2030-01-01 00:00 UTC);
        let with_offset = CaptureTime {
            local: datetime!(2026-07-04 21:15:30),
            offset: Some(offset!(-7)),
        };
        assert_eq!(
            resolve_taken_at(Some(with_offset), None, fallback),
            (datetime!(2026-07-05 04:15:30 UTC), Some(offset!(-7)))
        );

        // No offset in the file: the phone's moment says it was -07:00.
        let bare = CaptureTime {
            local: datetime!(2026-07-04 21:15:30),
            offset: None,
        };
        let device = datetime!(2026-07-05 04:15:31 UTC);
        assert_eq!(
            resolve_taken_at(Some(bare), Some(device), fallback),
            (datetime!(2026-07-05 04:15:30 UTC), Some(offset!(-7)))
        );
        // Half-hour zones round, a camera hours adrift doesn't make one up.
        let india = datetime!(2026-07-04 15:45:29 UTC);
        assert_eq!(
            resolve_taken_at(Some(bare), Some(india), fallback).1,
            Some(offset!(+5:30))
        );
        let adrift = datetime!(2026-07-04 01:00:00 UTC);
        assert_eq!(
            resolve_taken_at(Some(bare), Some(adrift), fallback),
            (adrift, None)
        );
        assert_eq!(
            resolve_taken_at(Some(bare), None, fallback),
            (datetime!(2026-07-04 21:15:30 UTC), None)
        );
        assert_eq!(
            resolve_taken_at(None, Some(device), fallback),
            (device, None)
        );
        assert_eq!(resolve_taken_at(None, None, fallback), (fallback, None));
    }
}
