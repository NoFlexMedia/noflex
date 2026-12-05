// SPDX-License-Identifier: AGPL-3.0-only

//! Emptying the trash: photos trashed longer than [`TRASH_DAYS`] are deleted
//! for good. Their sealed files go to `photo_file_removals`, which
//! [`PhotoVault`](super::PhotoVault) clears as it does every other removal.

use std::{sync::Arc, time::Duration};

use noflex_storage::{Storage, StorageError, TrashPurge, photo_sharing::TRASH_DAYS};
use time::OffsetDateTime;

/// How often expired trash is looked for.
const EVERY: Duration = Duration::from_secs(60 * 60);

/// Deletes expired trash.
pub struct TrashSweeper {
    storage: Arc<dyn Storage>,
}

impl TrashSweeper {
    pub fn new(storage: Arc<dyn Storage>) -> Self {
        Self { storage }
    }

    /// Sweep at once, then hourly.
    pub fn spawn(self) {
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(EVERY);
            loop {
                tick.tick().await;
                match self.purge_expired(OffsetDateTime::now_utc()).await {
                    Ok(0) => {}
                    Ok(purged) => tracing::info!(purged, "photos: emptied expired trash"),
                    Err(error) => tracing::warn!(%error, "photos: emptying expired trash failed"),
                }
            }
        });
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
