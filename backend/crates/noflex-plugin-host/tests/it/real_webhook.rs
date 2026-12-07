// SPDX-License-Identifier: AGPL-3.0-only
//
// End-to-end test for the real first-party webhook component: the
// domain-event bus fans events out through the dispatcher, the plugin
// maps them to JSON and POSTs via `host-net`, and a local axum sink on
// 127.0.0.1 captures what arrives. The settings test sets the URL and the
// `auth_token` secret as an administrator would, through the plugin's
// settings, and asserts the Bearer header rides along.
//
// Opt in with `cargo xtask plugin-build webhook`.

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use axum::{
    Router,
    http::{HeaderMap, StatusCode},
    routing::post,
};
use noflex_core::{
    LibraryId, UserId, WorkId,
    events::{DomainEvent, DomainEventBus},
};
use noflex_plugin_host::{
    BackgroundTaskHandle, BackgroundTaskKind, DurableEventRetry, EngineConfig, EventAudience,
    HookKind, PluginGrant, PluginId, PluginRegistry, build_engine,
};
use noflex_storage::{
    Storage,
    domain::{DurableTopic, Library, PluginEventId, ScanChanges, ScanEvent},
};
use noflex_storage_turso::TursoStore;
use time::OffsetDateTime;
use tokio::sync::mpsc;

const TIMEOUT: Duration = Duration::from_secs(15);

fn plugin_wasm_path() -> Option<PathBuf> {
    static WASM: OnceLock<Option<PathBuf>> = OnceLock::new();
    WASM.get_or_init(|| {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let workspace_root = manifest_dir.parent()?.parent()?;
        let plugin = workspace_root.join("plugins/noflex-webhook");
        let target = plugin.join("target");
        let wasm = target.join("wasm32-wasip3/release/noflex_webhook.wasm");
        if !wasm.is_file() {
            return None;
        }
        // A stale component can load successfully but never deliver an event.
        let status = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
            .current_dir(&plugin)
            .args([
                "build",
                "--locked",
                "--release",
                "--target",
                "wasm32-wasip3",
            ])
            .arg("--target-dir")
            .arg(&target)
            .status()
            .expect("start webhook guest build");
        assert!(status.success(), "build webhook guest: {status}");
        Some(wasm)
    })
    .clone()
}

struct Captured {
    content_type: Option<String>,
    authorization: Option<String>,
    event_id: Option<String>,
    body: serde_json::Value,
}

