// SPDX-License-Identifier: AGPL-3.0-only
//
// Where the server keeps its data and caches, and moving them. The server
// owns its configuration, so it implements `StorageFolderService`; this
// module is the API over it.

use std::sync::Arc;

use async_graphql::{Context, Enum, ErrorExtensions, Object, SimpleObject};

use crate::{
    access::require_admin,
    error::{ClientError, gql_err},
};

/// A folder the server keeps something in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum StorageFolderKey {
    /// The database, signing key, recordings, and by default optimized
    /// versions. Moved with everything in it when the server restarts.
    Data,
    /// Artwork, search embeddings, subtitles and, by default, transcodes.
    /// Nothing is moved: it fills again as it's needed.
    Cache,
    /// Transcoded segments being played. A fast disk with room helps.
    Transcode,
}

/// Where a location's value comes from, highest precedence first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum ConfigSource {
    /// A `NOFLEX_*` variable in the server's environment, which outranks
    /// every file.
    Environment,
    /// The config file the server writes (`StorageSettings.configFile`).
    ConfigFile,
    /// The system-wide config file (`/etc/noflex/config.toml`).
    SystemFile,
    /// Nothing sets it.
    Default,
}

/// One location: what's in use and what the next start will use.
#[derive(Debug, Clone, SimpleObject)]
pub struct StorageFolder {
    pub key: StorageFolderKey,
    /// In use now.
    pub path: String,
    /// What the next start uses; differs from `path` until a restart.
    pub pending: String,
    /// What it is with nothing set.
    pub default_path: String,
    pub source: ConfigSource,
    /// Whether `setStorageFolder` can change it.
    pub editable: bool,
    /// Why it can't be changed here, and where it can.
    pub locked_reason: Option<String>,
}

/// The server's storage locations and how they can be changed.
#[derive(Debug, Clone, SimpleObject)]
pub struct StorageSettings {
    /// The file changes are written to.
    pub config_file: String,
    /// Whether the server can write `configFile`. Not on NixOS, where it's
    /// part of the system configuration.
    pub config_writable: bool,
    pub locations: Vec<StorageFolder>,
    /// Whether a location changes at the next start. `restartServer` applies
    /// it now.
    pub restart_required: bool,
    /// Why the last start couldn't move the data folder, which then stayed
    /// where it was.
    pub last_error: Option<String>,
}

/// A change `setStorageFolder` refused. Messages are for the administrator.
#[derive(Debug, thiserror::Error)]
pub enum StorageFolderError {
    #[error("{0}")]
    Locked(String),
    #[error("{0}")]
    Invalid(String),
    #[error("The server couldn't save its config file")]
    Write(#[source] std::io::Error),
}

impl ClientError for StorageFolderError {
    fn into_client_error(self) -> async_graphql::Error {
        if let Self::Write(error) = &self {
            tracing::error!(%error, "storage folders: config file not written");
        }
        async_graphql::Error::new(self.to_string())
    }
}

impl StorageFolderError {
    fn code(&self) -> &'static str {
        match self {
            Self::Locked(_) => "LOCATION_LOCKED",
            Self::Invalid(_) => "LOCATION_INVALID",
            Self::Write(_) => "CONFIG_UNWRITABLE",
        }
    }
}

/// The server's side of storage locations.
pub trait StorageFolderService: Send + Sync {
    fn settings(&self) -> StorageSettings;

    /// Saves `path` for `key` to the config file, or removes the setting for
    /// `None`, after checking the server can use it. Takes effect at the
    /// next start.
    ///
    /// # Errors
    ///
    /// When the location is set where the server can't write, `path` isn't
    /// a folder the server can use, or the file can't be saved.
    fn set(
        &self,
        key: StorageFolderKey,
        path: Option<String>,
    ) -> Result<StorageSettings, StorageFolderError>;

    /// Starts the server again in this process, with the config files read
    /// afresh.
    fn restart(&self);
}

#[derive(Default)]
pub struct StorageLocationsQuery;

#[Object]
impl StorageLocationsQuery {
    /// Where the server keeps its data and caches. Administrator only.
    async fn storage_settings(&self, ctx: &Context<'_>) -> async_graphql::Result<StorageSettings> {
        require_admin(ctx)?;
        Ok(service(ctx)?.settings())
    }
}

#[derive(Default)]
pub struct StorageLocationsMutation;

#[Object]
impl StorageLocationsMutation {
    /// Moves a storage location at the next start; a null `path` goes back to
    /// the default. The data folder must be empty or not exist yet, and is
    /// filled from the current one then. Administrator only. Fails with
    /// `LOCATION_LOCKED` where the environment or a read-only file sets it,
    /// `LOCATION_INVALID` for a folder the server can't use, and
    /// `CONFIG_UNWRITABLE`.
    async fn set_storage_folder(
        &self,
        ctx: &Context<'_>,
        key: StorageFolderKey,
        path: Option<String>,
    ) -> async_graphql::Result<StorageSettings> {
        require_admin(ctx)?;
        let service = service(ctx)?;
        tokio::task::spawn_blocking(move || service.set(key, path))
            .await
            .map_err(gql_err)?
            .map_err(|e| {
                tracing::warn!(error = ?e, ?key, "storage location refused");
                let code = e.code();
                gql_err(e).extend_with(|_, ext| ext.set("code", code))
            })
    }

    /// Restarts the server in process, which applies changed storage
    /// locations. It stops answering for a moment, longer while the data
    /// folder moves: ask `serverInfo` until it answers. Administrator only.
    async fn restart_server(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        let user = require_admin(ctx)?;
        tracing::info!(user = %user.user_id, "restart requested");
        service(ctx)?.restart();
        Ok(true)
    }
}

fn service(ctx: &Context<'_>) -> async_graphql::Result<Arc<dyn StorageFolderService>> {
    ctx.data::<Arc<dyn StorageFolderService>>()
        .cloned()
        .map_err(|_| async_graphql::Error::new("storage locations not configured"))
}
