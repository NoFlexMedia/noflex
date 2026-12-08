// SPDX-License-Identifier: AGPL-3.0-only

//! Live notifications for Photos background work: settled thumbnails/previews,
//! rendered edits, Google Takeout / server-folder imports, and library encryption
//! conversions. Subscribers read initial state once on subscribe, then react
//! only when an update reaches them, with per-user visibility checks on every
//! event.

use std::{pin::Pin, sync::Arc};

use async_graphql::{Context, Enum, SimpleObject};
use futures::Stream;
use noflex_core::{LibraryId, SessionId, WorkId};
use noflex_storage::{PhotoConversion, PhotoImport, Storage};
use tokio::sync::broadcast;

use super::{
    service::{PhotoCaller, PhotoVaultService},
    storage,
};
use crate::{access, error::gql_err};

/// What background change happened to a photo asset.
#[derive(Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhotoLibraryUpdateKind {
    /// Its thumbnail, preview, or ThumbHash just finished deriving.
    AssetDerived,
    /// Its background still-image edit render just settled or cleared.
    EditSettled,
}

/// Pushed by `Subscription.photoLibraryEvents` when a visible photo finishes
/// background derivation or edit rendering.
#[derive(SimpleObject, Clone, Debug, PartialEq, Eq)]
pub struct PhotoLibraryUpdate {
    pub library_id: LibraryId,
    pub kind: PhotoLibraryUpdateKind,
    pub work_id: WorkId,
    pub month: Option<String>,
}

/// Pushed by `Subscription.photoConversion` with the current encryption mode and
/// conversion progress (`null` conversion once every file matches `encrypted`).
#[derive(SimpleObject, Clone, Debug, PartialEq, Eq)]
pub struct PhotoLibraryConversion {
    pub library_id: LibraryId,
    pub encrypted: bool,
    pub conversion: Option<PhotoConversion>,
}

/// Process-wide bus for pushed Photos background updates.
#[derive(Debug, Clone)]
pub struct PhotoEventsBus {
    library: broadcast::Sender<PhotoLibraryUpdate>,
    imports: broadcast::Sender<LibraryId>,
    conversion: broadcast::Sender<LibraryId>,
}

impl Default for PhotoEventsBus {
    fn default() -> Self {
        Self {
            library: broadcast::channel(256).0,
            imports: broadcast::channel(128).0,
            conversion: broadcast::channel(128).0,
        }
    }
}

impl PhotoEventsBus {
    pub fn emit_library(&self, update: PhotoLibraryUpdate) {
        let _ = self.library.send(update);
    }

    pub fn emit_import_changed(&self, library_id: LibraryId) {
        let _ = self.imports.send(library_id);
    }

    pub fn emit_conversion_changed(&self, library_id: LibraryId) {
        let _ = self.conversion.send(library_id);
    }

    pub fn subscribe_library(&self) -> broadcast::Receiver<PhotoLibraryUpdate> {
        self.library.subscribe()
    }

    pub fn subscribe_imports(&self) -> broadcast::Receiver<LibraryId> {
        self.imports.subscribe()
    }

    pub fn subscribe_conversion(&self) -> broadcast::Receiver<LibraryId> {
        self.conversion.subscribe()
    }
}

pub(crate) fn conversion_changed(ctx: &Context<'_>, library_id: LibraryId) {
    if let Some(bus) = ctx.data_opt::<Arc<PhotoEventsBus>>() {
        bus.emit_conversion_changed(library_id);
    }
}

fn bus(ctx: &Context<'_>) -> async_graphql::Result<Arc<PhotoEventsBus>> {
    ctx.data::<Arc<PhotoEventsBus>>()
        .map(Arc::clone)
        .map_err(|_| async_graphql::Error::new("photo events not configured"))
}

async fn can_see_update(
    storage: &Arc<dyn Storage>,
    vault: Option<&Arc<dyn PhotoVaultService>>,
    user: noflex_core::UserId,
    session: Option<SessionId>,
    own_library: Option<LibraryId>,
    update: &PhotoLibraryUpdate,
) -> bool {
    if storage
        .accessible_work_ids(user, &[update.work_id])
        .await
        .is_ok_and(|visible| visible.contains(&update.work_id))
    {
        return true;
    }
    let (Some(library), Some(vault)) = (own_library, vault) else {
        return false;
    };
    if update.library_id != library {
        return false;
    }
    let caller = PhotoCaller {
        user,
        session,
        library,
    };
    if vault.locked_folder_unlocked_until(caller).is_none() {
        return false;
    }
    storage
        .get_photo_asset(update.work_id)
        .await
        .ok()
        .flatten()
        .is_some_and(|asset| asset.locked && asset.library_id == library)
}

