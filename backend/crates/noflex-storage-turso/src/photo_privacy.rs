// SPDX-License-Identifier: AGPL-3.0-only

//! [`PhotoPrivacyStorage`] for Turso; the SQL is in `repo/photo_privacy.rs`.

use async_trait::async_trait;
use noflex_core::{AlbumId, LibraryId, UserId, WorkId};
use noflex_storage::{
    PhotoPrivacyStorage, StorageError, StorageResult, photo_sharing::PartnerShare,
    photos::PhotoAsset,
};

// `transact!` names `transaction` and `StorageError` as its caller sees them.
use crate::{
    TursoStore,
    repo::photo_privacy as repo,
    transaction::{self, Lane},
};

#[async_trait]
impl PhotoPrivacyStorage for TursoStore {
    async fn photo_album_shares_location(&self, album: AlbumId) -> StorageResult<bool> {
        let (_schema, conn) = self.reader().await?;
        repo::album_shares_location(&conn, album).await
    }

    async fn set_photo_album_shares_location(
        &self,
        album: AlbumId,
        share: bool,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::set_album_location(conn, album, share)
        })
    }

    async fn partner_share_shows_location(&self, owner: UserId) -> StorageResult<bool> {
        let (_schema, conn) = self.reader().await?;
        repo::partner_shares_location(&conn, owner).await
    }

    async fn set_partner_share_location(
        &self,
        owner: UserId,
        partner: UserId,
        share: bool,
    ) -> StorageResult<Option<PartnerShare>> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::set_partner_location(conn, owner, partner, share)
        })
    }

    async fn photo_location_shown(&self, viewer: UserId, work: WorkId) -> StorageResult<bool> {
        let (_schema, conn) = self.reader().await?;
        repo::location_shown(&conn, viewer, work).await
    }

    async fn photo_library_assets(&self, library: LibraryId) -> StorageResult<Vec<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::library_assets(&conn, library).await
    }

    async fn photo_own_album_items(
        &self,
        owner: UserId,
    ) -> StorageResult<Vec<(AlbumId, Vec<WorkId>)>> {
        let (_schema, conn) = self.reader().await?;
        repo::own_album_items(&conn, owner).await
    }
}
