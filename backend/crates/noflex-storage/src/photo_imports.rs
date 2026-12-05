// SPDX-License-Identifier: AGPL-3.0-only

//! Storage-shape types for bringing photos into a Photos library from
//! elsewhere: Google Takeout archives its owner sends, and folders on the
//! server an administrator attaches.

use async_graphql::{Enum, SimpleObject};
use noflex_core::{LibraryId, PhotoFolderId, PhotoImportId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::photos::PhotoLocation;

/// Where an import's photos come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum PhotoImportSource {
    /// Google Takeout archives the library's owner sent.
    Takeout,
    /// A folder on the server an administrator attached.
    Folder,
}

/// How far an import has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum PhotoImportState {
    /// Its archives are still arriving.
    Receiving,
    /// Waiting its turn.
    Queued,
    Running,
    Done,
    /// It stopped partway; `error` says why. What landed stays.
    Failed,
    Cancelled,
}

impl PhotoImportState {
    /// Whether it's over, one way or another.
    pub fn is_finished(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }
}

/// An import into a Photos library, and how it's going.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct PhotoImport {
    pub id: PhotoImportId,
    pub library_id: LibraryId,
    pub source: PhotoImportSource,
    /// The attached folder it reads, for a folder import while the folder is
    /// still attached.
    pub folder_id: Option<PhotoFolderId>,
    pub state: PhotoImportState,
    /// Photos and videos found; null until they've been counted.
    pub total: Option<u32>,
    /// Of those, the ones that landed in the library.
    pub imported: u32,
    /// Of those, the ones the library already had.
    pub skipped: u32,
    /// Of those, the ones that couldn't be read.
    pub failed: u32,
    /// Why it failed, for one that did.
    pub error: Option<String>,
    pub created_at: OffsetDateTime,
    pub finished_at: Option<OffsetDateTime>,
}

/// A Takeout archive an import reads, sealed on disk as it arrives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoImportArchive {
    pub import_id: PhotoImportId,
    /// Its place among the import's archives, from 0.
    pub position: u32,
    pub file_name: String,
    pub size_bytes: u64,
    pub path: String,
}

/// A folder on the server attached to a user's Photos library, for
/// importing from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct AttachedPhotoFolder {
    pub id: PhotoFolderId,
    pub library_id: LibraryId,
    pub path: String,
    pub attached_at: OffsetDateTime,
}

/// What an import knows about a photo that the photo's own bytes may not
/// say: Takeout keeps it beside the file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImportedPhotoDetails {
    /// Kept only where the photo has no place of its own.
    pub location: Option<PhotoLocation>,
    /// Kept only where the photo has no description yet.
    pub description: Option<String>,
    /// Marks it a favorite; never unmarks one.
    pub favorite: bool,
    /// Archives it; never brings one back.
    pub archived: bool,
    /// Albums it was in, by name: it goes into the owner's album of each name,
    /// made if they have none.
    pub albums: Vec<String>,
}

#[async_graphql::ComplexObject]
impl AttachedPhotoFolder {
    /// Its latest import, if any of the library's recent ones read it.
    async fn last_import(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<PhotoImport>> {
        Ok(crate::domain::complex_storage(ctx)?
            .photo_imports(self.library_id, 50)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?
            .into_iter()
            .find(|import| import.folder_id == Some(self.id)))
    }

    /// Whose library it's attached to.
    async fn owner_id(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<noflex_core::UserId>> {
        Ok(crate::domain::complex_storage(ctx)?
            .get_photo_library(self.library_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?
            .map(|library| library.owner_id))
    }
}
