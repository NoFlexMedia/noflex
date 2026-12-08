// SPDX-License-Identifier: AGPL-3.0-only

//! Whether a Photos library's files are encrypted on disk: chosen when it's
//! made, changed by its owner, and required by an administrator if they
//! say so. A change converts the library's files in the server's
//! background, which `PhotoConversionWake` starts at once.

use std::sync::Arc;

use async_graphql::Context;
use noflex_storage::{PhotoLibrary, Storage};
use tokio::sync::Notify;

use super::{gql_err, policy_of};

/// Tells the server's converter a library's setting changed. Absent, it
/// finds out on its next round.
#[derive(Clone, Default)]
pub struct PhotoConversionWake(Arc<Notify>);

impl PhotoConversionWake {
    pub fn wake(&self) {
        self.0.notify_one();
    }

    /// Wait for the next wake, or one that came while nobody waited.
    pub async fn woken(&self) {
        self.0.notified().await;
    }
}

fn wake(ctx: &Context<'_>) {
    if let Some(wake) = ctx.data_opt::<PhotoConversionWake>() {
        wake.wake();
    }
}

/// Refuses an unencrypted library to a user whose administrator requires
/// encryption.
pub(super) async fn check_allowed(
    storage: &Arc<dyn Storage>,
    owner: noflex_core::UserId,
    encrypted: bool,
) -> async_graphql::Result<()> {
    if !encrypted && policy_of(storage, owner).await?.require_encryption {
        return Err(async_graphql::Error::new(
            "an administrator requires your photos to be encrypted on disk",
        ));
    }
    Ok(())
}

/// Set `photos` to `encrypted`, converting its files if that's a change.
pub(super) async fn set(
    ctx: &Context<'_>,
    storage: &Arc<dyn Storage>,
    photos: &mut PhotoLibrary,
    encrypted: bool,
) -> async_graphql::Result<()> {
    if photos.encrypted == encrypted {
        return Ok(());
    }
    check_allowed(storage, photos.owner_id, encrypted).await?;
    photos.encrypted = encrypted;
    storage
        .update_photo_library(photos)
        .await
        .map_err(gql_err)?;
    wake(ctx);
    super::events::conversion_changed(ctx, photos.library_id);
    Ok(())
}
