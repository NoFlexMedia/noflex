// SPDX-License-Identifier: AGPL-3.0-only
//
// Gives memory back while host memory is critical. A plugin's linear memory
// never shrinks, so what a plugin grew for one large call it keeps until its
// instance is rebuilt; and a loaded model holds a gigabyte or more until the
// inference reaper's next round. While memory is critical this asks every idle
// plugin that has grown worthwhile to recycle, and unloads models not in use.
//
// "Worthwhile" scales with the machine: a few megabytes matter on a 1 GiB
// board and are noise on a 64 GiB server, so the bar is a share of the memory
// limit, held between a floor and a ceiling.

use std::{
    collections::HashMap,
    sync::{Arc, Weak},
    time::Duration,
};

use tokio::{
    task::JoinHandle,
    time::{Instant, sleep},
};

use crate::{
    PluginId, PluginRegistry,
    pressure::{Level, Resource},
};

/// How often reclaiming runs while memory stays critical.
const ROUND: Duration = Duration::from_secs(10);

/// How long a recycled plugin is left alone, so one that grows straight back
/// isn't rebuilt every round.
const COOLDOWN: Duration = Duration::from_secs(10 * 60);

/// Models unused this long are unloaded while memory is critical.
const MODEL_IDLE: Duration = Duration::from_secs(60);

/// Share of the memory limit a plugin must have grown by to be recycled.
const SHARE_OF_LIMIT: f64 = 0.005;
/// Never recycle for less than this, however small the machine.
const MIN_GROWTH: usize = 8 * 1024 * 1024;
/// Always worth recycling for this much, however large the machine.
const MAX_GROWTH: usize = 128 * 1024 * 1024;

/// What a plugin must have grown past its baseline for a recycle to be worth
/// it, given the memory limit the host's pressure is judged against.
pub fn worthwhile_growth(mem_limit_bytes: u64) -> usize {
    let share = (mem_limit_bytes as f64 * SHARE_OF_LIMIT) as usize;
    share.clamp(MIN_GROWTH, MAX_GROWTH)
}

/// Spawn the reclaimer. It holds the registry weakly and ends with it.
pub fn spawn_reclaimer(registry: &Arc<PluginRegistry>) -> JoinHandle<()> {
    let weak = Arc::downgrade(registry);
    let rx = registry.pressure().subscribe();
    tokio::spawn(run(weak, rx))
}

async fn run(
    weak: Weak<PluginRegistry>,
    mut rx: tokio::sync::watch::Receiver<crate::pressure::Pressure>,
) {
    let mut reclaimer = Reclaimer::default();
    loop {
        while rx.borrow_and_update().level(Resource::Memory) != Level::Critical {
            if rx.changed().await.is_err() {
                return;
            }
        }
        let Some(registry) = weak.upgrade() else {
            return;
        };
        reclaimer.round(&registry);
        drop(registry);
        sleep(ROUND).await;
    }
}

/// Which plugins were recycled lately.
#[derive(Default)]
struct Reclaimer {
    /// Each plugin's recycle count when last seen, and when it last rose.
    seen: HashMap<PluginId, (u32, Option<Instant>)>,
}

impl Reclaimer {
    fn round(&mut self, registry: &PluginRegistry) {
        let unloaded = registry.inference().unload_idle(MODEL_IDLE);
        if unloaded > 0 {
            tracing::info!(unloaded, "memory critical: unloaded idle models");
        }
        let limit = registry
            .pressure()
            .current()
            .readings
            .mem_limit_bytes
            .unwrap_or(0);
        let bar = worthwhile_growth(limit);
        for plugin in registry.loaded() {
            let reclaims = plugin.health.read().map(|h| h.reclaims).unwrap_or_default();
            let (count, last) = self
                .seen
                .entry(plugin.id.clone())
                .or_insert((reclaims, None));
            if reclaims != *count {
                *count = reclaims;
                *last = Some(Instant::now());
            }
            if last.is_some_and(|at| at.elapsed() < COOLDOWN) {
                continue;
            }
            // A busy instance ignores the request; it's asked again next round.
            if plugin.memory.grown() >= bar {
                plugin.request_reclaim();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: usize = 1024 * 1024;
    const GIB: u64 = 1024 * 1024 * 1024;

    #[test]
    fn the_bar_scales_with_the_machine_within_bounds() {
        assert_eq!(worthwhile_growth(GIB), MIN_GROWTH);
        assert!((20 * MIB..21 * MIB).contains(&worthwhile_growth(4 * GIB)));
        assert_eq!(worthwhile_growth(32 * GIB), MAX_GROWTH);
        assert_eq!(worthwhile_growth(0), MIN_GROWTH);
    }
}
