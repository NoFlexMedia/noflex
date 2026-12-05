// SPDX-License-Identifier: AGPL-3.0-only

//! The server's half of the Locked Folder, zip downloads and imports, as
//! `PhotoVaultService` asks for it, and the byte routes that go with them.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    Router, middleware,
    routing::{get, put},
};
use base64::Engine as _;
use noflex_auth::{JwtConfig, auth_middleware};
use noflex_core::{LibraryId, PhotoImportId, WorkId};
use noflex_graphql::photos::{
    PhotoCaller, PhotoVaultError, PhotoVaultService, ServerKeyExport, ServerKeyFile,
};
use noflex_plugin_host::{BackgroundTaskHandle, PressureHandle};
use noflex_storage::{
    AttachedPhotoFolder, PhotoImport, PhotoImportSource, PhotoImportState, Storage, StorageError,
    domain::percent_encode,
};
use time::OffsetDateTime;

use super::{import, ingest::Ingest, keys::KEY_FILE, zip};

/// Wrong passphrases in a row before a library's Locked Folder stops
/// listening for a while.
const MAX_FAILURES: u32 = 5;
const FAILURE_COOLDOWN: Duration = Duration::from_secs(60);

/// How the Locked Folder, downloads and imports are held while the server
/// runs.
pub struct PhotoVault {
    pub(super) storage: Arc<dyn Storage>,
    pub(super) jwt: Arc<JwtConfig>,
    pub(super) ingest: Arc<Ingest>,
    pub(super) downloads: zip::Downloads,
    /// Wrong passphrases in a row per library, and when the last was.
    pub(super) failures: Mutex<HashMap<LibraryId, (u32, Instant)>>,
    /// Woken when an import is queued.
    pub(super) imports_queued: tokio::sync::Notify,
    pub(super) imports_task: BackgroundTaskHandle,
    /// Takeout archives a `PUT` is writing now.
    pub(super) receiving: Mutex<HashSet<(PhotoImportId, u32)>>,
}

impl std::fmt::Debug for PhotoVault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhotoVault").finish_non_exhaustive()
    }
}

impl PhotoVault {
    pub fn new(
        storage: Arc<dyn Storage>,
        jwt: Arc<JwtConfig>,
        ingest: Arc<Ingest>,
        imports_task: BackgroundTaskHandle,
    ) -> Arc<Self> {
        Arc::new(Self {
            storage,
            jwt,
            ingest,
            downloads: zip::Downloads::default(),
            failures: Mutex::default(),
            imports_queued: tokio::sync::Notify::new(),
            imports_task,
            receiving: Mutex::default(),
        })
    }

    /// `/photos/downloads/{ticket}` and `/photos/imports/{id}/archives/{n}`.
    pub fn routes(self: &Arc<Self>) -> Router {
        Router::new()
            .route("/photos/downloads/{ticket}", get(zip::download))
            .route(
                "/photos/imports/{import_id}/archives/{position}",
                put(import::put_archive).head(import::head_archive),
            )
            .with_state(self.clone())
            .layer(middleware::from_fn(auth_middleware))
            .layer(axum::Extension(self.jwt.as_ref().clone()))
            .layer(axum::Extension(self.storage.clone()))
    }

