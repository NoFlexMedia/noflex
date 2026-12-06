// SPDX-License-Identifier: AGPL-3.0-only

//! Whether those a library is shared with see where its photos were taken.
//!
//! An album's members and a partner get photos without location unless its
//! owner turns it on for that album or share: `location` reads null for
//! them, places and the map never list another's photos, and the bytes
//! they're served have it stripped (`noflex-server`'s byte routes).

use async_graphql::{Context, Object};
use noflex_core::AlbumId;
use noflex_storage::{PartnerShare, PhotoAlbum};

use super::{albums::owned_album, storage};
use crate::{access, error::gql_err};

#[derive(Default)]
pub struct PhotoPrivacyMutation;

#[Object]
impl PhotoPrivacyMutation {
    /// Whether an album's members see where its photos were taken, in their
    /// details and in the files they open or download. Off by default.
    /// Owner only.
    async fn set_photo_album_share_location(
        &self,
        ctx: &Context<'_>,
        id: AlbumId,
        share_location: bool,
    ) -> async_graphql::Result<PhotoAlbum> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        let album = owned_album(storage, id, user).await?;
        storage
            .set_photo_album_shares_location(album.id, share_location)
            .await
            .map_err(gql_err)?;
        Ok(album)
    }

    /// Whether the caller's partner sees where their photos were taken, in
    /// their details and in the files they open or download. Off by default.
    async fn set_partner_share_location(
        &self,
        ctx: &Context<'_>,
        share_location: bool,
    ) -> async_graphql::Result<PartnerShare> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        let not_sharing =
            || async_graphql::Error::new("you aren't sharing your library with anyone");
        let share = storage
            .partner_share_of(user)
            .await
            .map_err(gql_err)?
            .ok_or_else(not_sharing)?;
        storage
            .set_partner_share_location(user, share.partner_id, share_location)
            .await
            .map_err(gql_err)?
            .ok_or_else(not_sharing)
    }
}
