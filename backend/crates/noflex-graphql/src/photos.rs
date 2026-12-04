// SPDX-License-Identifier: AGPL-3.0-only

//! Each user's own Photos library, and what an administrator lets them do
//! with it.

use std::sync::Arc;

use async_graphql::{Context, InputObject, Object};
use noflex_core::{LibraryId, UserId};
use noflex_storage::{
    Library, LibraryConfig, LibraryKind, Storage, StorageError,
    domain::ScanSchedule,
    photos::{PhotoFidelity, PhotoLibrary, PhotoPolicy},
};
use time::OffsetDateTime;

use crate::access;

/// The longest an optimized photo's original can be kept, in days.
const MAX_GRACE_DAYS: u32 = 365;

/// The longest name a Photos library can have, in characters.
const MAX_NAME_CHARS: usize = 100;

fn storage<'a>(ctx: &'a Context<'a>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))
}

fn gql_err(e: impl std::fmt::Display) -> async_graphql::Error {
    async_graphql::Error::new(e.to_string())
}

async fn policy_of(storage: &Arc<dyn Storage>, user: UserId) -> async_graphql::Result<PhotoPolicy> {
    Ok(storage
        .get_photo_policy(user)
        .await
        .map_err(gql_err)?
        .unwrap_or_else(|| PhotoPolicy::default_for(user)))
}

fn check_grace_days(days: Option<u32>) -> async_graphql::Result<()> {
    match days {
        Some(days) if days > MAX_GRACE_DAYS => Err(async_graphql::Error::new(format!(
            "an original is kept at most {MAX_GRACE_DAYS} days"
        ))),
        _ => Ok(()),
    }
}

#[derive(InputObject)]
pub struct PhotoPolicyInput {
    pub can_create_library: bool,
    /// Bytes the user's photos may take up; null is no limit.
    pub quota_bytes: Option<u64>,
    pub allow_original: bool,
    pub allow_pregenerated_previews: bool,
}

#[derive(InputObject)]
pub struct PhotoLibrarySettingsInput {
    pub default_fidelity: PhotoFidelity,
    /// Days an optimized photo's original is kept; null is the server's
    /// default.
    pub original_grace_days: Option<u32>,
    pub pregenerate_previews: bool,
}

#[derive(Default)]
pub struct PhotosQuery;

#[Object]
impl PhotosQuery {
    /// The caller's own Photos library; null until they create one.
    async fn photo_library(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Option<PhotoLibrary>> {
        let user = access::user(ctx)?;
        storage(ctx)?.photo_library_of(user).await.map_err(gql_err)
    }

    /// What a user may do with Photos. Without `userId` it's the caller's
    /// own; anyone else's is for administrators.
    async fn photo_policy(
        &self,
        ctx: &Context<'_>,
        user_id: Option<UserId>,
    ) -> async_graphql::Result<PhotoPolicy> {
        let caller = access::request_user(ctx)?;
        let user = match user_id {
            Some(user) if user != caller.user_id => {
                access::require_admin(ctx)?;
                user
            }
            _ => caller.user_id,
        };
        policy_of(storage(ctx)?, user).await
    }
}

#[derive(Default)]
pub struct PhotosMutation;

#[Object]
impl PhotosMutation {
    /// Set what a user may do with Photos. It gates only what comes next:
    /// a library they already have stays. Administrator only.
    async fn set_photo_policy(
        &self,
        ctx: &Context<'_>,
        user_id: UserId,
        input: PhotoPolicyInput,
    ) -> async_graphql::Result<PhotoPolicy> {
        access::require_admin(ctx)?;
        let policy = PhotoPolicy {
            user_id,
            can_create_library: input.can_create_library,
            quota_bytes: input.quota_bytes,
            allow_original: input.allow_original,
            allow_pregenerated_previews: input.allow_pregenerated_previews,
        };
        match storage(ctx)?.set_photo_policy(&policy).await {
            Ok(()) => Ok(policy),
            Err(StorageError::NotFound) => Err(async_graphql::Error::new("user not found")),
            Err(e) => Err(gql_err(e)),
        }
    }

    /// Create the caller's own Photos library, private to them,
    /// administrators included. Needs an administrator's permission, which
    /// administrators always have. A user has one at most.
    async fn create_photo_library(
        &self,
        ctx: &Context<'_>,
        name: String,
    ) -> async_graphql::Result<PhotoLibrary> {
        let caller = access::request_user(ctx)?;
        let storage = storage(ctx)?;
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err(async_graphql::Error::new("name is required"));
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(async_graphql::Error::new(format!(
                "a name is at most {MAX_NAME_CHARS} characters"
            )));
        }
        if !caller.is_admin && !policy_of(storage, caller.user_id).await?.can_create_library {
            return Err(async_graphql::Error::new(
                "an administrator hasn't let you create a Photos library",
            ));
        }
        let library = Library {
            id: LibraryId::new(),
            name,
            kind: LibraryKind::Photos,
            paths: Vec::new(),
            config: LibraryConfig {
                watch_enabled: false,
                scan_schedule: ScanSchedule::Disabled,
                ..LibraryConfig::default()
            },
        };
        let photos = PhotoLibrary {
            library_id: library.id,
            owner_id: caller.user_id,
            default_fidelity: PhotoFidelity::default(),
            original_grace_days: None,
            pregenerate_previews: true,
            created_at: OffsetDateTime::now_utc(),
        };
        match storage.create_photo_library(&library, &photos).await {
            Ok(()) => Ok(photos),
            Err(StorageError::Conflict(_)) => Err(async_graphql::Error::new(
                "you already have a Photos library",
            )),
            Err(e) => Err(gql_err(e)),
        }
    }

    /// Change the settings across the caller's own Photos library.
    async fn update_photo_library(
        &self,
        ctx: &Context<'_>,
        input: PhotoLibrarySettingsInput,
    ) -> async_graphql::Result<PhotoLibrary> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        check_grace_days(input.original_grace_days)?;
        let mut photos = storage
            .photo_library_of(user)
            .await
            .map_err(gql_err)?
            .ok_or_else(|| async_graphql::Error::new("you don't have a Photos library"))?;
        photos.default_fidelity = input.default_fidelity;
        photos.original_grace_days = input.original_grace_days;
        photos.pregenerate_previews = input.pregenerate_previews;
        storage
            .update_photo_library(&photos)
            .await
            .map_err(gql_err)?;
        Ok(photos)
    }

    /// Rename the caller's own Photos library.
    async fn rename_photo_library(
        &self,
        ctx: &Context<'_>,
        name: String,
    ) -> async_graphql::Result<PhotoLibrary> {
        let user = access::user(ctx)?;
        let storage = storage(ctx)?;
        let name = name.trim().to_string();
        if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
            return Err(async_graphql::Error::new(format!(
                "a name is 1 to {MAX_NAME_CHARS} characters"
            )));
        }
        let photos = storage
            .photo_library_of(user)
            .await
            .map_err(gql_err)?
            .ok_or_else(|| async_graphql::Error::new("you don't have a Photos library"))?;
        let mut library = storage
            .get_library(photos.library_id)
            .await
            .map_err(gql_err)?
            .ok_or_else(|| async_graphql::Error::new("you don't have a Photos library"))?;
        library.name = name;
        storage.upsert_library(&library).await.map_err(gql_err)?;
        Ok(photos)
    }
}
