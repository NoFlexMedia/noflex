// SPDX-License-Identifier: AGPL-3.0-only

//! How each photo is kept: optimized or as its original.

use std::sync::Arc;

use async_graphql::{Context, Object};
use noflex_core::{AlbumId, UserId, WorkId};
use noflex_storage::{
    PhotoAlbum, PhotoServerSettings, Storage,
    photos::{PhotoAsset, PhotoFidelity, PhotoLibrary},
};
use time::OffsetDateTime;

use crate::access;

/// The most assets one `setPhotoFidelity` changes.
const MAX_ASSETS: usize = 1000;

fn gql_err(e: impl std::fmt::Display) -> async_graphql::Error {
    async_graphql::Error::new(e.to_string())
}

/// When an original that comes to be optimized now is discarded: after
/// the library's grace period, which the administrator's bounds.
pub(crate) fn discard_at(ctx: &Context<'_>, library: &PhotoLibrary) -> OffsetDateTime {
    let most = ctx
        .data_opt::<PhotoServerSettings>()
        .copied()
        .unwrap_or_default()
        .original_grace_days;
    let days = library.original_grace_days.unwrap_or(most).min(most);
    OffsetDateTime::now_utc() + time::Duration::days(i64::from(days))
}

/// Resolve again how `owner`'s photos are kept, after a rule above them
/// changed. A user without a library has nothing to resolve.
pub(crate) async fn refresh_library_of(
    ctx: &Context<'_>,
    owner: UserId,
) -> async_graphql::Result<()> {
    let storage = ctx
        .data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))?;
    let Some(library) = storage.photo_library_of(owner).await.map_err(gql_err)? else {
        return Ok(());
    };
    storage
        .refresh_photo_fidelity(library.library_id, discard_at(ctx, &library))
        .await
        .map_err(gql_err)
}

#[derive(Default)]
pub struct PhotoSaverMutation;

#[Object]
impl PhotoSaverMutation {
    /// Set how the caller's photos and videos `workIds` are kept, each on its
    /// own; null leaves each to its library's rules again. At most 1000 at
    /// once; ones that aren't the caller's are skipped.
    ///
    /// How an asset is kept is the first of: its own fidelity, its albums'
    /// rule, the rule of the device folder it was uploaded from, and its
    /// library's default. Without an administrator's leave to keep
    /// originals, everything is `OPTIMIZED`. An asset that comes to be
    /// `ORIGINAL` during its grace period keeps its original; once the
    /// original is discarded, uploading it again brings it back.
    async fn set_photo_fidelity(
        &self,
        ctx: &Context<'_>,
        work_ids: Vec<WorkId>,
        fidelity: Option<PhotoFidelity>,
    ) -> async_graphql::Result<Vec<PhotoAsset>> {
        if work_ids.len() > MAX_ASSETS {
            return Err(async_graphql::Error::new(format!(
                "change at most {MAX_ASSETS} at once"
            )));
        }
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let library = storage
            .photo_library_of(access::user(ctx)?)
            .await
            .map_err(gql_err)?
            .ok_or_else(|| async_graphql::Error::new("you don't have a Photos library"))?;
        storage
            .set_photo_fidelity(
                library.library_id,
                &work_ids,
                fidelity,
                discard_at(ctx, &library),
            )
            .await
            .map_err(gql_err)
    }

    /// Set how the caller's photos in album `id` are kept; null leaves them
    /// to their other rules. An album's rule comes after a photo's own and
    /// before its device folder's; where albums disagree, `ORIGINAL` wins.
    /// Others' photos in a shared album keep their own owners' rules. Owner
    /// only.
    async fn set_photo_album_fidelity(
        &self,
        ctx: &Context<'_>,
        id: AlbumId,
        fidelity: Option<PhotoFidelity>,
    ) -> async_graphql::Result<PhotoAlbum> {
        let user = access::user(ctx)?;
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let album = storage
            .get_photo_album(id)
            .await
            .map_err(gql_err)?
            .filter(|album| album.owner_id == user)
            .ok_or_else(|| async_graphql::Error::new("only the album's owner can do that"))?;
        let album = storage
            .update_photo_album(&PhotoAlbum {
                fidelity,
                updated_at: OffsetDateTime::now_utc(),
                ..album
            })
            .await
            .map_err(gql_err)?;
        refresh_library_of(ctx, user).await?;
        Ok(album)
    }
}
