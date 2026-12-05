// SPDX-License-Identifier: AGPL-3.0-only

//! The Locked Folder: photos sealed under a key only their owner's
//! passphrase opens, shown nowhere but here, and here only while the
//! caller's session has it unlocked.

use std::sync::Arc;

use async_graphql::{Context, Object, SimpleObject};
use noflex_core::WorkId;
use noflex_storage::{PhotoAsset, Storage};
use time::OffsetDateTime;

use super::service::{PhotoCaller, PhotoVaultError, PhotoVaultService};
use crate::{access, error::gql_err};

/// What resetting the Locked Folder must be confirmed with, typed.
pub const RESET_CONFIRMATION: &str = "delete my locked photos";

/// The most photos one move takes.
const MAX_MOVE: usize = 500;

pub(super) fn storage<'a>(ctx: &'a Context<'a>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))
}

pub(super) fn vault<'a>(
    ctx: &'a Context<'a>,
) -> async_graphql::Result<&'a Arc<dyn PhotoVaultService>> {
    ctx.data::<Arc<dyn PhotoVaultService>>()
        .map_err(|_| async_graphql::Error::new("Photos isn't available on this server"))
}

/// The caller, their session, and their own Photos library.
pub(super) async fn caller(ctx: &Context<'_>) -> async_graphql::Result<PhotoCaller> {
    let user = access::user(ctx)?;
    let library = storage(ctx)?
        .photo_library_of(user)
        .await
        .map_err(gql_err)?
        .ok_or_else(|| async_graphql::Error::new("you don't have a Photos library"))?;
    Ok(PhotoCaller {
        user,
        session: noflex_storage::access::caller_session(ctx),
        library: library.library_id,
    })
}

/// Whether the caller's session has their Locked Folder open: what lets a
/// locked photo show.
pub(super) fn unlocked(ctx: &Context<'_>, caller: PhotoCaller) -> bool {
    vault(ctx).is_ok_and(|vault| vault.locked_folder_unlocked_until(caller).is_some())
}

/// The caller's Locked Folder, as their session sees it.
#[derive(Debug, Clone, PartialEq, Eq, SimpleObject)]
pub struct PhotoLockedFolder {
    /// Whether it has a passphrase yet.
    pub set_up: bool,
    /// Until when this session has it unlocked; null while it's locked.
    /// Unlocking lasts ten minutes.
    pub unlocked_until: Option<OffsetDateTime>,
}

async fn folder(
    ctx: &Context<'_>,
    caller: PhotoCaller,
) -> async_graphql::Result<PhotoLockedFolder> {
    let set_up = storage(ctx)?
        .photo_locked_key(caller.library)
        .await
        .map_err(gql_err)?
        .is_some();
    Ok(PhotoLockedFolder {
        set_up,
        unlocked_until: vault(ctx)?.locked_folder_unlocked_until(caller),
    })
}

#[derive(Default)]
pub struct LockedFolderQuery;

