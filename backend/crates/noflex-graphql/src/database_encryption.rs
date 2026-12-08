// SPDX-License-Identifier: AGPL-3.0-only
//
// Whether the server's database is encrypted at rest, and changing it. The
// database is rewritten whole at the next start, before it opens, so the
// server implements `DatabaseEncryptionService`; this module is the API over
// it.

use std::sync::Arc;

use async_graphql::{Context, Object, SimpleObject};

use crate::{access::require_admin, error::gql_err};

/// Whether the database is encrypted at rest, and any change waiting for the
/// next start.
#[derive(SimpleObject, Debug, Clone, PartialEq, Eq)]
pub struct DatabaseEncryption {
    /// Whether the database open now is encrypted, under `database.key` in
    /// the data folder.
    pub encrypted: bool,
    /// What the next start makes it, when a change is waiting; null when
    /// none is.
    pub pending: Option<bool>,
    /// Why the last change failed, which left the database as it was; null
    /// once a change succeeds or another is asked for.
    pub last_error: Option<String>,
}

/// The server's side of database encryption.
pub trait DatabaseEncryptionService: Send + Sync {
    fn status(&self) -> std::io::Result<DatabaseEncryption>;

    /// Records that the next start makes the database `encrypted`, or, when
    /// it already is, that no change is waiting. Clears the last failure
    /// either way.
    ///
    /// # Errors
    /// When the request can't be written to the data folder.
    fn request(&self, encrypted: bool) -> std::io::Result<DatabaseEncryption>;

    /// Starts the server again in this process, which makes the change.
    fn restart(&self);
}

#[derive(Default)]
pub struct DatabaseEncryptionQuery;

#[Object]
impl DatabaseEncryptionQuery {
    /// Whether the database is encrypted at rest. Administrator only.
    async fn database_encryption(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<DatabaseEncryption> {
        require_admin(ctx)?;
        let service = service(ctx)?;
        tokio::task::spawn_blocking(move || service.status())
            .await
            .map_err(gql_err)?
            .map_err(gql_err)
    }
}

#[derive(Default)]
pub struct DatabaseEncryptionMutation;

#[Object]
impl DatabaseEncryptionMutation {
    /// Encrypt the database at rest, or stop. A change restarts the server
    /// in process a moment after answering, and the database is rewritten
    /// whole before it opens again, so the server is unreachable for as long
    /// as copying it takes: ask `serverInfo` until it answers, then
    /// `databaseEncryption` for how it went. A failure leaves the database
    /// and its key as they were and says why in `lastError`. Asking for what
    /// it already is cancels a waiting change. Administrator only.
    async fn set_database_encryption(
        &self,
        ctx: &Context<'_>,
        encrypted: bool,
    ) -> async_graphql::Result<DatabaseEncryption> {
        let user = require_admin(ctx)?;
        let service = service(ctx)?;
        let status = {
            let service = service.clone();
            tokio::task::spawn_blocking(move || service.request(encrypted))
                .await
                .map_err(gql_err)?
                .map_err(gql_err)?
        };
        if status.pending.is_some() {
            tracing::info!(user = %user.user_id, encrypted, "database encryption change requested");
            service.restart();
        }
        Ok(status)
    }
}

fn service(ctx: &Context<'_>) -> async_graphql::Result<Arc<dyn DatabaseEncryptionService>> {
    ctx.data::<Arc<dyn DatabaseEncryptionService>>()
        .cloned()
        .map_err(|_| async_graphql::Error::new("database encryption not configured"))
}
