// SPDX-License-Identifier: AGPL-3.0-only

//! Where photos were taken, as their sharing allows, and what a full export
//! of a library reads.
//!
//! An album's members and a partner see where its owner's photos were taken
//! only when the owner turned that on for the album or the share: off, the
//! location fields read null for them and the bytes they download carry
//! none. The owner always sees their own.

use async_trait::async_trait;
use noflex_core::{AlbumId, LibraryId, UserId, WorkId};

use crate::{StorageResult, photo_sharing::PartnerShare, photos::PhotoAsset};

/// The location-sharing and export side of the store.
#[async_trait]
pub trait PhotoPrivacyStorage: Send + Sync {
    /// Whether `album`'s members see where its photos were taken; false for
    /// an album that doesn't exist.
    async fn photo_album_shares_location(&self, album: AlbumId) -> StorageResult<bool>;
    /// Set whether `album`'s members see where its photos were taken. An
    /// unknown album is [`StorageError::NotFound`](crate::StorageError::NotFound).
    async fn set_photo_album_shares_location(
        &self,
        album: AlbumId,
        share: bool,
    ) -> StorageResult<()>;
    /// Whether `owner`'s partner sees where their photos were taken; false
    /// when they share with no one.
    async fn partner_share_shows_location(&self, owner: UserId) -> StorageResult<bool>;
    /// Set whether `owner`'s partner sees where their photos were taken,
    /// returning the share as it now stands; `None`, changing nothing, unless
    /// `owner` shares with `partner`. Sharing with a new partner starts
    /// without it.
    async fn set_partner_share_location(
        &self,
        owner: UserId,
        partner: UserId,
        share: bool,
    ) -> StorageResult<Option<PartnerShare>>;
    /// Whether `viewer` may see where `work` was taken, in its details and in
    /// its files' bytes: its owner always, anyone else only through an album
    /// or a partner share that shows location and grants them the photo.
    async fn photo_location_shown(&self, viewer: UserId, work: WorkId) -> StorageResult<bool>;
    /// Every photo and video of `library` but trashed and locked ones, burst
    /// frames and archived ones included, oldest first.
    async fn photo_library_assets(&self, library: LibraryId) -> StorageResult<Vec<PhotoAsset>>;
    /// The albums `owner` owns, oldest first, each with the photos of
    /// `owner`'s own it holds, as they were added.
    async fn photo_own_album_items(
        &self,
        owner: UserId,
    ) -> StorageResult<Vec<(AlbumId, Vec<WorkId>)>>;
}
