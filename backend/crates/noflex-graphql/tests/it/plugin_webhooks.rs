// SPDX-License-Identifier: AGPL-3.0-only

use std::{path::PathBuf, sync::Arc};

use async_graphql::{Request, Variables};
use noflex_auth::{Principal, webhook_for_token};
use noflex_core::{UserId, UserRole};
use noflex_graphql::{PublicUrl, SchemaContext, build_schema};
use noflex_plugin_host::{
    EngineConfig, PluginGrant, PluginGrants, PluginId, PluginRegistry, build_engine,
};
use noflex_storage::{RequestUser, Storage, domain::User};
use noflex_storage_turso::TursoStore;
use serde_json::{Value, json};

/// The plugin host's HTTP route fixture, whose `plays` route is per-user.
/// Built by `noflex-plugin-host`'s tests.
fn fixture() -> Option<PathBuf> {
    let wasm = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../noflex-plugin-host/tests/fixtures/target/wasm32-wasip3/release/\
         noflex_fixture_http_routes.wasm",
    );
    wasm.is_file().then_some(wasm)
}

const LIST: &str = "{ myPluginWebhooks { id pluginId routeKey label method path createdAt } }";
const CREATE: &str = r#"mutation {
    createPluginWebhookUrl(pluginId: "fixture-http", routeKey: "plays") {
        url webhook { id createdAt }
    }
}"#;
const REVOKE: &str = r#"mutation {
    revokePluginWebhookUrl(pluginId: "fixture-http", routeKey: "plays") { id createdAt }
}"#;

/// The token in a URL `createPluginWebhookUrl` answered.
fn token_of(url: &str) -> &str {
    url.split('/').nth(7).expect("token segment")
}

#[tokio::test]
async fn users_make_rotate_and_revoke_their_own_webhook_urls() {
    let Some(wasm) = fixture() else {
        eprintln!("skipping: build the plugin host's fixtures first");
        return;
    };
    let store = Arc::new(TursoStore::open_temp().await.expect("temp store"));
    store.migrate().await.expect("migrate");
    let user = User {
        id: UserId::new(),
        username: "hooked".into(),
        display_name: None,
        password_hash: String::new(),
        is_admin: false,
        role: UserRole::User,
        created_at: time::OffsetDateTime::now_utc(),
        avatar_updated_at: None,
        has_pin: false,
        browses_people: false,
    };
    store.upsert_user(&user).await.expect("user");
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
        public_url: Some(PublicUrl("https://media.example".into())),
        ..Default::default()
    });
    let run = |query: &'static str| {
        schema.execute(
            Request::new(query)
                .variables(Variables::from_json(json!({})))
                .data(Principal {
                    user_id: user.id,
                    is_admin: false,
                    session_id: None,
                })
                .data(RequestUser {
                    user_id: user.id,
                    is_admin: false,
                }),
        )
    };
    let data = |response: async_graphql::Response| -> Value {
        response
            .into_result()
            .expect("no errors")
            .data
            .into_json()
            .unwrap()
    };

    assert_eq!(data(run(LIST).await)["myPluginWebhooks"], json!([]));
    let refused = run(CREATE).await;
    assert_eq!(
        refused.errors[0]
            .extensions
            .as_ref()
            .and_then(|ext| ext.get("code"))
            .cloned(),
        Some(async_graphql::Value::from("UNKNOWN_PLUGIN_WEBHOOK")),
        "nothing is offered before an administrator grants the route"
    );

    registry
        .set_grant(
            &PluginId("fixture-http".into()),
            PluginGrant::PublicRoutes {
                routes: vec!["plays".into()],
            },
        )
        .await
        .expect("grant");
    assert_eq!(
        data(run(LIST).await)["myPluginWebhooks"],
        json!([{
            "id": "fixture-http/plays",
            "pluginId": "fixture-http",
            "routeKey": "plays",
            "label": "Play events",
            "method": "POST",
            "path": "plays/{event}",
            "createdAt": null,
        }])
    );

    let created = data(run(CREATE).await);
    let url = created["createPluginWebhookUrl"]["url"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        url.starts_with("https://media.example/api/plugins/fixture-http/hooks/nfh_")
            && url.ends_with("/plays/{event}"),
        "{url}"
    );
    let first = token_of(&url).to_owned();
    let opened = webhook_for_token(store.as_ref(), &first)
        .await
        .unwrap()
        .expect("the URL opens");
    assert_eq!(opened.user_id, user.id);
    assert!(!data(run(LIST).await)["myPluginWebhooks"][0]["createdAt"].is_null());

    let rotated = data(run(CREATE).await);
    let second = token_of(rotated["createPluginWebhookUrl"]["url"].as_str().unwrap()).to_owned();
    assert_ne!(first, second);
    assert!(
        webhook_for_token(store.as_ref(), &first)
            .await
            .unwrap()
            .is_none(),
        "rotating stops the old URL"
    );

    assert_eq!(
        data(run(REVOKE).await)["revokePluginWebhookUrl"],
        json!({ "id": "fixture-http/plays", "createdAt": null })
    );
    assert!(
        webhook_for_token(store.as_ref(), &second)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        data(run(REVOKE).await)["revokePluginWebhookUrl"],
        Value::Null
    );
}