    /// Run imports as they're queued, those a restart cut short first,
    /// holding back between files under `pressure`; lock folders whose
    /// unlock ran out; and remove sealed files nothing refers to any more.
    pub fn spawn(self: &Arc<Self>, pressure: PressureHandle) {
        let vault = self.clone();
        tokio::spawn(async move { vault.run_imports(pressure).await });
        let vault = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(60));
            loop {
                tick.tick().await;
                vault.ingest.unlocks().sweep();
                vault.remove_orphaned_files().await;
            }
        });
    }

    /// Remove sealed files queued for removal, and forget them.
    pub async fn remove_orphaned_files(&self) {
        loop {
            let paths = match self.storage.photo_file_removals(200).await {
                Ok(paths) if !paths.is_empty() => paths,
                Ok(_) => return,
                Err(error) => {
                    tracing::warn!(%error, "photos: listing files to remove failed");
                    return;
                }
            };
            let mut removed = Vec::with_capacity(paths.len());
            for path in paths {
                match tokio::fs::remove_file(&path).await {
                    Ok(()) => removed.push(path),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        removed.push(path);
                    }
                    Err(error) => {
                        tracing::warn!(%error, path, "photos: removing a sealed file failed");
                    }
                }
            }
            if removed.is_empty() {
                return;
            }
            if let Err(error) = self.storage.forget_photo_file_removals(&removed).await {
                tracing::warn!(%error, "photos: forgetting removed files failed");
                return;
            }
        }
    }

    /// `path` with a media token for `target`, signed for `caller`.
    pub(super) fn signed(
        &self,
        caller: PhotoCaller,
        path: &str,
        target: &str,
        ttl: Duration,
    ) -> Result<String, PhotoVaultError> {
        let token =
            noflex_auth::issue_media_token(&self.jwt, caller.user, caller.session, target, ttl)
                .map_err(PhotoVaultError::internal)?;
        Ok(format!("{path}?token={}", percent_encode(&token)))
    }

    /// Fail when `library` has had too many wrong passphrases lately.
    pub(super) fn check_attempts(&self, library: LibraryId) -> Result<(), PhotoVaultError> {
        let failures = self.failures.lock().unwrap_or_else(|p| p.into_inner());
        match failures.get(&library) {
            Some((count, last)) if *count >= MAX_FAILURES && last.elapsed() < FAILURE_COOLDOWN => {
                Err(PhotoVaultError::TooManyAttempts)
            }
            _ => Ok(()),
        }
    }

    pub(super) fn record_attempt(&self, library: LibraryId, ok: bool) {
        let mut failures = self.failures.lock().unwrap_or_else(|p| p.into_inner());
        if ok {
            failures.remove(&library);
        } else {
            let entry = failures.entry(library).or_insert((0, Instant::now()));
            if entry.1.elapsed() >= FAILURE_COOLDOWN {
                entry.0 = 0;
            }
            entry.0 += 1;
            entry.1 = Instant::now();
        }
    }
}

pub(super) fn storage_error(error: StorageError) -> PhotoVaultError {
    match error {
        StorageError::NotFound => PhotoVaultError::NotFound,
        StorageError::InvalidInput(message) => PhotoVaultError::Invalid(message),
        error => PhotoVaultError::internal(error),
    }
}

#[async_trait::async_trait]
impl PhotoVaultService for PhotoVault {
    async fn set_up_locked_folder(
        &self,
        caller: PhotoCaller,
        passphrase: &str,
    ) -> Result<OffsetDateTime, PhotoVaultError> {
        self.set_up(caller, passphrase).await
    }

    async fn change_locked_passphrase(
        &self,
        caller: PhotoCaller,
        current: &str,
        new: &str,
    ) -> Result<(), PhotoVaultError> {
        self.change_passphrase(caller, current, new).await
    }

    async fn reset_locked_folder(&self, caller: PhotoCaller) -> Result<u32, PhotoVaultError> {
        self.reset(caller).await
    }

    async fn unlock_locked_folder(
        &self,
        caller: PhotoCaller,
        passphrase: &str,
    ) -> Result<OffsetDateTime, PhotoVaultError> {
        self.unlock(caller, passphrase).await
    }

    fn lock_locked_folder(&self, caller: PhotoCaller) {
        if let Some(session) = caller.session {
            self.ingest.unlocks().remove(session);
        }
    }

    fn locked_folder_unlocked_until(&self, caller: PhotoCaller) -> Option<OffsetDateTime> {
        self.ingest
            .unlocks()
            .until(caller.user, caller.session, caller.library)
    }

