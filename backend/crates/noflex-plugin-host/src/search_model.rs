// SPDX-License-Identifier: AGPL-3.0-only
//
// Keeps search's embedding model loaded. Loading it takes a second or two on a
// CPU and around ten on an Arc A380, which every search after a quiet quarter of
// an hour would otherwise wait out. So it's loaded before anyone searches (after
// the server starts, or an administrator moves it to another device) and stays
// loaded while the host has memory to spare. Every other model still loads when
// first needed and unloads when idle (`noflex_inference::IDLE_UNLOAD`).
//
// The reclaimer (`reclaim.rs`) is what unloads it when memory runs short; this
// loads it again only once there's room, so the two never take turns at it.

use std::{sync::Arc, time::Duration};

use noflex_storage::{Storage, domain::LibraryKind};
use tokio::{
    task::JoinHandle,
    time::{Instant, MissedTickBehavior, interval_at},
};

use crate::{
    EmbedInput, HostError, PluginRegistry, SEARCH_WORKLOAD,
    pressure::{Level, Resource},
    registry::embed_inputs,
};

/// Leaves a server that's starting to get on with it.
const FIRST_LOOK: Duration = Duration::from_secs(5);
const LOOK_EVERY: Duration = Duration::from_secs(15);
/// How long a model that wouldn't load is left alone.
const RETRY_AFTER: Duration = Duration::from_secs(10 * 60);
/// Memory the host must have free, above what counts as short, for the model to
/// load with nobody waiting on it. The built-in one takes 1.2 GB; a larger one
/// an administrator chose gets some room.
const HEADROOM: u64 = 2 * noflex_inference::GIB;

/// Spawn the task that keeps search's model loaded. It ends only when aborted.
pub fn spawn_search_model_keeper(
    registry: Arc<PluginRegistry>,
    storage: Arc<dyn Storage>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let dropped = registry.inference().kept_dropped();
        let mut look = interval_at(Instant::now() + FIRST_LOOK, LOOK_EVERY);
        look.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut retry_at = Instant::now();
        loop {
            tokio::select! {
                _ = look.tick() => {}
                // What changed may be what kept it from loading.
                () = dropped.notified() => retry_at = Instant::now(),
            }
            if Instant::now() < retry_at {
                continue;
            }
            if let Err(e) = keep_loaded(&registry, storage.as_ref()).await {
                tracing::debug!(error = %e, "search model: not loaded ahead of a search");
                retry_at = Instant::now() + RETRY_AFTER;
            }
        }
    })
}

/// Load search's model if it should be loaded and isn't.
async fn keep_loaded(registry: &PluginRegistry, storage: &dyn Storage) -> Result<(), HostError> {
    let inference = registry.inference();
    let ours = registry.embeds_searches_here();
    inference.keep_loaded(SEARCH_WORKLOAD.id, ours);
    if !ours || inference.is_loaded(SEARCH_WORKLOAD.id) {
        return Ok(());
    }
    let pressure = registry.pressure().current();
    if pressure.level(Resource::Memory) != Level::Normal || !pressure.readings.can_spare(HEADROOM) {
        return Ok(());
    }
    // With nothing to find there's nothing to load it for, and asking for it
    // would download it. Photos are searched with a model of their own.
    let searched = match storage.list_libraries().await {
        Ok(libraries) => libraries.iter().any(|l| l.kind != LibraryKind::Photos),
        Err(e) => {
            tracing::warn!(error = %e, "search model: listing libraries failed");
            return Ok(());
        }
    };
    if searched {
        tracing::debug!("search model: loading ahead of a search");
        // Through the plugin, so its tokenizer is ready too.
        embed_inputs(registry, vec![EmbedInput::Query("film".to_string())]).await?;
    }
    Ok(())
}
