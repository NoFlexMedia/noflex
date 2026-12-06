// SPDX-License-Identifier: AGPL-3.0-only

//! What each user's Photos library takes up, for administrators: bytes
//! and the policy behind them, never what's in it.

use std::sync::Arc;

use async_graphql::{Context, Object, SimpleObject};
use noflex_storage::{Storage, User, photos::PhotoUsage};

use crate::access;

/// One user's standing with Photos.
#[derive(SimpleObject)]
pub struct UserPhotoUsage {
    pub user: User,
    /// Whether they've created a Photos library.
    pub has_library: bool,
    /// What their library takes up; zero without one.
    pub usage: PhotoUsage,
    /// The most it may take up; null is no limit.
    pub quota_bytes: Option<u64>,
    /// Whether they may create a library, or already could.
    pub can_create_library: bool,
    pub allow_original: bool,
    /// Whether their library's files are encrypted on disk; null without
    /// one.
    pub encrypted: Option<bool>,
    /// Whether they must be.
    pub require_encryption: bool,
}

#[derive(Default)]
pub struct PhotoAdminQuery;

#[Object]
impl PhotoAdminQuery {
    /// Every user's Photos usage and policy, largest first. Administrator
    /// only.
    async fn photo_usage_by_user(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<UserPhotoUsage>> {
        access::require_admin(ctx)?;
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let err = |e: noflex_storage::StorageError| async_graphql::Error::new(e.to_string());
        let mut rows = Vec::new();
        for user in storage.list_users().await.map_err(err)? {
            let library = storage.photo_library_of(user.id).await.map_err(err)?;
            let usage = match &library {
                Some(library) => storage.photo_usage(library.library_id).await.map_err(err)?,
                None => PhotoUsage::default(),
            };
            let policy = storage
                .get_photo_policy(user.id)
                .await
                .map_err(err)?
                .unwrap_or_else(|| noflex_storage::photos::PhotoPolicy::default_for(user.id));
            rows.push(UserPhotoUsage {
                has_library: library.is_some(),
                encrypted: library.as_ref().map(|library| library.encrypted),
                require_encryption: policy.require_encryption,
                usage,
                quota_bytes: policy.quota_bytes,
                can_create_library: user.is_admin || policy.can_create_library,
                allow_original: policy.allow_original,
                user,
            });
        }
        rows.sort_by(|a, b| {
            b.usage
                .total()
                .cmp(&a.usage.total())
                .then_with(|| a.user.username.cmp(&b.user.username))
        });
        Ok(rows)
    }
}
