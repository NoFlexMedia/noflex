// SPDX-License-Identifier: AGPL-3.0-only

//! The Locked Folder: a second data key per library, wrapped under its
//! owner's passphrase and opened only in memory, for the session that
//! unlocked it.
//!
//! The passphrase is stretched with Argon2id, peppered with the server's
//! `photos.key`, so neither a copy of the database nor the disk alone is
//! enough to guess at it. This keeps a locked photo from someone holding
//! the disks, and from an administrator browsing the server; it doesn't
//! keep it from an operator who changes the server to record the key while
//! its owner has the folder open.

use std::path::{Path, PathBuf};

use noflex_core::{LibraryId, WorkId};
use noflex_crypto::{
    PassphraseCost, SecretKey, unwrap_key_with_passphrase, wrap_key_with_passphrase,
};
use noflex_graphql::photos::{PhotoCaller, PhotoVaultError};
use noflex_storage::{PhotoAsset, PhotoAssetFiles, ResealedFile, StorageError};
use time::OffsetDateTime;

use super::{
    files::{FileForm, FileKey},
    ingest::{derivative_file_id, media_file_id, moved_path},
    vault::{PhotoVault, storage_error},
};

/// The shortest passphrase taken.
pub const MIN_PASSPHRASE_CHARS: usize = 6;
/// The longest, which bounds the work of hashing one.
pub const MAX_PASSPHRASE_CHARS: usize = 1024;

fn check_passphrase(passphrase: &str) -> Result<(), PhotoVaultError> {
    let chars = passphrase.chars().count();
    if !(MIN_PASSPHRASE_CHARS..=MAX_PASSPHRASE_CHARS).contains(&chars) {
        return Err(PhotoVaultError::Invalid(format!(
            "a passphrase is {MIN_PASSPHRASE_CHARS} to {MAX_PASSPHRASE_CHARS} characters"
        )));
    }
    Ok(())
}

/// What a Locked Folder's wrapped key is bound to: what it is and whose,
/// so it opens only in its own library's row.
fn locked_key_context(library: LibraryId) -> Vec<u8> {
    [
        b"noflex photos locked folder key\0".as_slice(),
        library.into_uuid().as_bytes(),
    ]
    .concat()
}

impl PhotoVault {
    fn pepper(&self) -> Result<SecretKey, PhotoVaultError> {
        self.ingest
            .keys()
            .server_key()
            .map_err(PhotoVaultError::internal)
    }

    async fn wrap(
        &self,
        caller: PhotoCaller,
        passphrase: &str,
        key: SecretKey,
    ) -> Result<Vec<u8>, PhotoVaultError> {
        let pepper = self.pepper()?;
        let passphrase = passphrase.as_bytes().to_vec();
        let context = locked_key_context(caller.library);
        noflex_auth::run_password_work(move || {
            wrap_key_with_passphrase(
                &passphrase,
                &pepper,
                &key,
                &context,
                PassphraseCost::DEFAULT,
            )
        })
        .await
        .map_err(PhotoVaultError::internal)?
        .map_err(PhotoVaultError::internal)
    }

    /// The caller's Locked Folder key, opened with `passphrase`.
    async fn open_key(
        &self,
        caller: PhotoCaller,
        passphrase: &str,
    ) -> Result<SecretKey, PhotoVaultError> {
        let attempt = self.begin_attempt(caller.library)?;
        let wrapped = self
            .storage
            .photo_locked_key(caller.library)
            .await
            .map_err(storage_error)?
            .ok_or(PhotoVaultError::NotSetUp)?;
        let pepper = self.pepper()?;
        let passphrase = passphrase.as_bytes().to_vec();
        let context = locked_key_context(caller.library);
        let opened = noflex_auth::run_password_work(move || {
            unwrap_key_with_passphrase(&passphrase, &pepper, &wrapped, &context)
        })
        .await
        .map_err(PhotoVaultError::internal)?;
        match opened {
            Ok(key) => {
                attempt.succeeded();
                Ok(key)
            }
            Err(_) => {
                attempt.failed();
                Err(PhotoVaultError::WrongPassphrase)
            }
        }
    }

    fn hold_open(
        &self,
        caller: PhotoCaller,
        key: SecretKey,
    ) -> Result<OffsetDateTime, PhotoVaultError> {
        let session = caller.session.ok_or(PhotoVaultError::NoSession)?;
        let until = self
            .ingest
            .unlocks()
            .insert(caller.user, session, caller.library, key);
        // Locked photos waiting for pictures can have them now.
        self.ingest.wake();
        Ok(until)
    }

