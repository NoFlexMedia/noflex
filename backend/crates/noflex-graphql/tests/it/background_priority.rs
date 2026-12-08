// SPDX-License-Identifier: AGPL-3.0-only
//
// What the server prioritizes: an administrator's choice of how long
// background work waits for a busy host, applied at once and kept across a
// restart, else the configuration's.

use std::{sync::Arc, time::Duration};

use async_graphql::{Request, Variables};
use noflex_core::UserId;
use noflex_graphql::{BackgroundPriorityControl, NoflexSchema, SchemaContext, build_schema};
use noflex_plugin_host::{PressureHandle, PressureMonitor, PressureSettings};
use noflex_storage::{RequestUser, Storage};
use noflex_storage_turso::TursoStore;
use serde_json::{Value, json};

const CONFIGURED: Duration = Duration::from_secs(300);

const READ: &str = "{ backgroundPriority { priority maxDeferSecs configMaxDeferSecs } }";
const SET: &str = "mutation($priority: BackgroundPriority) { \
    setBackgroundPriority(priority: $priority) { priority maxDeferSecs configMaxDeferSecs } }";

/// A server's start, as `main.rs` does it: a handle at the configured wait,
/// with the stored choice applied before anything runs.
async fn start(store: &Arc<TursoStore>) -> (NoflexSchema, PressureHandle) {
    let pressure = PressureMonitor::new(PressureSettings {
        max_defer: CONFIGURED,
    })
    .handle();
    let control = Arc::new(BackgroundPriorityControl::new(pressure.clone()));
    control.restore(store.as_ref()).await.expect("restore");
    let schema = build_schema(SchemaContext {
        storage: Some(store.clone()),
        background_priority: Some(control),
        ..SchemaContext::default()
    });
    (schema, pressure)
}

async fn run(schema: &NoflexSchema, query: &str, variables: Value, who: RequestUser) -> Value {
    let response = schema
        .execute(
            Request::new(query)
                .variables(Variables::from_json(variables))
                .data(who),
        )
        .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    response.data.into_json().expect("json")
}

#[tokio::test]
async fn an_administrators_priority_replaces_the_configured_wait_until_cleared() {
    let store = Arc::new(TursoStore::open_temp().await.expect("temp store"));
    store.migrate().await.expect("migrate");
    let admin = RequestUser {
        user_id: UserId::new(),
        is_admin: true,
    };
    let viewer = RequestUser {
        user_id: UserId::new(),
        is_admin: false,
    };
    let (schema, pressure) = start(&store).await;

    assert_eq!(
        run(&schema, READ, json!({}), admin).await["backgroundPriority"],
        json!({ "priority": null, "maxDeferSecs": 300, "configMaxDeferSecs": 300 })
    );

    for (query, variables) in [(READ, json!({})), (SET, json!({ "priority": "CATCH_UP" }))] {
        let refused = schema
            .execute(
                Request::new(query)
                    .variables(Variables::from_json(variables))
                    .data(viewer),
            )
            .await;
        assert!(!refused.errors.is_empty(), "a viewer is refused {query}");
    }
    assert_eq!(pressure.max_defer(), CONFIGURED);

    assert_eq!(
        run(&schema, SET, json!({ "priority": "CATCH_UP" }), admin).await["setBackgroundPriority"],
        json!({ "priority": "CATCH_UP", "maxDeferSecs": 60, "configMaxDeferSecs": 300 })
    );
    assert_eq!(
        pressure.max_defer(),
        Duration::from_secs(60),
        "in force at once"
    );

    // A restart applies it before anything waits.
    let (restarted, pressure) = start(&store).await;
    assert_eq!(pressure.max_defer(), Duration::from_secs(60));
    assert_eq!(
        run(&restarted, READ, json!({}), admin).await["backgroundPriority"],
        json!({ "priority": "CATCH_UP", "maxDeferSecs": 60, "configMaxDeferSecs": 300 })
    );

    assert_eq!(
        run(&restarted, SET, json!({ "priority": null }), admin).await["setBackgroundPriority"],
        json!({ "priority": null, "maxDeferSecs": 300, "configMaxDeferSecs": 300 })
    );
    assert_eq!(pressure.max_defer(), CONFIGURED);
    let (_, pressure) = start(&store).await;
    assert_eq!(pressure.max_defer(), CONFIGURED, "cleared for good");
}
