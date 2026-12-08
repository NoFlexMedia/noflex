// SPDX-License-Identifier: AGPL-3.0-only

//! Independent batch queues keep each selected card field lazy.

use std::{collections::HashMap, sync::Arc};

use async_graphql::{
    Context, Error, ErrorExtensions,
    dataloader::{DataLoader, Loader},
};
use noflex_core::{UserId, WorkId};

use crate::{Image, Storage, StorageError, UserData, Work};

/// Effective images for a work.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct WorkImagesKey(pub(crate) WorkId);

/// Only viewers who can access the work may receive its image URL.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct WorkImageAccessKey(pub(crate) UserId, pub(crate) WorkId);

/// Stored state for a work and its viewer.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct WorkUserDataKey(pub(crate) UserId, pub(crate) WorkId);

/// Runtime of a work's first edition.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct WorkRuntimeKey(pub(crate) WorkId);

/// An ancestor reached from an already selected episode, without a new access check.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct WorkAncestorKey(pub(crate) WorkId);

/// Batches work card fields without hydrating fields the client didn't select.
pub struct WorkCardLoader {
    storage: Arc<dyn Storage>,
}

impl WorkCardLoader {
    /// Loads through `storage`; install with [`DataLoader::new`] to avoid caching.
    pub fn new(storage: Arc<dyn Storage>) -> Self {
        Self { storage }
    }

    /// The schema's shared loader, or an error if it wasn't installed.
    pub(crate) fn from_context<'a>(
        ctx: &'a Context<'_>,
    ) -> async_graphql::Result<&'a DataLoader<Self>> {
        ctx.data::<DataLoader<Self>>()
            .map_err(|_| Error::new("work card loader not configured"))
    }
}

/// Redact before the loader fans out the error, so each failed batch is logged once.
fn batch_error(field: &str, error: StorageError) -> Error {
    tracing::error!(field, %error, "work card batch failed");
    Error::new("internal server error").extend_with(|_, ext| ext.set("code", "INTERNAL"))
}

impl Loader<WorkImagesKey> for WorkCardLoader {
    type Value = Vec<Image>;
    type Error = Error;

    async fn load(
        &self,
        keys: &[WorkImagesKey],
    ) -> Result<HashMap<WorkImagesKey, Self::Value>, Self::Error> {
        let ids: Vec<_> = keys.iter().map(|key| key.0).collect();
        Ok(self
            .storage
            .work_images(&ids)
            .await
            .map_err(|e| batch_error("images", e))?
            .into_iter()
            .map(|(id, images)| (WorkImagesKey(id), images))
            .collect())
    }
}

impl Loader<WorkImageAccessKey> for WorkCardLoader {
    type Value = ();
    type Error = Error;

    async fn load(
        &self,
        keys: &[WorkImageAccessKey],
    ) -> Result<HashMap<WorkImageAccessKey, Self::Value>, Self::Error> {
        let mut by_user: HashMap<_, Vec<_>> = HashMap::new();
        for &WorkImageAccessKey(user, work) in keys {
            by_user.entry(user).or_default().push(work);
        }
        let mut allowed = HashMap::new();
        for (user, works) in by_user {
            allowed.extend(
                self.storage
                    .accessible_work_ids(user, &works)
                    .await
                    .map_err(|e| batch_error("imageUrl", e))?
                    .into_iter()
                    .map(|work| (WorkImageAccessKey(user, work), ())),
            );
        }
        Ok(allowed)
    }
}

impl Loader<WorkUserDataKey> for WorkCardLoader {
    type Value = UserData;
    type Error = Error;

    async fn load(
        &self,
        keys: &[WorkUserDataKey],
    ) -> Result<HashMap<WorkUserDataKey, Self::Value>, Self::Error> {
        let mut by_user: HashMap<_, Vec<_>> = HashMap::new();
        for &WorkUserDataKey(user, work) in keys {
            by_user.entry(user).or_default().push(work);
        }
        let mut data = HashMap::new();
        for (user, works) in by_user {
            data.extend(
                self.storage
                    .work_user_data(user, &works)
                    .await
                    .map_err(|e| batch_error("userData", e))?
                    .into_iter()
                    .map(|(work, state)| (WorkUserDataKey(user, work), state)),
            );
        }
        Ok(data)
    }
}

impl Loader<WorkRuntimeKey> for WorkCardLoader {
    type Value = i64;
    type Error = Error;

    async fn load(
        &self,
        keys: &[WorkRuntimeKey],
    ) -> Result<HashMap<WorkRuntimeKey, Self::Value>, Self::Error> {
        let ids: Vec<_> = keys.iter().map(|key| key.0).collect();
        Ok(self
            .storage
            .work_runtimes(&ids)
            .await
            .map_err(|e| batch_error("runtimeMs", e))?
            .into_iter()
            .map(|(id, runtime)| (WorkRuntimeKey(id), runtime))
            .collect())
    }
}

impl Loader<WorkAncestorKey> for WorkCardLoader {
    type Value = Work;
    type Error = Error;

    async fn load(
        &self,
        keys: &[WorkAncestorKey],
    ) -> Result<HashMap<WorkAncestorKey, Self::Value>, Self::Error> {
        let ids: Vec<_> = keys.iter().map(|key| key.0).collect();
        Ok(self
            .storage
            .get_works(&ids)
            .await
            .map_err(|e| batch_error("ancestor", e))?
            .into_iter()
            .map(|work| (WorkAncestorKey(work.id), work))
            .collect())
    }
}
