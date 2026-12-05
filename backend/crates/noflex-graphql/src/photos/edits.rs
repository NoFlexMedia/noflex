// SPDX-License-Identifier: AGPL-3.0-only

//! Editing a photo without touching its original: a recipe the server
//! renders as the photo's Edited edition, and reverting it.

use async_graphql::{Context, Object};
use noflex_core::WorkId;
use noflex_storage::{PhotoAsset, PhotoEditRecipe, PhotoMedia};
use time::OffsetDateTime;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use super::{own_library, storage};
use crate::{access, error::gql_err};

/// Tells the server's edit renderer a work's edit was saved or reverted, to
/// render it and sweep up what the last one left. Absent, edits wait for
/// its next round.
#[derive(Clone)]
pub struct PhotoEditWake(UnboundedSender<WorkId>);

impl PhotoEditWake {
    /// A wake, and the receiver the renderer listens on.
    pub fn channel() -> (Self, UnboundedReceiver<WorkId>) {
        let (sender, receiver) = unbounded_channel();
        (Self(sender), receiver)
    }
}

fn wake(ctx: &Context<'_>, work: WorkId) {
    if let Some(wake) = ctx.data_opt::<PhotoEditWake>() {
        let _ = wake.0.send(work);
    }
}

/// The caller's own photo `work`, which only its owner edits, and not while
/// it's in the Locked Folder.
async fn own_asset(ctx: &Context<'_>, work: WorkId) -> async_graphql::Result<PhotoAsset> {
    let storage = storage(ctx)?;
    let library = own_library(storage, access::user(ctx)?).await?;
    let asset = storage
        .get_photo_asset(work)
        .await
        .map_err(gql_err)?
        .filter(|asset| asset.library_id == library.library_id)
        .ok_or_else(|| async_graphql::Error::new("photo not found"))?;
    if asset.locked {
        return Err(async_graphql::Error::new(
            "a photo in the Locked Folder isn't edited; move it out first",
        ));
    }
    Ok(asset)
}

#[derive(Default)]
pub struct PhotoEditsMutation;

#[Object]
impl PhotoEditsMutation {
    /// Save how one of the caller's photos is edited, replacing any edit it
    /// had; the original is never changed. A still's Edited picture is made
    /// in the background (`edit.state` is `PENDING` until it is), and its
    /// thumbnail, preview and ThumbHash follow it. A video's edit is a trim,
    /// applied as it plays. A recipe that changes nothing reverts.
    async fn save_photo_edit(
        &self,
        ctx: &Context<'_>,
        work_id: WorkId,
        recipe: PhotoEditRecipe,
    ) -> async_graphql::Result<PhotoAsset> {
        let asset = own_asset(ctx, work_id).await?;
        let video = asset.media == PhotoMedia::Video;
        recipe.validate(video).map_err(async_graphql::Error::new)?;
        let storage = storage(ctx)?;
        let unchanged = if video {
            recipe.trim.is_none()
        } else {
            !recipe.changes_pixels()
        };
        if unchanged {
            storage.revert_photo_edit(work_id).await.map_err(gql_err)?;
        } else {
            storage
                .save_photo_edit(work_id, &recipe, OffsetDateTime::now_utc())
                .await
                .map_err(gql_err)?;
        }
        wake(ctx, work_id);
        storage
            .get_photo_asset(work_id)
            .await
            .map_err(gql_err)?
            .ok_or_else(|| async_graphql::Error::new("photo not found"))
    }

    /// Drop the edit of one of the caller's photos, showing its original
    /// again. Returns the photo as it now is.
    async fn revert_photo_edit(
        &self,
        ctx: &Context<'_>,
        work_id: WorkId,
    ) -> async_graphql::Result<PhotoAsset> {
        let mut asset = own_asset(ctx, work_id).await?;
        storage(ctx)?
            .revert_photo_edit(work_id)
            .await
            .map_err(gql_err)?;
        wake(ctx, work_id);
        asset.edit = None;
        Ok(asset)
    }
}
