// SPDX-License-Identifier: AGPL-3.0-only

use std::{path::PathBuf, sync::Arc};

use async_graphql::{Request, Variables};
use noflex_core::{LibraryId, UserId};
use noflex_graphql::{SchemaContext, build_schema};
use noflex_plugin_host::{EngineConfig, PluginGrants, PluginRegistry, build_engine};
use noflex_storage::{RequestUser, Storage, domain::User};
use noflex_storage_turso::TursoStore;
use serde_json::json;

/// The plugin host's HTTP route fixture: public routes, `photos.preview`.
/// Built by `noflex-plugin-host`'s tests.
fn fixture() -> Option<PathBuf> {
    let wasm = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../noflex-plugin-host/tests/fixtures/target/wasm32-wasip3/release/\
         noflex_fixture_http_routes.wasm",
    );
    wasm.is_file().then_some(wasm)
}

fn as_user(is_admin: bool) -> RequestUser {
    RequestUser {
        user_id: UserId::new(),
        is_admin,
    }
}

const ACCESS: &str = r#"{
    plugins {
        id
        access {
            publicRoutes { key granted }
            photoPreviews { owners }
            mediaRead { libraries }
            analysis { libraries }
            userEvents { topic }
            durableEvents { topic }
            providerRoutes { contract }
        }
    }
}"#;

#[tokio::test]
async fn administrators_grant_what_a_manifest_declares_and_it_applies_at_once() {
    let Some(wasm) = fixture() else {
        eprintln!("skipping: build the plugin host's fixtures first");
        return;
    };
    let store = Arc::new(TursoStore::open_temp().await.expect("temp store"));
    store.migrate().await.expect("migrate");
    let owner = User {
        id: UserId::new(),
        username: "grant-owner".into(),
        display_name: None,
        password_hash: String::new(),
        is_admin: false,
        role: noflex_core::UserRole::User,
        created_at: time::OffsetDateTime::now_utc(),
        avatar_updated_at: None,
        has_pin: false,
        browses_people: false,
    };
    store.upsert_user(&owner).await.expect("owner");
    let storage: Arc<dyn Storage> = store.clone();
    let grants = Arc::new(PluginGrants::load(storage.clone()).await.expect("grants"));
    let registry = Arc::new(
        PluginRegistry::new(build_engine(&EngineConfig::default()).expect("engine"))
            .expect("registry")
            .with_storage(storage)
            .with_grants(grants),
    );
    registry.load_from(&wasm).expect("load fixture");
    let schema = build_schema(SchemaContext {
        storage: Some(store.clone()),
        plugins: Some(registry.clone()),
        ..Default::default()
    });
    let run = |query: &str, variables: serde_json::Value, admin: bool| {
        schema.execute(
            Request::new(query)
                .variables(Variables::from_json(variables))
                .data(as_user(admin)),
        )
    };
    let callback = || registry.http_route("fixture-http", "POST", "callback/x");

    let access = run(ACCESS, json!({}), true).await.into_result().unwrap();
    assert_eq!(
        access.data.into_json().unwrap()["plugins"][0]["access"],
        json!({
            "publicRoutes": [
                { "key": "callback", "granted": false },
                { "key": "public-photo", "granted": false },
                { "key": "upload", "granted": false },
                { "key": "upload-stream", "granted": false },
                { "key": "plays", "granted": false },
            ],
            "photoPreviews": { "owners": [] },
            "mediaRead": null,
            "analysis": null,
            "userEvents": [],
            "durableEvents": [],
            "providerRoutes": [],
        }),
        "only what the manifest declares is offered"
    );
    assert!(callback().is_err());

    const PUBLIC: &str = r#"mutation($routes: [String!]!) {
        setPluginPublicRoutes(pluginId: "fixture-http", routes: $routes) {
            access { publicRoutes { key granted } }
        }
    }"#;
    let refused = run(PUBLIC, json!({ "routes": ["callback"] }), false).await;
    assert_eq!(refused.errors[0].message, "administrator required");
    let granted = run(PUBLIC, json!({ "routes": ["callback"] }), true)
        .await
        .into_result()
        .unwrap();
    assert_eq!(
        granted.data.into_json().unwrap()["setPluginPublicRoutes"]["access"]["publicRoutes"][0],
        json!({ "key": "callback", "granted": true })
    );
    assert!(callback().is_ok(), "a grant applies without a reload");

    let undeclared = run(PUBLIC, json!({ "routes": ["echo"] }), true).await;
    assert_eq!(
        undeclared.errors[0]
            .extensions
            .as_ref()
            .and_then(|ext| ext.get("code"))
            .cloned(),
        Some(async_graphql::Value::from("INVALID_PLUGIN_GRANT")),
        "a protected route isn't granted: {:?}",
        undeclared.errors
    );
    let media = run(
        r#"mutation($libraries: [ID!]!) {
            setPluginMediaLibraries(pluginId: "fixture-http", libraries: $libraries) { id }
        }"#,
        json!({ "libraries": [LibraryId::new()] }),
        true,
    )
    .await;
    assert!(
        media.errors[0].message.contains("media.read"),
        "{:?}",
        media.errors
    );

    let previews = run(
        r#"mutation($owners: [ID!]!) {
            setPluginPhotoPreviewOwners(pluginId: "fixture-http", owners: $owners) {
                access { photoPreviews { owners } }
            }
        }"#,
        json!({ "owners": [owner.id] }),
        true,
    )
    .await
    .into_result()
    .unwrap();
    assert_eq!(
        previews.data.into_json().unwrap()["setPluginPhotoPreviewOwners"]["access"]["photoPreviews"]
            ["owners"],
        json!([owner.id])
    );
    let reloaded = PluginGrants::load(store.clone()).await.unwrap().current();
    assert!(
        reloaded.public_route_allowed("fixture-http", "callback")
            && reloaded.photo_preview_allowed("fixture-http", owner.id),
        "grants are kept in storage"
    );

    run(PUBLIC, json!({ "routes": [] }), true)
        .await
        .into_result()
        .unwrap();
    assert!(
        callback().is_err(),
        "a revocation applies to the next request"
    );
}