    pub(super) async fn set_up(
        &self,
        caller: PhotoCaller,
        passphrase: &str,
    ) -> Result<OffsetDateTime, PhotoVaultError> {
        check_passphrase(passphrase)?;
        if caller.session.is_none() {
            return Err(PhotoVaultError::NoSession);
        }
        let key = SecretKey::generate().map_err(PhotoVaultError::internal)?;
        let wrapped = self.wrap(caller, passphrase, key.clone()).await?;
        match self
            .storage
            .create_photo_locked_folder(
                caller.library,
                &wrapped,
                &key.check_value(),
                OffsetDateTime::now_utc(),
            )
            .await
        {
            Ok(()) => {}
            Err(StorageError::Conflict(_)) => return Err(PhotoVaultError::AlreadySetUp),
            Err(error) => return Err(storage_error(error)),
        }
        self.hold_open(caller, key)
    }

    pub(super) async fn change_passphrase(
        &self,
        caller: PhotoCaller,
        current: &str,
        new: &str,
    ) -> Result<(), PhotoVaultError> {
        check_passphrase(new)?;
        let key = self.open_key(caller, current).await?;
        let wrapped = self.wrap(caller, new, key).await?;
        self.storage
            .replace_photo_locked_key(caller.library, &wrapped, OffsetDateTime::now_utc())
            .await
            .map_err(storage_error)
    }

    pub(super) async fn reset(&self, caller: PhotoCaller) -> Result<u32, PhotoVaultError> {
        if self
            .storage
            .photo_locked_key(caller.library)
            .await
            .map_err(storage_error)?
            .is_none()
        {
            return Err(PhotoVaultError::NotSetUp);
        }
        self.ingest.unlocks().forget_library(caller.library);
        let removed = self
            .storage
            .reset_photo_locked_folder(caller.library)
            .await
            .map_err(storage_error)?;
        self.remove_orphaned_files().await;
        tracing::info!(library = %caller.library, removed, "photos: Locked Folder reset");
        Ok(removed)
    }

    pub(super) async fn unlock(
        &self,
        caller: PhotoCaller,
        passphrase: &str,
    ) -> Result<OffsetDateTime, PhotoVaultError> {
        if caller.session.is_none() {
            return Err(PhotoVaultError::NoSession);
        }
        let key = self.open_key(caller, passphrase).await?;
        self.hold_open(caller, key)
    }

    /// Move each of `works` into the Locked Folder or out, writing its
    /// files again at new paths: sealed under the folder's key going in, as
    /// the library keeps its files coming out. The database takes the
    /// new paths and queues the old for removal in one step, so a crash
    /// leaves either copy, never neither and never both for long. Each move
    /// writes paths of its own, so one that loses a race removes only its
    /// own copies.
    pub(super) async fn move_assets(
        &self,
        caller: PhotoCaller,
        works: &[WorkId],
        locked: bool,
    ) -> Result<Vec<WorkId>, PhotoVaultError> {
        let folder_key = self
            .ingest
            .unlocks()
            .key(caller.user, caller.session, caller.library)
            .map(FileKey::folder)
            .ok_or(PhotoVaultError::Locked)?;
        let library_key = self
            .ingest
            .library_key(caller.library)
            .await
            .map_err(PhotoVaultError::internal)?;
        let (from_key, to_key) = if locked {
            (&library_key, &folder_key)
        } else {
            (&folder_key, &library_key)
        };
        let to = to_key.sealed_under();
        // A burst's cover stands for the burst, so the burst moves with it.
        let mut whole = Vec::with_capacity(works.len());
        for &work in works {
            let burst = self
                .storage
                .photo_burst(work)
                .await
                .map_err(storage_error)?;
            for asset in burst {
                if !whole
                    .iter()
                    .any(|a: &PhotoAsset| a.work_id == asset.work_id)
                {
                    whole.push(asset);
                }
            }
        }
        let mut moved = Vec::with_capacity(whole.len());
        for asset in whole {
            let work = asset.work_id;
            if asset.library_id != caller.library || asset.locked == locked {
                continue;
            }
            let files = self
                .storage
                .photo_asset_files(work)
                .await
                .map_err(storage_error)?;
            let plan = reseal_plan(&files, to_key.writes());
            let mut made = Vec::with_capacity(plan.len());
            let mut failed = None;
            for (file, file_id) in &plan {
                match self
                    .ingest
                    .rewrite(
                        from_key,
                        PathBuf::from(&file.from),
                        to_key,
                        PathBuf::from(&file.to),
                        file_id.clone(),
                    )
                    .await
                {
                    Ok(_) => made.push(file.to.clone()),
                    Err(error) => {
                        failed = Some(error);
                        break;
                    }
                }
            }
            let moves: Vec<ResealedFile> = plan.into_iter().map(|(file, _)| file).collect();
            let recorded = match failed {
                Some(error) => Err(PhotoVaultError::internal(error)),
                None => self
                    .storage
                    .move_photo_asset(work, to, &moves)
                    .await
                    .map_err(storage_error),
            };
            if let Err(error) = recorded {
                for path in made {
                    let _ = tokio::fs::remove_file(path).await;
                }
                tracing::warn!(%work, %error, "photos: moving a photo to or from the Locked Folder failed");
                // Another move got there first, its files changed under it,
                // or the folder was reset meanwhile; the rest can still go.
                if matches!(error, PhotoVaultError::Internal(_)) {
                    return Err(error);
                }
                continue;
            }
            moved.push(work);
        }
        self.remove_orphaned_files().await;
        Ok(moved)
    }
}

