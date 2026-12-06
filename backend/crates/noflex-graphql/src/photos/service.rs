// SPDX-License-Identifier: AGPL-3.0-only

//! What the Photos resolvers need the server for beyond storage: keys held
//! in memory, sealed files on disk, signed byte URLs and background imports.

use async_graphql::{Enum, ErrorExtensions as _, SimpleObject};
use noflex_core::{LibraryId, PhotoImportId, SessionId, UserId, WorkId};
use noflex_storage::{AttachedPhotoFolder, PhotoImport};
use time::OffsetDateTime;

use crate::error::{ClientError, internal};

/// Who is asking about their own Photos library, from which session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhotoCaller {
    pub user: UserId,
    /// Unlocks are held per session; a caller without one (an API key) can't
    /// unlock.
    pub session: Option<SessionId>,
    pub library: LibraryId,
}

/// What a download leaves out of its files, rewriting only their metadata:
/// the pictures and videos themselves are copied as they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Enum)]
pub enum PhotoStrip {
    /// Where they were taken: GPS and the places named in their metadata.
    Location,
    /// Everything but what they need to show right (orientation, colour
    /// profile, HDR gain map, the layout of a motion photo): location,
    /// camera, dates, descriptions.
    All,
}

/// How a download is put together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PhotoDownloadOptions {
    /// What to leave out of the files, beyond what a share already leaves
    /// out for the caller; `None` keeps what they may see.
    pub strip: Option<PhotoStrip>,
    /// A full export: each photo with its companions and a Takeout-style
    /// sidecar under `Photos from YYYY/`, and a `metadata.json` per album.
    pub export: bool,
}

/// What can go wrong with the Locked Folder, downloads and imports.
#[derive(Debug, thiserror::Error)]
pub enum PhotoVaultError {
    #[error("the Locked Folder isn't set up")]
    NotSetUp,
    #[error("the Locked Folder is already set up")]
    AlreadySetUp,
    #[error("that passphrase isn't right")]
    WrongPassphrase,
    #[error("too many wrong passphrases; try again in a minute")]
    TooManyAttempts,
    #[error("unlock the Locked Folder first")]
    Locked,
    #[error("the Locked Folder can only be unlocked from a signed-in session")]
    NoSession,
    #[error("{0}")]
    Invalid(String),
    #[error("not found")]
    NotFound,
    #[error(transparent)]
    Internal(Box<dyn std::error::Error + Send + Sync>),
}

impl PhotoVaultError {
    pub fn internal(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Self {
        Self::Internal(error.into())
    }

    fn code(&self) -> &'static str {
        match self {
            Self::NotSetUp => "LOCKED_FOLDER_NOT_SET_UP",
            Self::AlreadySetUp => "LOCKED_FOLDER_SET_UP",
            Self::WrongPassphrase => "WRONG_PASSPHRASE",
            Self::TooManyAttempts => "TOO_MANY_ATTEMPTS",
            Self::Locked => "LOCKED_FOLDER_LOCKED",
            Self::NoSession => "NO_SESSION",
            Self::Invalid(_) => "INVALID_INPUT",
            Self::NotFound => "NOT_FOUND",
            Self::Internal(_) => "INTERNAL",
        }
    }
}

impl ClientError for PhotoVaultError {
    fn into_client_error(self) -> async_graphql::Error {
        if let Self::Internal(error) = self {
            return internal(error);
        }
        let code = self.code();
        async_graphql::Error::new(self.to_string()).extend_with(|_, e| e.set("code", code))
    }
}

/// A file the server can't run without, as an administrator backs it up.
#[derive(Debug, Clone, PartialEq, Eq, SimpleObject)]
pub struct ServerKeyFile {
    /// Its file name, as it must be put back.
    pub name: String,
    /// Where it is on the server.
    pub path: String,
    /// What's lost with it.
    pub protects: String,
    /// Whether it's been made yet; one that hasn't protects nothing so far.
    pub exists: bool,
}

/// A server key file's contents, for saving somewhere safe.
#[derive(Debug, Clone, PartialEq, Eq, SimpleObject)]
pub struct ServerKeyExport {
    pub name: String,
    /// The file's bytes, base64.
    pub base64: String,
}

/// The server's half of Photos' Locked Folder, downloads and imports.
/// Callers have checked who may act on what; the implementor holds the
/// keys and the files.
#[async_trait::async_trait]
pub trait PhotoVaultService: Send + Sync {
    /// Set up the caller's Locked Folder under `passphrase`, leaving it
    /// unlocked for their session; returns until when.
    async fn set_up_locked_folder(
        &self,
        caller: PhotoCaller,
        passphrase: &str,
    ) -> Result<OffsetDateTime, PhotoVaultError>;
    async fn change_locked_passphrase(
        &self,
        caller: PhotoCaller,
        current: &str,
        new: &str,
    ) -> Result<(), PhotoVaultError>;
    /// Delete the caller's Locked Folder and everything in it. Returns how
    /// many photos and videos went.
    async fn reset_locked_folder(&self, caller: PhotoCaller) -> Result<u32, PhotoVaultError>;
    /// Unlock the caller's Locked Folder for their session; returns until
    /// when.
    async fn unlock_locked_folder(
        &self,
        caller: PhotoCaller,
        passphrase: &str,
    ) -> Result<OffsetDateTime, PhotoVaultError>;
    fn lock_locked_folder(&self, caller: PhotoCaller);
    /// Until when the caller's session has their Locked Folder unlocked.
    fn locked_folder_unlocked_until(&self, caller: PhotoCaller) -> Option<OffsetDateTime>;
    /// Move `works` of the caller's library into the Locked Folder or out of
    /// it, sealing their files again. Returns those moved; any already there
    /// or not the caller's are passed over.
    async fn move_photos(
        &self,
        caller: PhotoCaller,
        works: &[WorkId],
        locked: bool,
    ) -> Result<Vec<WorkId>, PhotoVaultError>;
    /// A signed URL that streams `works` as a zip called `name`, put
    /// together as `options` say.
    fn photo_download_url(
        &self,
        caller: PhotoCaller,
        works: Vec<WorkId>,
        name: &str,
        options: PhotoDownloadOptions,
    ) -> Result<String, PhotoVaultError>;
    /// Start a Takeout import of archives with these names and sizes;
    /// returns it, and a signed URL to `PUT` each archive to, in order. It
    /// runs once they've all arrived.
    async fn begin_takeout_import(
        &self,
        caller: PhotoCaller,
        archives: &[(String, u64)],
    ) -> Result<(PhotoImport, Vec<String>), PhotoVaultError>;
    /// Queue an import of what `folder` holds that its library hasn't.
    async fn import_photo_folder(
        &self,
        folder: &AttachedPhotoFolder,
    ) -> Result<PhotoImport, PhotoVaultError>;
    async fn cancel_photo_import(
        &self,
        import: PhotoImportId,
    ) -> Result<PhotoImport, PhotoVaultError>;
    /// The key files the server can't run without.
    fn server_key_files(&self) -> Vec<ServerKeyFile>;
    /// Every one of them that exists, for backing up.
    async fn export_server_keys(&self) -> Result<Vec<ServerKeyExport>, PhotoVaultError>;
}
