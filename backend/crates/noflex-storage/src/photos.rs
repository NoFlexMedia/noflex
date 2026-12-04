// SPDX-License-Identifier: AGPL-3.0-only

//! Storage-shape types for Photos: each user's own private library and
//! what an administrator lets them do with it.

use async_graphql::{Enum, SimpleObject};
use noflex_core::{LibraryId, UserId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

/// What an administrator lets a user do with Photos.
///
/// A user an administrator hasn't set one for can't create a library;
/// administrators may create one regardless.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct PhotoPolicy {
    pub user_id: UserId,
    /// Whether the user may create their own Photos library.
    pub can_create_library: bool,
    /// Bytes the user's photos may take up; null is no limit.
    pub quota_bytes: Option<u64>,
    /// Whether the user may keep originals. Without it every photo is kept
    /// only as its optimized copy once the grace period ends.
    pub allow_original: bool,
    /// Whether previews may be made ahead of time. Without it they're made
    /// when first asked for, which spends less disk and more waiting.
    pub allow_pregenerated_previews: bool,
}

impl PhotoPolicy {
    /// The policy of a user an administrator hasn't set one for.
    pub fn default_for(user_id: UserId) -> Self {
        Self {
            user_id,
            can_create_library: false,
            quota_bytes: None,
            allow_original: true,
            allow_pregenerated_previews: true,
        }
    }
}

/// How a photo or video is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Enum)]
pub enum PhotoFidelity {
    /// An AVIF or AV1 copy is kept; the original goes after the grace
    /// period.
    #[default]
    Optimized,
    /// The original is kept as it was uploaded.
    Original,
}

/// A user's own Photos library: a library private to its owner,
/// administrators included, with the settings that apply across it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct PhotoLibrary {
    pub library_id: LibraryId,
    pub owner_id: UserId,
    /// How a new photo is kept when nothing more specific says.
    pub default_fidelity: PhotoFidelity,
    /// Days an optimized photo's original is kept before it's discarded;
    /// null is the server's default.
    pub original_grace_days: Option<u32>,
    /// Whether previews are made ahead of time, when the owner's photo
    /// policy allows it.
    pub pregenerate_previews: bool,
    pub created_at: OffsetDateTime,
}

#[async_graphql::ComplexObject]
impl PhotoLibrary {
    /// The library itself: its name and the folders it's kept in.
    async fn library(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<crate::Library>> {
        crate::domain::complex_storage(ctx)?
            .get_library(self.library_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }
}