/// `Subscription.photoLibraryEvents`: pushes an update whenever a photo visible
/// to the caller finishes deriving its pictures or settling an edit.
pub(crate) fn library_stream(
    ctx: &Context<'_>,
) -> async_graphql::Result<Pin<Box<dyn Stream<Item = PhotoLibraryUpdate> + Send + 'static>>> {
    let user = access::user(ctx)?;
    let session = noflex_storage::access::caller_session(ctx);
    let storage = Arc::clone(storage(ctx)?);
    let vault = ctx.data_opt::<Arc<dyn PhotoVaultService>>().cloned();
    let mut rx = bus(ctx)?.subscribe_library();
    Ok(Box::pin(async_stream::stream! {
        let own_library = storage
            .photo_library_of(user)
            .await
            .ok()
            .flatten()
            .map(|lib| lib.library_id);
        loop {
            match rx.recv().await {
                Ok(update) => {
                    if can_see_update(
                        &storage,
                        vault.as_ref(),
                        user,
                        session,
                        own_library,
                        &update,
                    )
                    .await
                    {
                        yield update;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    }))
}

/// `Subscription.photoImports`: the caller's latest imports now, and again
/// whenever any import for their Photos library changes.
pub(crate) fn imports_stream(
    ctx: &Context<'_>,
) -> async_graphql::Result<Pin<Box<dyn Stream<Item = Vec<PhotoImport>> + Send + 'static>>> {
    let user = access::user(ctx)?;
    let storage = Arc::clone(storage(ctx)?);
    // Subscribe before reading initial state so no change is missed in between.
    let mut rx = bus(ctx)?.subscribe_imports();
    Ok(Box::pin(async_stream::stream! {
        let Some(library) = storage.photo_library_of(user).await.ok().flatten() else {
            yield Vec::new();
            return;
        };
        let library_id = library.library_id;
        let mut last: Option<Vec<PhotoImport>> = None;
        loop {
            match storage.photo_imports(library_id, 20).await {
                Ok(rows) => {
                    if last.as_ref() != Some(&rows) {
                        last = Some(rows.clone());
                        yield rows;
                    }
                }
                Err(error) => {
                    tracing::warn!(library = %library_id, %error, "photo imports: read failed");
                }
            }
            loop {
                match rx.recv().await {
                    Ok(changed) if changed == library_id => break,
                    Ok(_) => continue,
                    Err(broadcast::error::RecvError::Lagged(_)) => break,
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        }
    }))
}

async fn conversion_snapshot(
    storage: &Arc<dyn Storage>,
    library_id: LibraryId,
) -> Result<Option<PhotoLibraryConversion>, noflex_storage::StorageError> {
    let Some(library) = storage.get_photo_library(library_id).await? else {
        return Ok(None);
    };
    let progress = storage.photo_conversion(library_id).await?;
    Ok(Some(PhotoLibraryConversion {
        library_id,
        encrypted: library.encrypted,
        conversion: (progress.remaining > 0).then_some(progress),
    }))
}

/// `Subscription.photoConversion`: the caller's library encryption conversion
/// status now, and again whenever its progress or encryption setting changes.
pub(crate) async fn conversion_stream(
    ctx: &Context<'_>,
) -> async_graphql::Result<Pin<Box<dyn Stream<Item = PhotoLibraryConversion> + Send + 'static>>> {
    let user = access::user(ctx)?;
    let storage = Arc::clone(storage(ctx)?);
    let mut rx = bus(ctx)?.subscribe_conversion();
    let library = storage
        .photo_library_of(user)
        .await
        .map_err(gql_err)?
        .ok_or_else(|| async_graphql::Error::new("you don't have a Photos library"))?;
    let library_id = library.library_id;
    Ok(Box::pin(async_stream::stream! {
        let mut last: Option<PhotoLibraryConversion> = None;
        loop {
            match conversion_snapshot(&storage, library_id).await {
                Ok(Some(snapshot)) => {
                    if last.as_ref() != Some(&snapshot) {
                        last = Some(snapshot.clone());
                        yield snapshot;
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    tracing::warn!(library = %library_id, %error, "photo conversion: read failed");
                }
            }
            loop {
                match rx.recv().await {
                    Ok(changed) if changed == library_id => break,
                    Ok(_) => continue,
                    Err(broadcast::error::RecvError::Lagged(_)) => break,
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        }
    }))
}
