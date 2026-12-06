// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    io::Read as _,
    path::{Path, PathBuf},
    sync::Arc,
};

use noflex_core::{EditionId, LibraryId, MediaFileId, MetadataStatus, UserId, WorkId, WorkKind};
use noflex_crypto::{DecryptingReader, SecretKey};
use noflex_photos::{
    CaptureTime,
    formats::{Container, MediaKind, SNIFF_LEN},
};
use noflex_storage::{
    Edition, MediaFile, NewPhotoAsset, PhotoAsset, PhotoCommit, PhotoDerivativeKind, PhotoFile,
    PhotoFileOrigin, PhotoFileRole, PhotoImageFormat, PhotoLibrary, PhotoLocation, PhotoMedia,
    PhotoUpload, SealedUnder, Storage, StorageError, Work,
};
use sha2::{Digest as _, Sha256};
use time::{OffsetDateTime, UtcOffset};

use super::{
    keys::{PhotoKeyError, PhotoKeys},
    loopback::{Lease, Loopback},
    unlocks::Unlocks,
};

/// Days an optimized photo's original is kept when the administrator
/// doesn't say.
pub const DEFAULT_GRACE_DAYS: u32 = 30;

/// Stills up to this size are read whole for their metadata; a phone's are
/// well under it.
const MAX_METADATA_BYTES: u64 = 64 << 20;
/// How much of a larger still is kept for what cameras write before the
/// picture; the parts after it are found a range at a time
/// (`noflex_photos::read_still_from`).
const METADATA_HEAD_BYTES: usize = 16 << 20;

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
    /// Its bytes aren't a container of the kind its name says.
    #[error("the file's contents aren't the kind of file its name says")]
    Mislabeled,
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
    /// Counts landings, so every worker watching it wakes for each one,
    /// and one that was busy at the time still sees it after.
    landed: tokio::sync::watch::Sender<u64>,
    unlocks: Arc<Unlocks>,
    grace_days: u32,
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
    loopback: tokio::sync::OnceCell<Loopback>,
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
            landed: tokio::sync::watch::Sender::new(0),
            unlocks: Arc::default(),
            grace_days: DEFAULT_GRACE_DAYS,
            ffmpeg: noflex_core::bundle::ffmpeg_tool("ffmpeg", "FFMPEG_BIN"),
            ffprobe: noflex_core::bundle::ffmpeg_tool("ffprobe", "FFPROBE_BIN"),
            loopback: tokio::sync::OnceCell::new(),
        }
    }

    /// Keep an optimized photo's original `days` after it lands at most, as
    /// the administrator says; a library may ask for fewer.
    pub fn with_grace_days(mut self, days: u32) -> Self {
        self.grace_days = days;
        self
    }

    /// Run these ffmpeg and ffprobe.
    pub fn with_tools(mut self, ffmpeg: PathBuf, ffprobe: PathBuf) -> Self {
        self.ffmpeg = ffmpeg;
        self.ffprobe = ffprobe;
        self
    }

    pub fn ffmpeg(&self) -> &Path {
        &self.ffmpeg
    }

    pub fn ffprobe(&self) -> &Path {
        &self.ffprobe
    }

    /// The administrator's grace period, in days: the most any library keeps
    /// an optimized photo's original.
    pub fn grace_days(&self) -> u32 {
        self.grace_days
    }

    /// When an original of `library` landing now is discarded, if it's
    /// optimized: after the library's grace period, which the
    /// administrator's bounds.
    pub fn discard_at(&self, library: &PhotoLibrary) -> OffsetDateTime {
        let days = library
            .original_grace_days
            .unwrap_or(self.grace_days)
            .min(self.grace_days);
        OffsetDateTime::now_utc() + time::Duration::days(i64::from(days))
    }

    /// Lend `file`, sealed under `key`, to ffmpeg over the loopback
    /// interface.
    pub async fn lend(
        self: &Arc<Self>,
        key: &SecretKey,
        file: &PhotoFile,
    ) -> Result<Lease, IngestError> {
        let ingest = self.clone();
        let loopback = self
            .loopback
            .get_or_try_init(|| Loopback::start(ingest))
            .await?;
        let mime = noflex_photos::formats::format_of_mime(&file.mime)
            .map_or("application/octet-stream", |f| f.mime);
        Ok(loopback.lend(
            key.clone(),
            PathBuf::from(&file.path),
            media_file_id(file.media_file_id),
            mime,
        )?)
    }

    /// Lend `bytes`, plaintext already in memory, to ffmpeg over the
    /// loopback interface.
    pub async fn lend_bytes(
        self: &Arc<Self>,
        bytes: Arc<[u8]>,
        mime: &'static str,
    ) -> Result<Lease, IngestError> {
        let ingest = self.clone();
        let loopback = self
            .loopback
            .get_or_try_init(|| Loopback::start(ingest))
            .await?;
        Ok(loopback.lend_bytes(bytes, mime)?)
    }

    /// The key every file of `asset` is sealed under, for the server's own
    /// work: its library's, or for a locked asset its Locked Folder's while
    /// some session has it open. `None` while that folder is shut.
    pub async fn work_key(&self, asset: &PhotoAsset) -> Result<Option<SecretKey>, IngestError> {
        if asset.locked {
            return Ok(self.unlocks.any_key(asset.library_id));
        }
        Ok(Some(self.keys.data_key(asset.library_id).await?))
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
    pub fn landed(&self) -> tokio::sync::watch::Receiver<u64> {
        self.landed.subscribe()
    }

    /// Wake whatever processes new assets: one landed, or became workable.
    pub fn wake(&self) {
        self.landed
            .send_modify(|count| *count = count.wrapping_add(1));
    }

    pub fn storage(&self) -> &Arc<dyn Storage> {
        &self.storage
    }

    /// The photos folder, which every library's files are under.
    pub fn root(&self) -> &Path {
        &self.root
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

    /// Where a file made from `work`'s is kept, locked or not: `tag` says
    /// what it is. Every one starts with the work's id, so they go with it.
    pub fn made_path(&self, library: LibraryId, work: WorkId, tag: &str, locked: bool) -> PathBuf {
        sealed_path(
            self.root
                .join(library.to_string())
                .join("derived")
                .join(format!("{work}-{tag}")),
            locked,
        )
    }

    /// Remove every file made from `work`'s, which is gone, but `keep`:
    /// files another asset took over with it.
    async fn remove_made(
        &self,
        library: LibraryId,
        work: WorkId,
        keep: &[PathBuf],
    ) -> std::io::Result<()> {
        let dir = self.root.join(library.to_string()).join("derived");
        let mut entries = match tokio::fs::read_dir(&dir).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        let prefix = format!("{work}-");
        while let Some(entry) = entries.next_entry().await? {
            if entry.file_name().to_string_lossy().starts_with(&prefix)
                && !keep.contains(&entry.path())
            {
                tokio::fs::remove_file(entry.path()).await?;
            }
        }
        Ok(())
    }

    fn asset_path(&self, library: LibraryId, year: i32, file: MediaFileId) -> PathBuf {
        self.root
            .join(library.to_string())
            .join(year.to_string())
            .join(file.to_string())
    }

    /// Forget `upload` and whatever of it arrived.
    pub async fn abandon(&self, upload: MediaFileId) -> Result<(), IngestError> {
        let forgotten = self.storage.delete_photo_upload(upload).await?;
        match tokio::fs::remove_file(self.upload_path(upload)).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(error.into());
            }
            _ => {}
        }
        // Landing moves the file into the library before it commits, so a
        // stop between the two leaves it there. A commit takes the upload's
        // row, so with the row forgotten here none came or can come.
        if let Some(forgotten) = forgotten {
            self.remove_landed(&forgotten).await?;
        }
        Ok(())
    }

    /// Remove the file `upload` would have landed as, under whichever
    /// year it was taken in.
    async fn remove_landed(&self, upload: &PhotoUpload) -> std::io::Result<()> {
        let dir = self.root.join(upload.library_id.to_string());
        let mut years = match tokio::fs::read_dir(&dir).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        while let Some(year) = years.next_entry().await? {
            if !year
                .file_name()
                .to_string_lossy()
                .bytes()
                .all(|b| b.is_ascii_digit())
            {
                continue;
            }
            for locked in [false, true] {
                let path = sealed_path(year.path().join(upload.id.to_string()), locked);
                match tokio::fs::remove_file(&path).await {
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                        return Err(error);
                    }
                    _ => {}
                }
            }
        }
        Ok(())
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
    /// ([`IngestError::ChecksumMismatch`]), as is one whose bytes aren't
    /// the kind of file its name says ([`IngestError::Mislabeled`]) and one
    /// the library got meanwhile ([`IngestError::Duplicate`]).
    pub async fn land(&self, upload: &PhotoUpload, key: &SecretKey) -> Result<WorkId, IngestError> {
        let format = noflex_photos::formats::format_of(&upload.file_name)
            .ok_or(IngestError::UnknownFormat)?;
        let key = key.clone();
        let temp = self.upload_path(upload.id);
        let kind = format.kind;
        let (checksum, metadata, container) = {
            let temp = temp.clone();
            let id = upload.id;
            tokio::task::spawn_blocking(move || read_sealed(&temp, &key, id, kind))
                .await
                .map_err(std::io::Error::other)??
        };
        if checksum != upload.checksum {
            self.abandon(upload.id).await?;
            return Err(IngestError::ChecksumMismatch);
        }
        // The name decides how a file is handled, and its bytes how it's
        // read, so the two must agree.
        if !container.is_some_and(|c| c.holds(kind)) {
            self.abandon(upload.id).await?;
            return Err(IngestError::Mislabeled);
        }
        let library = self
            .storage
            .get_photo_library(upload.library_id)
            .await?
            .ok_or(IngestError::NotFound)?;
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

        if let Some(work) = upload.restores {
            let file = PhotoFile {
                media_file_id: upload.id,
                work_id: work,
                role: PhotoFileRole::Primary,
                origin: PhotoFileOrigin::Upload,
                source_id: None,
                mime: format.mime.to_string(),
                width: metadata.width,
                height: metadata.height,
                size_bytes: upload.size_bytes,
                path: path.to_string_lossy().into_owned(),
                checksum: Some(upload.checksum.clone()),
                verified: false,
            };
            return match self.storage.restore_photo_original(upload.id, &file).await {
                Ok(work) => {
                    self.wake();
                    Ok(work)
                }
                Err(error) => {
                    let _ = tokio::fs::remove_file(&path).await;
                    // Its asset moved into or out of the Locked Folder since.
                    if matches!(error, StorageError::Conflict(_)) {
                        self.storage.delete_photo_upload(upload.id).await?;
                        return Err(IngestError::Duplicate);
                    }
                    Err(error.into())
                }
            };
        }

        let mut new = build_asset(
            upload,
            library.owner_id,
            &path,
            &metadata,
            format,
            taken_at,
            offset,
            now,
        );
        new.asset.fidelity = upload.fidelity.unwrap_or(library.default_fidelity);
        new.asset.original_discard_at = Some(self.discard_at(&library));
        match self.storage.commit_photo_upload(upload.id, &new).await {
            Ok(commit) => {
                if let PhotoCommit::Landed { work, absorbed } = &commit
                    && !absorbed.is_empty()
                {
                    self.clear_absorbed(upload.library_id, *work, absorbed)
                        .await;
                }
                self.wake();
                Ok(commit.work())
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

    /// Remove what was made from the parts `work` took in, except the
    /// optimized copies that came with them, which stay where they were.
    async fn clear_absorbed(&self, library: LibraryId, work: WorkId, absorbed: &[WorkId]) {
        let keep: Vec<PathBuf> = match self.storage.photo_files(work).await {
            Ok(files) => files.into_iter().map(|f| PathBuf::from(f.path)).collect(),
            // Better a few stray pictures than a copy that's all of a clip.
            Err(error) => {
                tracing::warn!(%work, %error, "photos: listing a paired asset's files failed");
                return;
            }
        };
        for part in absorbed {
            if let Err(error) = self.remove_made(library, *part, &keep).await {
                tracing::warn!(work = %part, %error, "photos: clearing a paired asset's pictures failed");
            }
        }
    }

    /// Open `file`, sealed under `key`, for reading as its plaintext.
    pub async fn open_file(
        &self,
        key: &SecretKey,
        file: &PhotoFile,
    ) -> Result<DecryptingReader<std::fs::File>, IngestError> {
        self.open_sealed(
            key,
            PathBuf::from(&file.path),
            media_file_id(file.media_file_id),
        )
        .await
    }

    /// The whole plaintext of `file`, sealed under `key`, read off the async
    /// threads.
    pub async fn read_file(
        &self,
        key: &SecretKey,
        file: &PhotoFile,
    ) -> Result<Vec<u8>, IngestError> {
        let reader = self.open_file(key, file).await?;
        tokio::task::spawn_blocking(move || {
            let mut reader = reader;
            let mut bytes = Vec::with_capacity(reader.len() as usize);
            reader.read_to_end(&mut bytes).map(|_| bytes)
        })
        .await
        .map_err(std::io::Error::other)?
        .map_err(IngestError::from)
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

    /// Where a new picture made from `work` is kept, for a locked asset or
    /// not, and the id its key is derived from, which no file shares. Each
    /// call names a new file, so two makings of one picture never write over
    /// each other, nor over one recorded.
    pub fn derived(
        &self,
        library: LibraryId,
        work: WorkId,
        kind: PhotoDerivativeKind,
        format: PhotoImageFormat,
        locked: bool,
    ) -> (PathBuf, Vec<u8>) {
        (
            self.made_path(
                library,
                work,
                &format!(
                    "{}-{}.{}",
                    kind_name(kind),
                    uuid::Uuid::now_v7().simple(),
                    format.extension()
                ),
                locked,
            ),
            derivative_file_id(work, kind, format),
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
        self.seal_from(key, path, file_id, std::io::Cursor::new(bytes))
            .await
    }

    /// [`seal`](Self::seal) what `reader` reads, a chunk at a time.
    pub async fn seal_from(
        &self,
        key: &SecretKey,
        path: PathBuf,
        file_id: Vec<u8>,
        mut reader: impl std::io::Read + Send + 'static,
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
                std::io::copy(&mut reader, &mut writer)?;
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
        PhotoDerivativeKind::EditedThumb => "edited-thumb",
        PhotoDerivativeKind::EditedPreview => "edited-preview",
    }
}

/// The id the key of a picture made from `work` is derived from.
pub fn derivative_file_id(
    work: WorkId,
    kind: PhotoDerivativeKind,
    format: PhotoImageFormat,
) -> Vec<u8> {
    format!("{work}:{}:{}", kind_name(kind), format.extension()).into_bytes()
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

/// Where a file moving into the Locked Folder or out of it is sealed again:
/// beside where it is, under a name no file has had. So a move racing it
/// never writes over or removes the copy it makes, and the removal of a
/// path an earlier move left, still queued, never takes it.
pub fn moved_path(path: &Path, locked: bool) -> PathBuf {
    let text = path.to_string_lossy();
    let base = text.strip_suffix(LOCKED_SUFFIX).unwrap_or(&text);
    // A file that moved before carries that move's mark; it takes this one's.
    let base = match base.rsplit_once(MOVE_MARK) {
        Some((stem, mark)) if mark.len() == 32 && mark.bytes().all(|b| b.is_ascii_hexdigit()) => {
            stem
        }
        _ => base,
    };
    sealed_path(
        PathBuf::from(format!(
            "{base}{MOVE_MARK}{}",
            uuid::Uuid::now_v7().simple()
        )),
        locked,
    )
}

const MOVE_MARK: char = '~';

/// The key that files sealed under `key`, for an asset on the `locked` side
/// of its Locked Folder, are recorded as being under; the store records
/// them only while the asset's own files still are.
pub fn sealed_under(locked: bool, key: &SecretKey) -> SealedUnder {
    if locked {
        SealedUnder::Folder(key.check_value())
    } else {
        SealedUnder::Library
    }
}

/// The sealed upload at `path`'s SHA-256, what it says of itself, and the
/// container its first bytes say it is. It's read a chunk at a time; of a
/// still, at most [`MAX_METADATA_BYTES`] is kept, or its first
/// [`METADATA_HEAD_BYTES`].
fn read_sealed(
    path: &Path,
    key: &SecretKey,
    id: MediaFileId,
    kind: MediaKind,
) -> std::io::Result<(String, noflex_photos::StillMetadata, Option<Container>)> {
    let mut reader =
        DecryptingReader::new(key, id.into_uuid().as_bytes(), std::fs::File::open(path)?)?;
    let still = kind == MediaKind::Still;
    let whole = still && reader.len() <= MAX_METADATA_BYTES;
    let keep = match (still, whole) {
        (true, true) => reader.len() as usize,
        (true, false) => METADATA_HEAD_BYTES,
        (false, _) => 0,
    };
    let mut kept = Vec::with_capacity(keep);
    let mut head = Vec::with_capacity(SNIFF_LEN);
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
        let wanted = SNIFF_LEN.saturating_sub(head.len()).min(n);
        head.extend_from_slice(&buffer[..wanted]);
        let wanted = keep.saturating_sub(kept.len()).min(n);
        kept.extend_from_slice(&buffer[..wanted]);
    }
    let metadata = if whole {
        noflex_photos::read_still(&kept)
    } else if still {
        let mut file = noflex_photos::source::Seekable::new(reader)?;
        noflex_photos::read_still_from(&kept, &mut file)
    } else if kind == MediaKind::Video {
        let clip = noflex_photos::read_clip(&mut reader);
        noflex_photos::StillMetadata {
            taken_at: clip.taken_at,
            location: clip.location,
            content_id: clip.content_id,
            ..Default::default()
        }
    } else {
        noflex_photos::StillMetadata::default()
    };
    Ok((
        hex::encode(hasher.finalize()),
        metadata,
        Container::of(&head),
    ))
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

/// The file name without its extension, lowercased: what a RAW shares with
/// the JPEG shot beside it.
fn file_stem(file_name: &str) -> Option<String> {
    let (stem, _) = file_name.rsplit_once('.')?;
    (!stem.is_empty()).then(|| stem.to_lowercase())
}

/// The asset `upload` becomes, kept as the library's rules resolve, which
/// the store does when it's committed.
#[allow(clippy::too_many_arguments)] // One record's fields, gathered once.
fn build_asset(
    upload: &PhotoUpload,
    owner: UserId,
    path: &Path,
    metadata: &noflex_photos::StillMetadata,
    format: noflex_photos::formats::Format,
    taken_at: OffsetDateTime,
    offset: Option<UtcOffset>,
    now: OffsetDateTime,
) -> NewPhotoAsset {
    let local = taken_at.to_offset(offset.unwrap_or(UtcOffset::UTC));
    let burst = noflex_photos::names::burst_frame(&upload.file_name);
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
        fidelity: upload.fidelity.unwrap_or_default(),
        fidelity_override: None,
        fidelity_hint: upload.fidelity,
        original_discard_at: None,
        has_original: true,
        checksum: upload.checksum.clone(),
        device_asset_id: upload.device_asset_id.clone(),
        favorite: false,
        archived: false,
        trashed_at: None,
        taken_month: format!("{:04}-{:02}", local.year(), u8::from(local.month())),
        thumbhash: None,
        locked: upload.locked,
        content_id: metadata.content_id.clone(),
        burst_id: metadata
            .burst_id
            .clone()
            .or_else(|| burst.as_ref().map(|b| b.burst.clone())),
        burst_pick: burst.is_some_and(|b| b.cover),
        file_stem: file_stem(&upload.file_name),
        burst_count: 0,
        is_animated: metadata.is_animated,
        parts_unread: metadata.parts_unread,
        edit: None,
    };
    NewPhotoAsset {
        work,
        edition,
        media_file,
        asset,
        mime: format.mime.to_string(),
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
