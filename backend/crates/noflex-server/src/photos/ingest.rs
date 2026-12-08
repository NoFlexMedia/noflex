// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    io::Read as _,
    path::{Path, PathBuf},
    sync::Arc,
};

use noflex_core::{EditionId, LibraryId, MediaFileId, MetadataStatus, UserId, WorkId, WorkKind};
use noflex_crypto::SecretKey;
use noflex_photos::{
    CaptureTime,
    formats::{Container, MediaKind, SNIFF_LEN},
};
use noflex_storage::{
    Edition, MediaFile, NewPhotoAsset, PhotoAsset, PhotoCommit, PhotoDerivativeKind, PhotoFile,
    PhotoFileOrigin, PhotoFileRole, PhotoImageFormat, PhotoLibrary, PhotoLocation, PhotoMedia,
    PhotoUpload, Storage, StorageError, Work,
};
use sha2::{Digest as _, Sha256};
use time::{OffsetDateTime, UtcOffset};

use super::{
    files::{FileForm, FileKey, Reader, form_of, place},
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

    /// Lend `file`, opened with `key`, to ffmpeg over the loopback
    /// interface.
    pub async fn lend(
        self: &Arc<Self>,
        key: &FileKey,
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

    /// [`lend`](Self::lend) `file` for only as long as `still` says it may
    /// be read.
    pub async fn lend_while(
        self: &Arc<Self>,
        key: &FileKey,
        file: &PhotoFile,
        still: super::loopback::Still,
    ) -> Result<Lease, IngestError> {
        let ingest = self.clone();
        let loopback = self
            .loopback
            .get_or_try_init(|| Loopback::start(ingest))
            .await?;
        let mime = noflex_photos::formats::format_of_mime(&file.mime)
            .map_or("application/octet-stream", |f| f.mime);
        Ok(loopback.lend_while(
            key.clone(),
            PathBuf::from(&file.path),
            media_file_id(file.media_file_id),
            mime,
            still,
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

    /// What opens every file of `asset` and writes new ones, for the
    /// server's own work: its library's key, or for a locked asset its
    /// Locked Folder's while some session has it open. `None` while that
    /// folder is shut.
    pub async fn work_key(&self, asset: &PhotoAsset) -> Result<Option<FileKey>, IngestError> {
        if asset.locked {
            return Ok(self.unlocks.any_key(asset.library_id).map(FileKey::folder));
        }
        Ok(Some(self.library_key(asset.library_id).await?))
    }

    /// What opens the files of `library` outside its Locked Folder and
    /// writes new ones as its setting says: sealed under its data key, made
    /// now if it has none, or plain, with the key it still has, if any, for
    /// what's still sealed.
    pub async fn library_key(&self, library: LibraryId) -> Result<FileKey, IngestError> {
        let setting = self
            .storage
            .get_photo_library(library)
            .await?
            .ok_or(IngestError::NotFound)?;
        if setting.encrypted {
            Ok(FileKey::library(self.keys.data_key(library).await?))
        } else {
            Ok(FileKey::plain(self.keys.existing_data_key(library).await?))
        }
    }

    /// What `upload`'s bytes are written with as they arrive, as `user` in
    /// `session` may: as it began, sealed or not, whatever its library says
    /// since; for the Locked Folder, under its key while that session has
    /// it unlocked.
    ///
    /// # Errors
    /// [`IngestError::Locked`] for the Locked Folder without an unlock.
    pub async fn upload_key(
        &self,
        upload: &PhotoUpload,
        user: UserId,
        session: Option<noflex_core::SessionId>,
    ) -> Result<FileKey, IngestError> {
        if upload.locked {
            return self
                .unlocks
                .key(user, session, upload.library_id)
                .map(FileKey::folder)
                .ok_or(IngestError::Locked);
        }
        self.key_writing(upload.library_id, upload_form(upload))
            .await
    }

    /// What writes a file of `library` outside its Locked Folder as `form`
    /// says, whatever the library's setting: for carrying on with one begun
    /// before it changed.
    pub async fn key_writing(
        &self,
        library: LibraryId,
        form: FileForm,
    ) -> Result<FileKey, IngestError> {
        match form {
            FileForm::Sealed => Ok(FileKey::library(self.keys.data_key(library).await?)),
            FileForm::Plain => Ok(FileKey::plain(None)),
            FileForm::Locked => Err(IngestError::Locked),
        }
    }

    /// How `library` keeps a new file outside its Locked Folder.
    pub async fn library_form(&self, library: LibraryId) -> Result<FileForm, IngestError> {
        let setting = self
            .storage
            .get_photo_library(library)
            .await?
            .ok_or(IngestError::NotFound)?;
        Ok(if setting.encrypted {
            FileForm::Sealed
        } else {
            FileForm::Plain
        })
    }

    /// The Locked Folders open now.
    pub fn unlocks(&self) -> &Arc<Unlocks> {
        &self.unlocks
    }

    pub fn keys(&self) -> &Arc<PhotoKeys> {
        &self.keys
    }

    /// What opens `asset`'s files as `user` in `session` may: its
    /// library's key, or for a locked asset its Locked Folder's while that
    /// session has it unlocked.
    ///
    /// # Errors
    /// [`IngestError::Locked`] for a locked asset without an unlock.
    pub async fn asset_key(
        &self,
        asset: &PhotoAsset,
        user: noflex_core::UserId,
        session: Option<noflex_core::SessionId>,
    ) -> Result<FileKey, IngestError> {
        if asset.locked {
            return self
                .unlocks
                .key(user, session, asset.library_id)
                .map(FileKey::folder)
                .ok_or(IngestError::Locked);
        }
        self.library_key(asset.library_id).await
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

    /// Where a Takeout archive is kept, as `form` says, while an import
    /// reads it.
    pub fn import_path(
        &self,
        import: noflex_core::PhotoImportId,
        position: u32,
        form: FileForm,
    ) -> PathBuf {
        place(
            self.root
                .join(".imports")
                .join(format!("{import}-{position}")),
            form,
        )
    }

    /// Where an upload's bytes gather, kept as `form` says, until it lands.
    /// Under the photos folder, so landing is a rename.
    pub fn upload_path(&self, upload: MediaFileId, form: FileForm) -> PathBuf {
        place(self.root.join(".uploads").join(upload.to_string()), form)
    }

    /// Where `upload`'s bytes gather until it lands.
    pub fn staged_path(&self, upload: &PhotoUpload) -> PathBuf {
        self.upload_path(upload.id, upload_form(upload))
    }

    /// Where a file made from `work`'s is kept, as `form` says: `tag` says
    /// what it is. Every one starts with the work's id, so they go with it.
    pub fn made_path(
        &self,
        library: LibraryId,
        work: WorkId,
        tag: &str,
        form: FileForm,
    ) -> PathBuf {
        place(
            self.root
                .join(library.to_string())
                .join("derived")
                .join(format!("{work}-{tag}")),
            form,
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

    /// Where an upload lands, named with its kind's extension so a plain
    /// one opens as itself.
    fn asset_path(&self, library: LibraryId, year: i32, file: MediaFileId, ext: &str) -> PathBuf {
        self.root
            .join(library.to_string())
            .join(year.to_string())
            .join(format!("{file}.{ext}"))
    }

    /// Forget `upload` and whatever of it arrived.
    pub async fn abandon(&self, upload: MediaFileId) -> Result<(), IngestError> {
        let forgotten = self.storage.delete_photo_upload(upload).await?;
        for form in [FileForm::Plain, FileForm::Sealed, FileForm::Locked] {
            match tokio::fs::remove_file(self.upload_path(upload, form)).await {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(error.into());
                }
                _ => {}
            }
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
        let Some(format) = noflex_photos::formats::format_of(&upload.file_name) else {
            return Ok(());
        };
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
            let landed = year
                .path()
                .join(format!("{}.{}", upload.id, format.extension));
            for form in [FileForm::Plain, FileForm::Sealed, FileForm::Locked] {
                match tokio::fs::remove_file(place(landed.clone(), form)).await {
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                        return Err(error);
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// Remove upload files no upload owns any more: an account or library
    /// deleted mid-upload takes the row and leaves the file. Files touched
    /// in the last hour are left, in case their row is being made.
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
                .and_then(|name| uuid::Uuid::parse_str(FileForm::strip(name)).ok())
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

    /// Land `upload`, whose bytes have all arrived in
    /// [`staged_path`](Self::staged_path), written with `key`: check they're
    /// what was declared, read what they say, move them into the library as
    /// they're kept and record the asset.
    ///
    /// # Errors
    /// A file that isn't what was declared is abandoned
    /// ([`IngestError::ChecksumMismatch`]), as is one whose bytes aren't
    /// the kind of file its name says ([`IngestError::Mislabeled`]) and one
    /// the library got meanwhile ([`IngestError::Duplicate`]).
    pub async fn land(&self, upload: &PhotoUpload, key: &FileKey) -> Result<WorkId, IngestError> {
        let format = noflex_photos::formats::format_of(&upload.file_name)
            .ok_or(IngestError::UnknownFormat)?;
        let key = key.clone();
        let temp = self.staged_path(upload);
        let kind = format.kind;
        let (checksum, metadata, container) = {
            let temp = temp.clone();
            let id = upload.id;
            tokio::task::spawn_blocking(move || read_upload(&temp, &key, id, kind))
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
        let path = place(
            self.asset_path(upload.library_id, local_year, upload.id, format.extension),
            form_of(&temp),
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

    /// Open `file` with `key` for reading as its plaintext.
    pub async fn open_file(&self, key: &FileKey, file: &PhotoFile) -> Result<Reader, IngestError> {
        self.open_at(
            key,
            PathBuf::from(&file.path),
            media_file_id(file.media_file_id),
        )
        .await
    }

    /// The whole plaintext of `file`, opened with `key`, read off the async
    /// threads.
    pub async fn read_file(&self, key: &FileKey, file: &PhotoFile) -> Result<Vec<u8>, IngestError> {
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

    /// Open the file of `media` with `key` for reading as its plaintext.
    pub async fn open(&self, key: &FileKey, media: &MediaFile) -> Result<Reader, IngestError> {
        self.open_at(key, PathBuf::from(&media.path), media_file_id(media.id))
            .await
    }

    /// Open the file at `path`, named `file_id`, with `key`, sealed or not
    /// as its name says.
    pub async fn open_at(
        &self,
        key: &FileKey,
        path: PathBuf,
        file_id: Vec<u8>,
    ) -> Result<Reader, IngestError> {
        if !path.starts_with(&self.root) {
            return Err(IngestError::NotFound);
        }
        let key = key.clone();
        tokio::task::spawn_blocking(move || Ok(key.open(&path, &file_id)?))
            .await
            .map_err(std::io::Error::other)?
    }

    /// Where a new picture made from `work` is kept, as `form` says, and
    /// the id its key is derived from, which no file shares. Each call names
    /// a new file, so two makings of one picture never write over each
    /// other, nor over one recorded.
    pub fn derived(
        &self,
        library: LibraryId,
        work: WorkId,
        kind: PhotoDerivativeKind,
        format: PhotoImageFormat,
        form: FileForm,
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
                form,
            ),
            derivative_file_id(work, kind, format),
        )
    }

    /// Write `bytes` with `key` to `path`, named as `key` writes, as
    /// `file_id`, replacing what's there all at once.
    pub async fn store(
        &self,
        key: &FileKey,
        path: PathBuf,
        file_id: Vec<u8>,
        bytes: Vec<u8>,
    ) -> Result<(), IngestError> {
        self.store_from(key, path, file_id, std::io::Cursor::new(bytes))
            .await
    }

    /// [`store`](Self::store) what `reader` reads, a chunk at a time.
    pub async fn store_from(
        &self,
        key: &FileKey,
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
            let temp = place(
                dir.join(format!(".{}.tmp", uuid::Uuid::now_v7())),
                form_of(&path),
            );
            let written = key.create(&temp, &file_id).and_then(|mut writer| {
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

    /// Write the file at `from`, opened with `from_key`, again at `to` with
    /// `to_key`, as the same `file_id`, returning its plaintext's SHA-256.
    /// The plaintext passes through memory a chunk at a time and never
    /// reaches the disk unless `to` is plain; `to` appears whole or not at
    /// all, and `from` is left for the caller to remove.
    pub async fn rewrite(
        &self,
        from_key: &FileKey,
        from: PathBuf,
        to_key: &FileKey,
        to: PathBuf,
        file_id: Vec<u8>,
    ) -> Result<[u8; 32], IngestError> {
        if !from.starts_with(&self.root) || !to.starts_with(&self.root) {
            return Err(IngestError::NotFound);
        }
        let (from_key, to_key) = (from_key.clone(), to_key.clone());
        tokio::task::spawn_blocking(move || {
            let dir = to
                .parent()
                .ok_or_else(|| std::io::Error::other("no folder"))?;
            std::fs::create_dir_all(dir)?;
            let temp = place(
                dir.join(format!(".{}.tmp", uuid::Uuid::now_v7())),
                form_of(&to),
            );
            let written = from_key.open(&from, &file_id).and_then(|mut reader| {
                let mut writer = Hashing::new(to_key.create(&temp, &file_id)?);
                std::io::copy(&mut reader, &mut writer)?;
                let (writer, hash) = writer.finish();
                writer.finish()?.sync_all()?;
                Ok(hash)
            });
            match written.and_then(|hash| std::fs::rename(&temp, &to).map(|()| hash)) {
                Ok(hash) => Ok(hash),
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

/// Hashes what's written through it.
struct Hashing<W> {
    inner: W,
    hasher: Sha256,
}

impl<W: std::io::Write> Hashing<W> {
    fn new(inner: W) -> Self {
        Self {
            inner,
            hasher: Sha256::new(),
        }
    }

    fn finish(self) -> (W, [u8; 32]) {
        (self.inner, self.hasher.finalize().into())
    }
}

impl<W: std::io::Write> std::io::Write for Hashing<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(bytes)?;
        self.hasher.update(&bytes[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// How `upload`'s bytes are kept as they arrive.
pub fn upload_form(upload: &PhotoUpload) -> FileForm {
    if upload.locked {
        FileForm::Locked
    } else if upload.sealed {
        FileForm::Sealed
    } else {
        FileForm::Plain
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

/// Where a file moving into the Locked Folder or out of it, or converting,
/// is written again as `form` keeps it: beside where it is, under a name no
/// file has had, with its extension last. So a move racing it never writes
/// over or removes the copy it makes, and the removal of a path an earlier
/// move left, still queued, never takes it.
pub fn moved_path(path: &Path, form: FileForm) -> PathBuf {
    let text = path.to_string_lossy();
    let plain = FileForm::strip(&text);
    let (dir, name) = plain.rsplit_once('/').unwrap_or(("", plain));
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty()
                && (1..=5).contains(&ext.len())
                && ext.bytes().all(|b| b.is_ascii_alphanumeric()) =>
        {
            (stem, Some(ext))
        }
        _ => (name, None),
    };
    // A file that moved before carries that move's mark; it takes this one's.
    let stem = match stem.rsplit_once(MOVE_MARK) {
        Some((stem, mark)) if mark.len() == 32 && mark.bytes().all(|b| b.is_ascii_hexdigit()) => {
            stem
        }
        _ => stem,
    };
    let mark = uuid::Uuid::now_v7().simple();
    let name = match ext {
        Some(ext) => format!("{stem}{MOVE_MARK}{mark}.{ext}"),
        None => format!("{stem}{MOVE_MARK}{mark}"),
    };
    let moved = if plain.contains('/') {
        format!("{dir}/{name}")
    } else {
        name
    };
    place(PathBuf::from(moved), form)
}

const MOVE_MARK: char = '~';

/// The upload at `path`'s SHA-256, what it says of itself, and the
/// container its first bytes say it is. It's read a chunk at a time; of a
/// still, at most [`MAX_METADATA_BYTES`] is kept, or its first
/// [`METADATA_HEAD_BYTES`].
fn read_upload(
    path: &Path,
    key: &FileKey,
    id: MediaFileId,
    kind: MediaKind,
) -> std::io::Result<(String, noflex_photos::StillMetadata, Option<Container>)> {
    let mut reader = key.open(path, id.into_uuid().as_bytes())?;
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
        scan_key: None,
        added_at: now,
        updated_at: now,
    };
    let edition = Edition {
        chapters_source: Default::default(),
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
    fn a_moved_file_keeps_its_extension_last() {
        let moved = moved_path(Path::new("/p/l/2024/abc.jpg.sealed"), FileForm::Plain);
        let text = moved.to_string_lossy();
        assert!(text.starts_with("/p/l/2024/abc~"), "{text}");
        assert!(text.ends_with(".jpg"), "{text}");
        let again = moved_path(&moved, FileForm::Locked);
        let again = again.to_string_lossy();
        assert!(again.ends_with(".jpg.locked"), "{again}");
        assert_eq!(again.matches('~').count(), 1, "one mark: {again}");
        assert_ne!(again.replace(".locked", ""), text);
        let bare = moved_path(Path::new("/p/derived/w-thumb"), FileForm::Sealed);
        assert!(bare.to_string_lossy().ends_with(".sealed"));
    }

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