    async fn move_photos(
        &self,
        caller: PhotoCaller,
        works: &[WorkId],
        locked: bool,
    ) -> Result<Vec<WorkId>, PhotoVaultError> {
        self.move_assets(caller, works, locked).await
    }

    fn photo_download_url(
        &self,
        caller: PhotoCaller,
        works: Vec<WorkId>,
        name: &str,
    ) -> Result<String, PhotoVaultError> {
        if works.is_empty() || works.len() > zip::MAX_DOWNLOAD {
            return Err(PhotoVaultError::Invalid(format!(
                "a download takes 1 to {} photos",
                zip::MAX_DOWNLOAD
            )));
        }
        let ticket = self
            .downloads
            .prepare(caller.user, caller.session, works, name.to_string())
            .map_err(PhotoVaultError::internal)?;
        self.signed(
            caller,
            &format!("/photos/downloads/{ticket}"),
            &zip::download_token_target(&ticket),
            zip::DOWNLOAD_TTL,
        )
    }

    async fn begin_takeout_import(
        &self,
        caller: PhotoCaller,
        archives: &[(String, u64)],
    ) -> Result<(PhotoImport, Vec<String>), PhotoVaultError> {
        self.begin_takeout(caller, archives).await
    }

    async fn import_photo_folder(
        &self,
        folder: &AttachedPhotoFolder,
    ) -> Result<PhotoImport, PhotoVaultError> {
        let import = PhotoImport {
            id: PhotoImportId::new(),
            library_id: folder.library_id,
            source: PhotoImportSource::Folder,
            folder_id: Some(folder.id),
            state: PhotoImportState::Queued,
            total: None,
            imported: 0,
            skipped: 0,
            failed: 0,
            error: None,
            created_at: OffsetDateTime::now_utc(),
            finished_at: None,
        };
        self.storage
            .create_photo_import(&import, &[])
            .await
            .map_err(storage_error)?;
        self.imports_queued.notify_one();
        Ok(import)
    }

    async fn cancel_photo_import(
        &self,
        import: PhotoImportId,
    ) -> Result<PhotoImport, PhotoVaultError> {
        self.cancel_import(import).await
    }

    fn server_key_files(&self) -> Vec<ServerKeyFile> {
        let path = self.ingest.keys().path();
        let database = database_key_path(self.ingest.keys().path());
        vec![
            ServerKeyFile {
                name: crate::database_key::KEY_FILE.to_string(),
                path: database.display().to_string(),
                protects: "The database: every account, library, watch history and what each \
                           photo says about itself, and its backups"
                    .to_string(),
                exists: database.exists(),
            },
            ServerKeyFile {
                name: KEY_FILE.to_string(),
                path: path.display().to_string(),
                protects: "Every photo and video in every Photos library, and each Locked \
                           Folder's passphrase check"
                    .to_string(),
                exists: path.exists(),
            },
        ]
    }

    async fn export_server_keys(&self) -> Result<Vec<ServerKeyExport>, PhotoVaultError> {
        let encode = |key: &noflex_crypto::SecretKey| {
            base64::engine::general_purpose::STANDARD.encode(key.as_bytes())
        };
        let mut keys = Vec::new();
        let database = database_key_path(self.ingest.keys().path());
        // A database made before encryption has no key to back up.
        if database.exists() {
            keys.push(ServerKeyExport {
                name: crate::database_key::KEY_FILE.to_string(),
                base64: encode(
                    &noflex_crypto::SecretKey::load(&database)
                        .map_err(PhotoVaultError::internal)?,
                ),
            });
        }
        if let Some(key) = self.ingest.keys().current() {
            keys.push(ServerKeyExport {
                name: KEY_FILE.to_string(),
                base64: encode(&key),
            });
        }
        Ok(keys)
    }
}

/// `database.key`, beside `photos.key` in the data folder.
fn database_key_path(photos_key: &std::path::Path) -> std::path::PathBuf {
    photos_key
        .parent()
        .unwrap_or(std::path::Path::new("."))
        .join(crate::database_key::KEY_FILE)
}
