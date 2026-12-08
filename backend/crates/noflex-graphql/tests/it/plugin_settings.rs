// SPDX-License-Identifier: AGPL-3.0-only

use std::{path::PathBuf, sync::Arc};

use async_graphql::Request;
use noflex_core::UserId;
use noflex_graphql::{SchemaContext, build_schema};
use noflex_plugin_host::{EngineConfig, PluginRegistry, build_engine};
use noflex_storage::{PluginKvOp, PluginKvScope, RequestUser, Storage};
use noflex_storage_turso::TursoStore;
use serde_json::json;

/// The plugin host's concurrency fixture, whose manifest declares a text, an
/// integer and a secret setting. Built by `noflex-plugin-host`'s tests.
fn fixture() -> Option<PathBuf> {
    let wasm = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../noflex-plugin-host/tests/fixtures/target/wasm32-wasip3/release/\
         noflex_fixture_concurrency.wasm",
    );
    wasm.is_file().then_some(wasm)
}

fn as_user(is_admin: bool) -> RequestUser {
    RequestUser {
        user_id: UserId::new(),
        is_admin,
    }
}

const SET: &str = r#"
    mutation Set($values: [PluginSettingInput!]!) {
        setPluginSettings(pluginId: "concurrency-fixture", values: $values) {
            id
            settings { key kind value isSet source }
        }
    }
"#;

#[tokio::test]
async fn administrators_can_clear_an_uninstalled_plugins_storage() {
    let store = Arc::new(TursoStore::open_temp().await.expect("temp store"));
    store.migrate().await.expect("migrate");
    for plugin in ["uninstalled", "other"] {
        store
            .plugin_kv_apply(
                plugin,
                PluginKvScope::Plugin,
                &[PluginKvOp::Put {
                    key: "cache".into(),
                    value: vec![1, 2, 3],
                    expires_at: None,
                }],
            )
            .await
            .expect("seed plugin storage");
    }
    let schema = build_schema(SchemaContext {
        storage: Some(store.clone()),
        ..Default::default()
    });
    let inspect = r#"{ pluginStorageUsage(pluginId: "uninstalled") { records bytes } }"#;
    let clear = r#"mutation { clearPluginStorage(pluginId: "uninstalled") { records bytes } }"#;
    for operation in [inspect, clear] {
        let response = schema
            .execute(Request::new(operation).data(as_user(false)))
            .await;
        assert_eq!(response.errors[0].message, "administrator required");
    }
    for (operation, field) in [
        (inspect, "pluginStorageUsage"),
        (clear, "clearPluginStorage"),
    ] {
        let response = schema
            .execute(Request::new(operation).data(as_user(true)))
            .await;
        let data = response
            .into_result()
            .expect("administrator permitted")
            .data;
        assert_eq!(
            data.into_json().unwrap()[field],
            json!({"records": 1, "bytes": 8})
        );
    }
    assert_eq!(
        store.plugin_kv_usage("uninstalled").await.unwrap().records,
        0
    );
    assert_eq!(store.plugin_kv_usage("other").await.unwrap().records, 1);
}

#[tokio::test]
async fn administrators_set_settings_and_never_read_a_secret_back() {
    let Some(wasm) = fixture() else {
        eprintln!("skipping: build the plugin host's fixtures first");
        return;
    };
    let store = Arc::new(TursoStore::open_temp().await.expect("temp store"));
    store.migrate().await.expect("migrate");
    let storage: Arc<dyn Storage> = store.clone();
    let engine = build_engine(&EngineConfig::default()).expect("engine");
    let registry = Arc::new(
        PluginRegistry::new(engine)
            .expect("registry")
            .with_storage(storage),
    );
    registry.load_from(&wasm).expect("load fixture");
    let schema = build_schema(SchemaContext {
        storage: Some(store.clone()),
        plugins: Some(registry),
        ..Default::default()
    });
    let set = |values: serde_json::Value, admin: bool| {
        Request::new(SET)
            .variables(async_graphql::Variables::from_json(
                json!({ "values": values }),
            ))
            .data(as_user(admin))
    };

    let refused = schema
        .execute(set(json!([{ "key": "token", "value": "x" }]), false))
        .await;
    assert_eq!(refused.errors[0].message, "administrator required");

    let resp = schema
        .execute(set(
            json!([
                { "key": "token", "value": "from-admin" },
                { "key": "password", "value": "hunter2" },
            ]),
            true,
        ))
        .await;
    assert!(resp.errors.is_empty(), "{:?}", resp.errors);
    let data = resp.data.into_json().unwrap();
    assert!(!data.to_string().contains("hunter2"));
    assert_eq!(
        data["setPluginSettings"]["settings"],
        json!([
            { "key": "token", "kind": "TEXT", "value": "from-admin", "isSet": true, "source": "ADMIN" },
            { "key": "retries", "kind": "INTEGER", "value": "3", "isSet": true, "source": "DEFAULT" },
            { "key": "password", "kind": "SECRET", "value": null, "isSet": true, "source": "ADMIN" },
        ])
    );

    let bad = schema
        .execute(set(json!([{ "key": "retries", "value": "lots" }]), true))
        .await;
    let code = bad.errors[0]
        .extensions
        .as_ref()
        .and_then(|ext| ext.get("code"))
        .cloned();
    assert_eq!(
        code,
        Some(async_graphql::Value::from("INVALID_PLUGIN_SETTING"))
    );
}

