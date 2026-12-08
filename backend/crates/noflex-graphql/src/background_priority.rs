// SPDX-License-Identifier: AGPL-3.0-only

//! What the server prioritizes: how long background work waits for a busy
//! host before running anyway. An administrator's choice, else the
//! configuration's `pressure.max_defer_secs`.

use std::{sync::Arc, time::Duration};

use async_graphql::{Context, Object, SimpleObject};
use noflex_plugin_host::PressureHandle;
use noflex_storage::{BackgroundPriority, Storage, StorageResult};

use crate::{access, error::gql_err};

/// The pressure handle whose wait `setBackgroundPriority` changes, and the
/// wait it started with.
#[derive(Debug)]
pub struct BackgroundPriorityControl {
    pressure: PressureHandle,
    configured: Duration,
    /// Holds a choice's write and its application together, so two
    /// administrators choosing at once leave the store and the handle
    /// agreeing.
    choosing: tokio::sync::Mutex<()>,
}

impl Default for BackgroundPriorityControl {
    /// An unmonitored handle at the default wait, which nothing waits on.
    fn default() -> Self {
        Self::new(PressureHandle::unmonitored())
    }
}

impl BackgroundPriorityControl {
    /// Takes `pressure`'s wait as it is now as the configuration's: build it
    /// before anything changes the wait.
    pub fn new(pressure: PressureHandle) -> Self {
        Self {
            configured: pressure.max_defer(),
            pressure,
            choosing: tokio::sync::Mutex::new(()),
        }
    }

    /// Applies the stored choice, if an administrator made one. Call it at
    /// start, before background work begins.
    pub async fn restore(&self, storage: &dyn Storage) -> StorageResult<()> {
        let _choosing = self.choosing.lock().await;
        let priority = storage.background_priority().await?;
        self.apply(priority);
        Ok(())
    }

    fn apply(&self, priority: Option<BackgroundPriority>) {
        self.pressure
            .set_max_defer(priority.map_or(self.configured, BackgroundPriority::max_defer));
    }

    async fn settings(
        &self,
        storage: &dyn Storage,
    ) -> async_graphql::Result<BackgroundPrioritySettings> {
        Ok(BackgroundPrioritySettings {
            priority: storage.background_priority().await.map_err(gql_err)?,
            max_defer_secs: self.pressure.max_defer().as_secs(),
            config_max_defer_secs: self.configured.as_secs(),
        })
    }
}

/// What the server prioritizes, and the wait in force.
#[derive(SimpleObject, Debug, Clone)]
pub struct BackgroundPrioritySettings {
    /// An administrator's choice; null leaves it to the configuration's
    /// `pressure.max_defer_secs`.
    pub priority: Option<BackgroundPriority>,
    /// The wait in force now, in seconds (while elevated; six times this
    /// while critical).
    pub max_defer_secs: u64,
    /// What the configuration says, which applies while `priority` is null.
    pub config_max_defer_secs: u64,
}

fn storage<'a>(ctx: &'a Context<'a>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))
}

fn control<'a>(ctx: &'a Context<'a>) -> async_graphql::Result<&'a BackgroundPriorityControl> {
    ctx.data::<Arc<BackgroundPriorityControl>>()
        .map(Arc::as_ref)
        .map_err(|_| async_graphql::Error::new("background priority not configured"))
}

#[derive(Default)]
pub struct BackgroundPriorityQuery;

#[Object]
impl BackgroundPriorityQuery {
    /// How long background work waits for a busy server before running
    /// anyway. Administrator only.
    async fn background_priority(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<BackgroundPrioritySettings> {
        access::require_admin(ctx)?;
        control(ctx)?.settings(storage(ctx)?.as_ref()).await
    }
}

#[derive(Default)]
pub struct BackgroundPriorityMutation;

#[Object]
impl BackgroundPriorityMutation {
    /// Choose how long background work waits for a busy server; null leaves
    /// it to the configuration's `pressure.max_defer_secs`. Takes effect at
    /// once, for work already waiting too. Administrator only.
    async fn set_background_priority(
        &self,
        ctx: &Context<'_>,
        priority: Option<BackgroundPriority>,
    ) -> async_graphql::Result<BackgroundPrioritySettings> {
        access::require_admin(ctx)?;
        let control = control(ctx)?;
        let storage = storage(ctx)?.as_ref();
        {
            let _choosing = control.choosing.lock().await;
            storage
                .set_background_priority(priority)
                .await
                .map_err(gql_err)?;
            control.apply(priority);
        }
        control.settings(storage).await
    }
}