/// Captures every POST and replies with `first_status` once, then 200.
async fn spawn_sink(first_status: StatusCode) -> (String, mpsc::Receiver<Captured>) {
    let (tx, rx) = mpsc::channel(16);
    let first = Arc::new(AtomicBool::new(true));
    let app = Router::new().route(
        "/hook",
        post(move |headers: HeaderMap, body: String| {
            let tx = tx.clone();
            let status = if first.swap(false, Ordering::Relaxed) {
                first_status
            } else {
                StatusCode::OK
            };
            async move {
                let captured = Captured {
                    content_type: headers
                        .get(axum::http::header::CONTENT_TYPE)
                        .and_then(|v| v.to_str().ok().map(str::to_string)),
                    authorization: headers
                        .get(axum::http::header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok().map(str::to_string)),
                    event_id: headers
                        .get("x-noflex-event-id")
                        .and_then(|v| v.to_str().ok().map(str::to_string)),
                    body: serde_json::from_str(&body).expect("webhook body is valid JSON"),
                };
                let _ = tx.send(captured).await;
                status
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let port = listener.local_addr().expect("local addr").port();
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    (format!("http://127.0.0.1:{port}"), rx)
}

async fn recv(rx: &mut mpsc::Receiver<Captured>, what: &str) -> Captured {
    tokio::time::timeout(TIMEOUT, rx.recv())
        .await
        .unwrap_or_else(|_| panic!("timed out after {TIMEOUT:?} waiting for {what}"))
        .expect("sink channel stays open")
}

async fn registry_with_plugin(
    wasm: &Path,
    config_toml: String,
) -> (DomainEventBus, PluginRegistry) {
    let bus = DomainEventBus::default();
    let engine = build_engine(&EngineConfig::default()).expect("engine builds");
    let registry = PluginRegistry::new(engine)
        .expect("registry")
        .with_event_bus(bus.clone());
    let info = registry
        .load_from_with_config(wasm, config_toml)
        .unwrap_or_else(|e| panic!("load webhook plugin: {e}"));
    assert_eq!(info.id, "webhook", "plugin_id from embedded manifest");
    for topic in ["work-played", "favorite"] {
        registry
            .set_grant(
                &PluginId("webhook".into()),
                PluginGrant::UserEvents {
                    topic: topic.into(),
                    users: EventAudience::Everyone,
                },
            )
            .await
            .expect("grant user events");
    }
    assert!(
        info.hooks.contains(&HookKind::EventConsumer),
        "exports event-consumer hook"
    );
    (bus, registry)
}

#[tokio::test]
async fn posts_domain_events_as_json() {
    let Some(wasm) = plugin_wasm_path() else {
        eprintln!("skipping: build the plugin first with `cargo xtask plugin-build webhook`");
        return;
    };
    let (base, mut rx) = spawn_sink(StatusCode::OK).await;
    let (bus, _registry) = registry_with_plugin(&wasm, format!("url = \"{base}/hook\"\n")).await;

    let user = UserId::new();
    let work = WorkId::new();
    bus.emit(DomainEvent::ScanCompleted {
        id: PluginEventId::default(),
        library: LibraryId::new(),
        library_name: "Movies".into(),
        added: 0,
        updated: 0,
        removed: 0,
        added_works: vec![],
        updated_works: vec![],
        removed_works: vec![],
    });
    bus.emit(DomainEvent::WorkPlayed {
        user,
        work,
        title: "The Matrix".into(),
    });
    bus.emit(DomainEvent::Favorite {
        user,
        work,
        title: "The Matrix".into(),
        favorite: true,
    });

    let first = recv(&mut rx, "work-played POST").await;
    assert_eq!(first.content_type.as_deref(), Some("application/json"));
    assert_eq!(first.authorization, None, "no auth_token set");
    assert_eq!(
        first.body,
        serde_json::json!({
            "event": "work-played",
            "data": {
                "user": user.to_string(),
                "work": work.to_string(),
                "title": "The Matrix",
            },
        })
    );

    let second = recv(&mut rx, "favorite POST").await;
    assert_eq!(second.body["event"], "favorite");
    assert_eq!(
        second.body["data"],
        serde_json::json!({
            "user": user.to_string(),
            "work": work.to_string(),
            "title": "The Matrix",
            "favorite": true,
        })
    );
}

#[tokio::test]
async fn live_scan_summary_preserves_occurrence_id() {
    let Some(wasm) = plugin_wasm_path() else {
        eprintln!("skipping: build the plugin first with `cargo xtask plugin-build webhook`");
        return;
    };
    let (base, mut rx) = spawn_sink(StatusCode::OK).await;
    let (bus, _registry) = registry_with_plugin(
        &wasm,
        format!("url = \"{base}/hook\"\nscan_summaries = true\n"),
    )
    .await;
    let id = PluginEventId::default();
    bus.emit(DomainEvent::ScanCompleted {
        id,
        library: LibraryId::new(),
        library_name: "Movies".into(),
        added: 1,
        updated: 0,
        removed: 0,
        added_works: vec![],
        updated_works: vec![],
        removed_works: vec![],
    });
    let post = recv(&mut rx, "live scan summary POST").await;
    assert_eq!(post.body["event"], "scan-completed");
    assert_eq!(post.event_id, Some(id.0.to_string()));
}

#[tokio::test]
async fn retries_durable_scan_summary_with_same_id_and_json() {
    let Some(wasm) = plugin_wasm_path() else {
        eprintln!("skipping: build the plugin first with `cargo xtask plugin-build webhook`");
        return;
    };
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Arc::new(
        TursoStore::open(dir.path().join("webhook.db"))
            .await
            .expect("open store"),
    );
    store.migrate().await.expect("migrate");
    let library = Library {
        name: "Movies".into(),
        ..Default::default()
    };
    store.upsert_library(&library).await.expect("library");

    let (base, mut rx) = spawn_sink(StatusCode::SERVICE_UNAVAILABLE).await;
    let bus = DomainEventBus::default();
    let engine = build_engine(&EngineConfig::default()).expect("engine builds");
    let registry = PluginRegistry::new(engine)
        .expect("registry")
        .with_storage(store.clone())
        .with_durable_events(
            DurableEventRetry::default(),
            BackgroundTaskHandle::unlisted(BackgroundTaskKind::PluginEventRetention),
        )
        .expect("durable events")
        .with_event_bus(bus.clone());
    registry
        .load_from_with_config(
            &wasm,
            format!("url = \"{base}/hook\"\nscan_summaries = true\n"),
        )
        .expect("load webhook plugin");
    registry
        .set_grant(
            &PluginId("webhook".into()),
            PluginGrant::DurableEvents {
                topics: vec![DurableTopic::ScanCompleted],
            },
        )
        .await
        .expect("grant durable scans");

    let id = PluginEventId::default();
    let now = OffsetDateTime::now_utc();
    let scan = ScanEvent {
        library_id: library.id,
        started_at: now,
        finished_at: Some(now),
        added: 2,
        updated: 0,
        removed: 1,
        errored: 0,
    };
    let changes = ScanChanges {
        added: vec![WorkId::new()],
        removed: vec![WorkId::new()],
        ..Default::default()
    };
    store
        .complete_scan(id, &scan, &changes)
        .await
        .expect("complete scan");
    bus.emit(DomainEvent::ScanCompleted {
        id,
        library: library.id,
        library_name: library.name.clone(),
        added: 2,
        updated: 0,
        removed: 1,
        added_works: changes.added.clone(),
        updated_works: vec![],
        removed_works: changes.removed.clone(),
    });

    let first = recv(&mut rx, "first scan summary POST (503)").await;
    let replay = recv(&mut rx, "replayed scan summary POST (200)").await;
    assert_eq!(first.event_id, Some(id.0.to_string()));
    assert_eq!(replay.event_id, first.event_id);
    assert_eq!(
        first.body,
        serde_json::json!({
            "event": "scan-completed", "data": {"library": library.id.to_string(), "added": 2, "updated": 0, "removed": 1}
        })
    );
    assert_eq!(replay.body, first.body);
}

#[tokio::test]
async fn posts_with_the_url_and_token_an_administrator_set() {
    let Some(wasm) = plugin_wasm_path() else {
        eprintln!("skipping: build the plugin first with `cargo xtask plugin-build webhook`");
        return;
    };
    let dir = tempfile::tempdir().expect("tempdir");
    let store = TursoStore::open(dir.path().join("webhook.db"))
        .await
        .expect("open store");
    store.migrate().await.expect("migrate");
    let storage: Arc<dyn Storage> = Arc::new(store);
    let bus = DomainEventBus::default();
    let engine = build_engine(&EngineConfig::default()).expect("engine builds");
    let registry = PluginRegistry::new(engine)
        .expect("registry")
        .with_storage(storage)
        .with_event_bus(bus.clone());
    // No config.toml stanza: the URL comes only from the settings.
    registry.load_from(&wasm).expect("load webhook plugin");

    let (base, mut rx) = spawn_sink(StatusCode::OK).await;
    registry
        .update_settings(
            &PluginId("webhook".into()),
            vec![
                ("url".into(), Some(format!("{base}/hook"))),
                ("auth_token".into(), Some("test-token-123".into())),
            ],
            "admin",
        )
        .await
        .expect("save settings");
    bus.emit(DomainEvent::WorkAdded {
        work: WorkId::new(),
        library: LibraryId::new(),
        title: "Big Buck Bunny".into(),
    });

    let captured = recv(&mut rx, "work-added POST").await;
    assert_eq!(captured.body["event"], "work-added");
    assert_eq!(captured.body["data"]["title"], "Big Buck Bunny");
    assert_eq!(
        captured.authorization.as_deref(),
        Some("Bearer test-token-123"),
        "host-secrets.read answers from the admin's value"
    );
}
