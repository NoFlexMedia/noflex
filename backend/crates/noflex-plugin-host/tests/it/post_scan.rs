// SPDX-License-Identifier: AGPL-3.0-only
//
// A scan completion carries file counts and work IDs to its subscribers.
//
// The fixture components are built on demand (cargo, wasm32-wasip3)
// when the artifacts are missing; the test self-skips if the toolchain
// can't produce them.

use std::{
    future::Future,
    sync::Arc,
    time::{Duration, Instant},
};

use noflex_core::{
    LibraryId, WorkId,
    events::{DomainEvent, DomainEventBus},
};
use noflex_plugin_host::{
    EngineConfig, LoadedPlugin, PluginId, PluginRegistry, TaskOutcome, build_engine, dispatcher,
};

const POST_SCAN_ID: &str = "fixture-post-scan";
const TIMEOUT: Duration = Duration::from_secs(10);

/// Re-run `f` until it yields, failing the test after [`TIMEOUT`].
async fn poll_until<T, F, Fut>(what: &str, mut f: F) -> T
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Option<T>>,
{
    let start = Instant::now();
    loop {
        if let Some(v) = f().await {
            return v;
        }
        assert!(
            start.elapsed() < TIMEOUT,
            "timed out after {TIMEOUT:?} waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// The fixture's received-call log, read back through its `report`
/// background task (returned as the `more` cursor).
async fn received(plugin: &Arc<LoadedPlugin>) -> Vec<String> {
    let outcome = plugin
        .call_run_task("report".to_string(), None, None)
        .await
        .expect("report dispatch succeeds")
        .expect("report succeeds");
    let TaskOutcome::More(log) = outcome else {
        panic!("report always answers `more`");
    };
    log.lines()
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

#[tokio::test]
async fn scan_completion_reaches_subscribers_with_scope_counts_and_work_ids() {
    let (Some(post_scan_wasm), Some(notifier_wasm)) = (
        crate::fixtures::wasm("post-scan"),
        crate::fixtures::wasm("notifier"),
    ) else {
        eprintln!("skipping: could not build the fixture plugins");
        return;
    };
    let engine = build_engine(&EngineConfig::default()).expect("engine builds");
    let registry = PluginRegistry::new(engine).expect("registry");
    registry
        .load_from(&post_scan_wasm)
        .unwrap_or_else(|e| panic!("load post-scan fixture: {e}"));
    registry
        .load_from(&notifier_wasm)
        .unwrap_or_else(|e| panic!("load notifier fixture: {e}"));

    let bus = DomainEventBus::new(16);
    let registry = Arc::new(registry);
    let dispatcher = dispatcher::spawn(&bus, Arc::clone(&registry));

    let library = LibraryId::new();
    let added = vec![WorkId::new(), WorkId::new()];
    let updated = WorkId::new();
    let removed = WorkId::new();
    bus.emit(DomainEvent::ScanStarted {
        library,
        library_name: "Movies".into(),
    });
    bus.emit(DomainEvent::ScanCompleted {
        id: Default::default(),
        library,
        library_name: "Movies".into(),
        added: 3,
        updated: 2,
        removed: 1,
        added_works: added.clone(),
        updated_works: vec![updated],
        removed_works: vec![removed],
    });

    let expected = format!(
        "scan-completed:0:{library}:{library}:3,2,1:{},{}|{updated}|{removed}",
        added[0], added[1]
    );
    let post_scan = registry
        .get_plugin(&PluginId(POST_SCAN_ID.to_string()))
        .expect("post-scan fixture registered");
    let scans = poll_until("scan completion", || async {
        let log = received(&post_scan).await;
        log.contains(&expected).then_some(log)
    })
    .await;
    assert_eq!(scans, [expected]);
    let notifier = registry
        .get_plugin(&PluginId("fixture-notifier".into()))
        .expect("notifier loaded");
    let work = WorkId::new();
    bus.emit(DomainEvent::WorkAdded {
        work,
        library,
        title: "After scan".into(),
    });
    let log = poll_until("notifier received the next subscribed event", || async {
        let log = received(&notifier).await;
        log.iter()
            .any(|line| line.ends_with(&format!("work-added:{work}:After scan:{library}")))
            .then_some(log)
    })
    .await;
    assert_eq!(
        log.len(),
        1,
        "the notifier shares the export, not the subscription: {log:?}"
    );
    dispatcher.abort();
}

#[tokio::test]
async fn durable_scan_completion_replays_without_a_transient_copy() {
    use noflex_plugin_host::{BackgroundTaskHandle, BackgroundTaskKind, DurableEventRetry};
    use noflex_storage::{
        Storage,
        domain::{Library, PluginEventId, ScanChanges, ScanEvent},
    };
    use noflex_storage_turso::TursoStore;
    use time::OffsetDateTime;

    let Some(wasm) = crate::fixtures::wasm("post-scan") else {
        eprintln!("skipping: could not build the fixture plugin");
        return;
    };
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Arc::new(
        TursoStore::open(dir.path().join("events.db"))
            .await
            .expect("open"),
    );
    store.migrate().await.expect("migrate");
    let library = Library {
        name: "Movies".into(),
        ..Default::default()
    };
    store.upsert_library(&library).await.expect("library");
    let now = OffsetDateTime::now_utc();
    let mut scan = ScanEvent {
        library_id: library.id,
        started_at: now,
        finished_at: Some(now),
        added: 1,
        updated: 0,
        removed: 0,
        errored: 0,
    };
    let changes = ScanChanges::default();
    store
        .complete_scan(PluginEventId::default(), &scan, &changes)
        .await
        .expect("first completion");

    let engine = build_engine(&EngineConfig::default()).expect("engine builds");
    let bus = DomainEventBus::new(16);
    let registry = PluginRegistry::new(engine)
        .expect("registry")
        .with_storage(store.clone())
        .with_durable_events(
            DurableEventRetry::default(),
            BackgroundTaskHandle::unlisted(BackgroundTaskKind::PluginEventRetention),
        )
        .expect("durable events")
        .with_event_bus(bus.clone());
    registry.load_from(&wasm).expect("load post-scan");
    registry
        .set_grant(
            &PluginId(POST_SCAN_ID.into()),
            noflex_plugin_host::PluginGrant::DurableEvents {
                topics: vec![noflex_storage::domain::DurableTopic::ScanCompleted],
            },
        )
        .await
        .expect("grant durable scans");
    let plugin = registry.get_plugin(&PluginId(POST_SCAN_ID.into())).unwrap();
    let id = PluginEventId::default();
    scan.added = 2;
    store
        .complete_scan(id, &scan, &changes)
        .await
        .expect("second completion");
    bus.emit(DomainEvent::ScanCompleted {
        id,
        library: library.id,
        library_name: library.name.clone(),
        added: 2,
        updated: 0,
        removed: 0,
        added_works: vec![],
        updated_works: vec![],
        removed_works: vec![],
    });

    let expected = [1, 2].map(|added| {
        format!(
            "scan-completed:0:{}:{}:{added},0,0:||",
            library.id, library.id
        )
    });
    let log = poll_until("durable scan completions", || async {
        let log = received(&plugin).await;
        log.contains(&expected[1]).then_some(log)
    })
    .await;
    assert_eq!(log, expected);
}
