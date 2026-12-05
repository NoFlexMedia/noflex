// SPDX-License-Identifier: AGPL-3.0-only

//! Emptying the trash: photos trashed longer than [`TRASH_DAYS`] are deleted
//! for good. Their sealed files go to `photo_file_removals`, which
//! [`PhotoVault`](super::PhotoVault) clears as it does every other removal.

use std::{sync::Arc, time::Duration};

use noflex_plugin_host::{BackgroundStep, BackgroundTaskHandle, BackgroundTaskKind};
use noflex_storage::{Storage, StorageError, TrashPurge, photo_sharing::TRASH_DAYS};
use time::OffsetDateTime;

/// How often expired trash is looked for.
const EVERY: Duration = Duration::from_secs(60 * 60);

/// Deletes expired trash.
pub struct TrashSweeper {
    storage: Arc<dyn Storage>,
    task: BackgroundTaskHandle,
}

impl TrashSweeper {
    pub fn new(storage: Arc<dyn Storage>) -> Self {
        Self {
            storage,
            task: BackgroundTaskHandle::unlisted(BackgroundTaskKind::PhotoTrash),
        }
    }

    pub fn with_task(mut self, task: BackgroundTaskHandle) -> Self {
        self.task = task;
        self
    }

    /// Sweep at once, then hourly.
    pub fn spawn(self) {
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(EVERY);
            loop {
                tick.tick().await;
                self.sweep(OffsetDateTime::now_utc()).await;
            }
        });
    }

    /// [`purge_expired`](Self::purge_expired) as a run of its task,
    /// returning how many photos went.
    pub async fn sweep(&self, now: OffsetDateTime) -> usize {
        let run = self.task.start();
        run.step(BackgroundStep::EmptyingTrash, None);
        match self.purge_expired(now).await {
            Ok(purged) => {
                if purged > 0 {
                    tracing::info!(purged, "photos: emptied expired trash");
                }
                for _ in 0..purged {
                    run.finished(true);
                }
                purged
            }
            Err(error) => {
                tracing::warn!(%error, "photos: emptying expired trash failed");
                run.finished(false);
                0
            }
        }
    }

    /// Delete everything trashed more than [`TRASH_DAYS`] before `now`.
    /// Returns how many photos went.
    pub async fn purge_expired(&self, now: OffsetDateTime) -> Result<usize, StorageError> {
        let before = now - time::Duration::days(TRASH_DAYS);
        Ok(self
            .storage
            .purge_trashed_photos(&TrashPurge::Expired(before))
            .await?
            .len())
    }
}