#[Object]
impl LockedFolderQuery {
    /// The caller's Locked Folder: whether it's set up, and whether this
    /// session has it unlocked.
    async fn photo_locked_folder(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<PhotoLockedFolder> {
        let caller = caller(ctx).await?;
        folder(ctx, caller).await
    }

    /// What's in the caller's Locked Folder, newest first, while this session
    /// has it unlocked; otherwise an error with code `LOCKED_FOLDER_LOCKED`.
    async fn locked_photos(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<PhotoAsset>> {
        let caller = caller(ctx).await?;
        if !unlocked(ctx, caller) {
            return Err(gql_err(PhotoVaultError::Locked));
        }
        storage(ctx)?
            .locked_photo_assets(caller.library)
            .await
            .map_err(gql_err)
    }
}

#[derive(Default)]
pub struct LockedFolderMutation;

#[Object]
impl LockedFolderMutation {
    /// Set up the caller's Locked Folder under `passphrase`, at least six
    /// characters, and unlock it for this session. The passphrase can't be
    /// recovered: forgetting it means resetting the folder, which deletes
    /// what's in it.
    async fn set_up_locked_folder(
        &self,
        ctx: &Context<'_>,
        passphrase: String,
    ) -> async_graphql::Result<PhotoLockedFolder> {
        let caller = caller(ctx).await?;
        vault(ctx)?
            .set_up_locked_folder(caller, &passphrase)
            .await
            .map_err(gql_err)?;
        folder(ctx, caller).await
    }

    /// Unlock the caller's Locked Folder for this session, for ten minutes. A
    /// wrong passphrase is code `WRONG_PASSPHRASE`; five in a row and it
    /// stops listening for a minute (`TOO_MANY_ATTEMPTS`).
    async fn unlock_locked_folder(
        &self,
        ctx: &Context<'_>,
        passphrase: String,
    ) -> async_graphql::Result<PhotoLockedFolder> {
        let caller = caller(ctx).await?;
        vault(ctx)?
            .unlock_locked_folder(caller, &passphrase)
            .await
            .map_err(gql_err)?;
        folder(ctx, caller).await
    }

    /// Lock the caller's Locked Folder now.
    async fn lock_locked_folder(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<PhotoLockedFolder> {
        let caller = caller(ctx).await?;
        vault(ctx)?.lock_locked_folder(caller);
        folder(ctx, caller).await
    }

    /// Change the Locked Folder's passphrase; what's in it stays as it is.
    async fn change_locked_folder_passphrase(
        &self,
        ctx: &Context<'_>,
        current: String,
        new: String,
    ) -> async_graphql::Result<PhotoLockedFolder> {
        let caller = caller(ctx).await?;
        vault(ctx)?
            .change_locked_passphrase(caller, &current, &new)
            .await
            .map_err(gql_err)?;
        folder(ctx, caller).await
    }

    /// Delete the caller's Locked Folder and everything in it, for a
    /// forgotten passphrase. `confirmation` must be "delete my locked
    /// photos", and `password` the caller's account password, as a session
    /// left signed in mustn't be enough to destroy them.
    #[graphql(complexity = "crate::CREDENTIAL_COMPLEXITY")]
    async fn reset_locked_folder(
        &self,
        ctx: &Context<'_>,
        confirmation: String,
        password: String,
    ) -> async_graphql::Result<PhotoLockedFolder> {
        if confirmation.trim() != RESET_CONFIRMATION {
            return Err(async_graphql::Error::new(format!(
                "type \"{RESET_CONFIRMATION}\" to confirm"
            )));
        }
        let caller = caller(ctx).await?;
        let user = storage(ctx)?
            .get_user(caller.user)
            .await
            .map_err(gql_err)?
            .ok_or_else(|| async_graphql::Error::new("user not found"))?;
        crate::profile::confirm_password(ctx, &user, &password).await?;
        vault(ctx)?
            .reset_locked_folder(caller)
            .await
            .map_err(gql_err)?;
        folder(ctx, caller).await
    }

    /// Move photos and videos into the Locked Folder, which must be unlocked:
    /// they leave the timeline and everywhere else. Returns those moved.
    async fn move_photos_to_locked_folder(
        &self,
        ctx: &Context<'_>,
        work_ids: Vec<WorkId>,
    ) -> async_graphql::Result<Vec<WorkId>> {
        move_photos(ctx, work_ids, true).await
    }

    /// Move photos and videos out of the Locked Folder, which must be
    /// unlocked, back to the timeline. Returns those moved.
    async fn move_photos_out_of_locked_folder(
        &self,
        ctx: &Context<'_>,
        work_ids: Vec<WorkId>,
    ) -> async_graphql::Result<Vec<WorkId>> {
        move_photos(ctx, work_ids, false).await
    }
}

async fn move_photos(
    ctx: &Context<'_>,
    works: Vec<WorkId>,
    locked: bool,
) -> async_graphql::Result<Vec<WorkId>> {
    if works.is_empty() || works.len() > MAX_MOVE {
        return Err(async_graphql::Error::new(format!(
            "move 1 to {MAX_MOVE} at a time"
        )));
    }
    let caller = caller(ctx).await?;
    vault(ctx)?
        .move_photos(caller, &works, locked)
        .await
        .map_err(gql_err)
}