/// Where each of an asset's files goes on moving or converting, written
/// as `form` keeps it, and the id its key is derived from.
pub(super) fn reseal_plan(files: &PhotoAssetFiles, form: FileForm) -> Vec<(ResealedFile, Vec<u8>)> {
    let to = |path: &str| {
        moved_path(Path::new(path), form)
            .to_string_lossy()
            .into_owned()
    };
    let media = files.media.iter().map(|media| {
        (
            ResealedFile {
                from: media.path.clone(),
                to: to(&media.path),
            },
            media_file_id(media.id),
        )
    });
    let derived = files.derivatives.iter().map(|derivative| {
        (
            ResealedFile {
                from: derivative.path.clone(),
                to: to(&derivative.path),
            },
            derivative_file_id(derivative.work_id, derivative.kind, derivative.format),
        )
    });
    media.chain(derived).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use noflex_core::{EditionId, MediaFileId, WorkId};
    use noflex_storage::{MediaFile, PhotoDerivative, PhotoDerivativeKind, PhotoImageFormat};

    use super::*;

    fn files(media: &str, thumb: &str) -> PhotoAssetFiles {
        PhotoAssetFiles {
            media: vec![MediaFile {
                id: MediaFileId::new(),
                edition_id: EditionId::new(),
                path: media.into(),
                part_index: 0,
                size_bytes: 1,
                mtime: OffsetDateTime::now_utc(),
                container: None,
                probe: async_graphql::Json(serde_json::Value::Null),
                subtitle_tracks: Vec::new(),
            }],
            derivatives: vec![PhotoDerivative {
                work_id: WorkId::new(),
                kind: PhotoDerivativeKind::Thumb,
                format: PhotoImageFormat::Jpeg,
                path: thumb.into(),
                width: 1,
                height: 1,
                size_bytes: 1,
            }],
        }
    }

    fn destinations(files: &PhotoAssetFiles, locked: bool) -> Vec<String> {
        let form = if locked {
            FileForm::Locked
        } else {
            FileForm::Sealed
        };
        reseal_plan(files, form)
            .into_iter()
            .map(|(file, _)| file.to)
            .collect()
    }

    /// Two moves of one asset at once never write the same path, so the one
    /// that loses removes only its own copies; and a move back never writes
    /// a path an earlier move left queued for removal.
    #[test]
    fn every_move_writes_paths_no_file_has_had() {
        let start = files("/p/lib/2024/one", "/p/lib/derived/w-thumb-a.jpg");
        let winner = destinations(&start, true);
        let loser = destinations(&start, true);
        let mut seen: HashSet<String> = start.paths().map(str::to_string).collect();
        for path in winner.iter().chain(&loser) {
            assert!(path.ends_with(".locked"), "{path}");
            assert!(seen.insert(path.clone()), "{path} written twice");
        }
        let moved = files(&winner[0], &winner[1]);
        let back = destinations(&moved, false);
        for path in &back {
            assert!(path.ends_with(".sealed"), "{path}");
            assert!(seen.insert(path.clone()), "{path} written twice");
        }
        // Moving across again and again doesn't grow the name.
        let again = destinations(&files(&back[0], &back[1]), true);
        assert_eq!(again[0].len(), winner[0].len());
        assert!(again[0].starts_with("/p/lib/2024/one~"));
        assert!(again[1].starts_with("/p/lib/derived/w-thumb-a~"));
        assert!(again[1].ends_with(".jpg.locked"));
    }
}