#[tokio::test]
async fn administrators_can_disable_enable_and_reload_plugins() {
    let Some(wasm) = fixture() else {
        eprintln!("skipping: build the plugin host's fixtures first");
        return;
    };
    let store = Arc::new(TursoStore::open_temp().await.expect("temp store"));
    store.migrate().await.expect("migrate");
    let storage: Arc<dyn Storage> = store.clone();
    let engine = build_engine(&EngineConfig::default()).expect("engine");
    let registry = Arc::new(
        PluginRegistry::new(engine)
            .expect("registry")
            .with_storage(storage),
    );
    registry.load_from(&wasm).expect("load fixture");
    let schema = build_schema(SchemaContext {
        storage: Some(store.clone()),
        plugins: Some(registry.clone()),
        ..Default::default()
    });

    // Non-admins are rejected.
    let denied = schema
        .execute(
            Request::new(
                r#"mutation { setPluginEnabled(pluginId: "concurrency-fixture", enabled: false) { id } }"#,
            )
            .data(as_user(false)),
        )
        .await;
    assert_eq!(denied.errors[0].message, "administrator required");

    // Disable at runtime: unloaded from live snapshot, still listed in plugins,
    // and persisted to storage.
    let disable = schema
        .execute(
            Request::new(
                r#"mutation { setPluginEnabled(pluginId: "concurrency-fixture", enabled: false) { id enabled disabledByConfig } }"#,
            )
            .data(as_user(true)),
        )
        .await;
    assert!(disable.errors.is_empty(), "{:?}", disable.errors);
    assert_eq!(
        disable.data.into_json().unwrap()["setPluginEnabled"],
        json!({ "id": "concurrency-fixture", "enabled": false, "disabledByConfig": false })
    );
    assert!(registry.snapshot().is_empty());
    assert_eq!(
        store.disabled_plugins().await.unwrap(),
        vec!["concurrency-fixture".to_string()]
    );

    let list = schema
        .execute(Request::new(r#"{ plugins { id enabled disabledByConfig } }"#).data(as_user(true)))
        .await;
    assert!(list.errors.is_empty(), "{:?}", list.errors);
    assert_eq!(
        list.data.into_json().unwrap()["plugins"],
        json!([{ "id": "concurrency-fixture", "enabled": false, "disabledByConfig": false }])
    );

    // Reloading a disabled plugin fails until re-enabled.
    let reload_disabled = schema
        .execute(
            Request::new(r#"mutation { reloadPlugin(pluginId: "concurrency-fixture") { id } }"#)
                .data(as_user(true)),
        )
        .await;
    assert!(!reload_disabled.errors.is_empty());

    // Re-enable loads it back and clears the DB list.
    let enable = schema
        .execute(
            Request::new(
                r#"mutation { setPluginEnabled(pluginId: "concurrency-fixture", enabled: true) { id enabled disabledByConfig } }"#,
            )
            .data(as_user(true)),
        )
        .await;
    assert!(enable.errors.is_empty(), "{:?}", enable.errors);
    assert_eq!(
        enable.data.into_json().unwrap()["setPluginEnabled"],
        json!({ "id": "concurrency-fixture", "enabled": true, "disabledByConfig": false })
    );
    assert_eq!(registry.snapshot().len(), 1);
    assert!(store.disabled_plugins().await.unwrap().is_empty());

    // Reloading succeeds while enabled.
    let reload = schema
        .execute(
            Request::new(
                r#"mutation { reloadPlugin(pluginId: "concurrency-fixture") { id enabled circuitOpen instanceRestarts } }"#,
            )
            .data(as_user(true)),
        )
        .await;
    assert!(reload.errors.is_empty(), "{:?}", reload.errors);
    assert_eq!(
        reload.data.into_json().unwrap()["reloadPlugin"],
        json!({ "id": "concurrency-fixture", "enabled": true, "circuitOpen": false, "instanceRestarts": 0 })
    );
}
