// SPDX-License-Identifier: AGPL-3.0-only
//
// Host pressure against real plugins: the scheduler holds a plugin's tasks
// while the host is under pressure, an idle plugin that grew gives its memory
// back when asked, and `host-load` tells the guest what the host judged.
//
// The tests drive the monitor themselves, passing it future instants to skip
// its cool-down rather than waiting it out.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use noflex_plugin_host::{
    EngineConfig, LoadedPlugin, PluginId, PluginRegistry, TaskOutcome, build_engine,
    pressure::{PressureMonitor, PressureSettings, Readings},
};
use noflex_storage::Storage;
use noflex_storage_turso::TursoStore;

const TIMEOUT: Duration = Duration::from_secs(10);
const GIB: u64 = 1024 * 1024 * 1024;

fn memory(available_share: f64) -> Readings {
    Readings {
        mem_available_bytes: Some((available_share * (8 * GIB) as f64) as u64),
        mem_limit_bytes: Some(8 * GIB),
        ..Default::default()
    }
}

fn monitor() -> PressureMonitor {
    PressureMonitor::new(PressureSettings {
        max_defer: Duration::from_secs(3600),
    })
}

fn registry(monitor: &PressureMonitor, reclaim_idle: Duration) -> PluginRegistry {
    let config = EngineConfig {
        pressure: monitor.handle(),
        reclaim_idle,
        ..EngineConfig::default()
    };
    let engine = build_engine(&config).expect("engine builds");
    PluginRegistry::new_with_config(engine, config).expect("registry")
}

async fn poll_until(what: &str, mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < TIMEOUT, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn load(registry: &PluginRegistry, fixture: &str, id: &str) -> Option<Arc<LoadedPlugin>> {
    let wasm = crate::fixtures::wasm(fixture)?;
    registry
        .load_from(&wasm)
        .unwrap_or_else(|e| panic!("load {fixture}: {e}"));
    registry.get_plugin(&PluginId(id.into()))
}

fn runs(registry: &PluginRegistry) -> u64 {
    registry
        .snapshot()
        .into_iter()
        .flat_map(|p| p.tasks)
        .map(|t| t.total_runs)
        .sum()
}

#[tokio::test]
async fn tasks_wait_while_the_host_is_under_pressure() {
    let mut monitor = monitor();
    monitor.observe(memory(0.10), tokio::time::Instant::now());
    let dir = tempfile::tempdir().expect("tempdir");
    let store = TursoStore::open(dir.path().join("pressure.db"))
        .await
        .expect("open store");
    store.migrate().await.expect("migrate");
    let storage: Arc<dyn Storage> = Arc::new(store);
    let registry = registry(&monitor, Duration::from_secs(30)).with_storage(storage);
    if load(&registry, "tasks", "fixture-tasks").is_none() {
        eprintln!("skipping: could not build the fixture-tasks plugin");
        return;
    }

    // The sweep fires every 50 ms when the host lets it.
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(runs(&registry), 0, "nothing ran while memory was short");

    let now = tokio::time::Instant::now();
    monitor.observe(memory(0.5), now);
    monitor.observe(memory(0.5), now + Duration::from_secs(31));
    poll_until("the sweep to run once the host quieted", || {
        runs(&registry) >= 2
    })
    .await;
}

#[tokio::test]
async fn an_idle_plugin_gives_back_what_it_grew() {
    let monitor = monitor();
    let registry = registry(&monitor, Duration::ZERO);
    let Some(plugin) = load(&registry, "load", "fixture-load") else {
        eprintln!("skipping: could not build the fixture-load plugin");
        return;
    };
    // The instance comes up on its own task.
    poll_until("the instance to come up", || plugin.memory.allocated() > 0).await;
    assert!(matches!(
        plugin.call_run_task("grow".into(), None, None).await,
        Ok(Ok(TaskOutcome::Done))
    ));
    assert!(plugin.memory.grown() >= 16 * 1024 * 1024);

    plugin.request_reclaim();
    poll_until("the instance to recycle", || {
        plugin.health.read().unwrap().reclaims == 1
    })
    .await;
    assert_eq!(plugin.health.read().unwrap().instance_restarts, 0);
    poll_until("the new instance to come up", || {
        plugin.memory.allocated() > 0
    })
    .await;
    assert!(plugin.memory.grown() < 1024 * 1024);
    assert!(
        matches!(
            plugin.call_run_task("probe".into(), None, None).await,
            Ok(Ok(TaskOutcome::More(_)))
        ),
        "the recycled instance serves calls"
    );
}

#[tokio::test]
async fn a_recently_busy_plugin_keeps_its_instance() {
    let monitor = monitor();
    let registry = registry(&monitor, Duration::from_secs(3600));
    let Some(plugin) = load(&registry, "load", "fixture-load") else {
        eprintln!("skipping: could not build the fixture-load plugin");
        return;
    };
    assert!(matches!(
        plugin.call_run_task("grow".into(), None, None).await,
        Ok(Ok(TaskOutcome::Done))
    ));
    plugin.request_reclaim();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(plugin.health.read().unwrap().reclaims, 0);
    assert!(plugin.memory.grown() >= 16 * 1024 * 1024);
}

#[tokio::test]
async fn plugins_read_the_hosts_judgement() {
    let mut monitor = monitor();
    let registry = registry(&monitor, Duration::from_secs(30));
    let Some(plugin) = load(&registry, "load", "fixture-load") else {
        eprintln!("skipping: could not build the fixture-load plugin");
        return;
    };
    let probe = || async {
        match plugin.call_run_task("probe".into(), None, None).await {
            Ok(Ok(TaskOutcome::More(seen))) => seen,
            other => panic!("probe failed: {other:?}"),
        }
    };
    let seen = probe().await;
    let fields: Vec<&str> = seen.split(' ').collect();
    assert_eq!(fields[..2], ["normal", "normal"]);
    let used: u64 = fields[2].parse().unwrap();
    let limit: u64 = fields[3].parse().unwrap();
    assert!(used > 0 && used <= limit);
    assert_eq!(limit, 64 * 1024 * 1024, "the default cap");

    monitor.observe(memory(0.03), tokio::time::Instant::now());
    assert!(probe().await.starts_with("critical critical "));
}
