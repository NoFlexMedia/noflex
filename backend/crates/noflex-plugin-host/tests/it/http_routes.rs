// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use bytes::Bytes;
use futures::{FutureExt as _, StreamExt as _};
use noflex_core::{UserId, UserRole};
use noflex_plugin_host::{
    EngineConfig, HookKind, HostError, PluginGrant, PluginId, PluginRegistry, build_engine,
    http_routes::{
        AdmittedHttpRoute, RouteBody, RouteError, RouteInput, RouteRequestBody, RouteResponse,
    },
};
use noflex_storage::{Storage, domain::User};
use noflex_storage_turso::TursoStore;
use time::OffsetDateTime;

async fn invoke(route: AdmittedHttpRoute, user: UserId) -> Result<RouteResponse, RouteError> {
    route
        .invoke(
            RouteInput {
                query: vec![("q".into(), "one".into()), ("q".into(), "two".into())],
                headers: vec![("accept".into(), "text/plain".into())],
                body: RouteRequestBody::Buffered(b"input bytes".to_vec()),
            },
            Some((user, UserRole::Guest)),
            Instant::now() + Duration::from_secs(60),
        )
        .await
}

fn buffered(response: RouteResponse) -> Bytes {
    let RouteBody::Buffered(bytes) = response.body else {
        panic!("expected a buffered route");
    };
    bytes
}

#[tokio::test]
async fn dispatches_guest_and_never_starts_stale_admissions() {
    let Some(wasm) = super::fixtures::wasm("http-routes") else {
        eprintln!("skipping: could not build HTTP route fixture");
        return;
    };
    let engine = build_engine(&EngineConfig::default()).unwrap();
    let storage = Arc::new(TursoStore::open_temp().await.unwrap());
    storage.migrate().await.unwrap();
    let registry = PluginRegistry::new(engine.clone())
        .unwrap()
        .with_storage(storage.clone());
    let id = PluginId("fixture-http".into());
    let user = UserId::new();
    storage
        .upsert_user(&User {
            id: user,
            username: "fixture".into(),
            display_name: None,
            password_hash: String::new(),
            is_admin: false,
            role: UserRole::Guest,
            created_at: OffsetDateTime::now_utc(),
            avatar_updated_at: None,
            has_pin: false,
            browses_people: false,
        })
        .await
        .unwrap();
    let echo = || {
        registry
            .http_route(&id.0, "POST", "echo/caf%C3%A9")
            .and_then(|route| route.admit())
    };
    assert!(matches!(echo(), Err(RouteError::NotFound)));
    let info = registry.load_from(&wasm).unwrap();
    assert_eq!(info.hooks, [HookKind::HttpRoutes]);
    let old = echo().unwrap();
    registry.load_from(&wasm).unwrap();
    assert!(matches!(invoke(old, user).await, Err(RouteError::NotFound)));

    let response = invoke(echo().unwrap(), user).await.unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(
        buffered(response),
        format!(
            "{user} guest POST [(\"value\", \"café\")] [(\"q\", \"one\"), (\"q\", \"two\")] [(\"accept\", \"text/plain\")]\ninput bytes"
        ),
    );
    let oversize = registry
        .http_route(&id.0, "GET", "oversize")
        .unwrap()
        .admit()
        .unwrap();
    assert!(matches!(
        invoke(oversize, user).await,
        Err(RouteError::BadGuest)
    ));

    let path = format!("callback/{user}");
    let public = |routes: &[&str]| PluginGrant::PublicRoutes {
        routes: routes.iter().map(|key| (*key).into()).collect(),
    };
    let callback = || registry.http_route(&id.0, "POST", &path);
    assert!(matches!(callback(), Err(RouteError::NotFound)));
    registry
        .grants()
        .set("some-other-plugin", public(&["callback"]))
        .await
        .unwrap();
    assert!(matches!(callback(), Err(RouteError::NotFound)));
    for wrong in [&["Callback"][..], &["*"], &["echo"]] {
        assert!(
            registry
                .set_grant(&id, public(wrong))
                .await
                .is_err_and(|e| e.is_bad_input()),
            "only a declared public route's exact key is granted: {wrong:?}"
        );
    }
    assert!(matches!(callback(), Err(RouteError::NotFound)));
    registry
        .set_grant(&id, public(&["callback"]))
        .await
        .unwrap();
    let callback = callback().unwrap();
    assert!(callback.is_public());
    assert_eq!(
        buffered(invoke(callback.admit().unwrap(), user).await.unwrap()),
        "anonymous; [(\"q\", \"one\"), (\"q\", \"two\")]; [(\"accept\", \"text/plain\")]"
    );
    assert!(
        !registry
            .http_route(&id.0, "POST", "echo/a")
            .unwrap()
            .is_public()
    );
    registry.set_grant(&id, public(&[])).await.unwrap();
    assert!(
        matches!(
            registry.http_route(&id.0, "POST", &path),
            Err(RouteError::NotFound)
        ),
        "a revoked public route is gone for the next request"
    );
    registry
        .set_grant(&id, public(&["callback"]))
        .await
        .unwrap();

    let admitted = echo().unwrap();
    assert!(registry.unload(&id));
    assert!(matches!(
        registry.http_route(&id.0, "POST", &path),
        Err(RouteError::NotFound)
    ));
    assert!(matches!(echo(), Err(RouteError::NotFound)));
    assert!(matches!(
        invoke(admitted, user).await,
        Err(RouteError::NotFound)
    ));

    let disabled = PluginRegistry::new(engine)
        .unwrap()
        .with_disabled([id.0.clone()]);
    assert!(matches!(
        disabled.load_from(&wasm),
        Err(HostError::Disabled { .. })
    ));
    assert!(matches!(
        disabled.http_route(&id.0, "POST", "echo/a"),
        Err(RouteError::NotFound)
    ));
}

#[tokio::test]
async fn streams_bounded_chunks_and_keeps_disconnected_guest_charged() {
    let Some(wasm) = super::fixtures::wasm("http-routes") else {
        eprintln!("skipping: could not build HTTP route fixture");
        return;
    };
    let registry = PluginRegistry::new(build_engine(&EngineConfig::default()).unwrap()).unwrap();
    registry.load_from(&wasm).unwrap();
    let admit = |path: &str| {
        registry
            .http_route("fixture-http", "GET", path)
            .and_then(|route| route.admit())
    };
    let user = UserId::new();
    let response = invoke(admit("stream/normal").unwrap(), user).await.unwrap();
    assert_eq!(response.status, 200);
    let RouteBody::Streaming(mut body) = response.body else {
        panic!("expected streamed response");
    };
    assert_eq!(body.next().await.unwrap().unwrap(), "first");
    assert!(body.next().now_or_never().is_none());
    assert_eq!(body.next().await.unwrap().unwrap(), "second");
    assert!(body.next().await.is_none());

    let response = invoke(admit("stream/normal").unwrap(), user).await.unwrap();
    let RouteBody::Streaming(mut body) = response.body else {
        panic!("expected streamed response");
    };
    assert_eq!(body.next().await.unwrap().unwrap(), "first");
    let other_slots: Vec<_> = (0..3).map(|_| admit("oversize").unwrap()).collect();
    drop(body);
    assert!(matches!(admit("oversize"), Err(RouteError::Busy)));
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match admit("oversize") {
                Ok(_) => break,
                Err(RouteError::Busy) => tokio::time::sleep(Duration::from_millis(10)).await,
                Err(error) => panic!("unexpected admission failure: {error}"),
            }
        }
    })
    .await
    .expect("the tail releases the permit after the disconnect");
    drop(other_slots);
    let plugin = registry
        .get_plugin(&PluginId("fixture-http".into()))
        .unwrap();
    assert_eq!(plugin.health.read().unwrap().instance_restarts, 0);

    let response = invoke(admit("stream/large").unwrap(), user).await.unwrap();
    let RouteBody::Streaming(mut body) = response.body else {
        panic!("expected streamed response");
    };
    let mut bytes = 0;
    while let Some(chunk) = body.next().await {
        match chunk {
            Ok(chunk) => {
                assert!(chunk.len() <= 16 * 1024);
                bytes += chunk.len();
            }
            Err(error) => {
                assert_eq!(error, RouteError::BadGuest);
                assert_eq!(bytes, 64 * 1024 * 1024);
                return;
            }
        }
    }
    panic!("an oversized stream must not end successfully");
}

#[tokio::test]
async fn unfinished_upload_outlives_neither_deadline_nor_reload() {
    let Some(wasm) = super::fixtures::wasm("http-routes") else {
        eprintln!("skipping: could not build HTTP route fixture");
        return;
    };
    let registry = PluginRegistry::new(build_engine(&EngineConfig::default()).unwrap()).unwrap();
    let id = "fixture-http";
    registry
        .grants()
        .set(
            id,
            PluginGrant::PublicRoutes {
                routes: vec!["upload-stream".into()],
            },
        )
        .await
        .unwrap();
    for expected in [RouteError::TimedOut, RouteError::NotFound] {
        registry.load_from(&wasm).unwrap();
        let route = registry
            .http_route(id, "PUT", "upload/early")
            .and_then(|route| route.admit())
            .unwrap();
        let (body_polled, ready) = tokio::sync::oneshot::channel();
        let body = futures::stream::once(async move {
            let _ = body_polled.send(());
            std::future::pending().await
        });
        let budget = if expected == RouteError::TimedOut {
            Duration::from_millis(200)
        } else {
            Duration::from_secs(5)
        };
        let invoke = tokio::spawn(route.invoke(
            RouteInput {
                query: vec![],
                headers: vec![],
                body: RouteRequestBody::Streaming(Box::pin(body)),
            },
            None,
            Instant::now() + budget,
        ));
        ready.await.unwrap();
        if expected == RouteError::NotFound {
            assert!(registry.unload(&PluginId(id.into())));
        }
        assert!(matches!(invoke.await.unwrap(), Err(error) if error == expected));
    }
}

#[tokio::test]
async fn aborts_committed_stream_on_reload_or_guest_trap() {
    let Some(wasm) = super::fixtures::wasm("http-routes") else {
        eprintln!("skipping: could not build HTTP route fixture");
        return;
    };
    let registry = PluginRegistry::new(build_engine(&EngineConfig::default()).unwrap()).unwrap();
    for (path, expected) in [
        ("stream/normal", RouteError::NotFound),
        ("stream/trap", RouteError::BadGuest),
    ] {
        registry.load_from(&wasm).unwrap();
        let route = registry.http_route("fixture-http", "GET", path).unwrap();
        let response = invoke(route.admit().unwrap(), UserId::new()).await.unwrap();
        let RouteBody::Streaming(mut body) = response.body else {
            panic!("expected streamed response");
        };
        assert_eq!(body.next().await.unwrap().unwrap(), "first");
        if expected == RouteError::NotFound {
            registry.load_from(&wasm).unwrap();
        }
        assert_eq!(body.next().await.unwrap().unwrap_err(), expected);
    }
}

#[tokio::test]
async fn per_user_routes_answer_only_through_their_url_and_for_its_user() {
    let Some(wasm) = super::fixtures::wasm("http-routes") else {
        eprintln!("skipping: could not build HTTP route fixture");
        return;
    };
    let registry = PluginRegistry::new(build_engine(&EngineConfig::default()).unwrap()).unwrap();
    registry.load_from(&wasm).unwrap();
    let id = PluginId("fixture-http".into());
    let plays = || registry.webhook_route(&id.0, "POST", "plays/started");
    assert!(matches!(plays(), Err(RouteError::NotFound)));
    assert!(registry.webhook_routes().is_empty());
    registry
        .set_grant(
            &id,
            PluginGrant::PublicRoutes {
                routes: vec!["plays".into(), "callback".into()],
            },
        )
        .await
        .unwrap();
    assert!(
        matches!(
            registry.http_route(&id.0, "POST", "plays/started"),
            Err(RouteError::NotFound)
        ),
        "a per-user route has no anonymous URL"
    );
    assert!(
        matches!(
            registry.webhook_route(&id.0, "POST", "callback/x"),
            Err(RouteError::NotFound)
        ),
        "nor does a plain route have a per-user one"
    );
    let routes = registry.webhook_routes();
    assert_eq!(
        routes
            .iter()
            .map(|route| (route.key.as_str(), route.label.as_deref()))
            .collect::<Vec<_>>(),
        [("plays", Some("Play events"))]
    );

    let route = plays().unwrap();
    assert_eq!(route.key(), "plays");
    let unbound = route
        .admit()
        .unwrap()
        .invoke(
            RouteInput {
                query: Vec::new(),
                headers: Vec::new(),
                body: RouteRequestBody::Buffered(Vec::new()),
            },
            None,
            Instant::now() + Duration::from_secs(60),
        )
        .await;
    assert!(matches!(unbound, Err(RouteError::Unauthenticated)));
    let user = UserId::new();
    let response = invoke(plays().unwrap().admit().unwrap(), user)
        .await
        .unwrap();
    assert!(
        String::from_utf8(buffered(response).to_vec())
            .unwrap()
            .starts_with(&format!("{user} guest POST [(\"event\", \"started\")]")),
        "the handler acts for the URL's user"
    );
}

/// The fixture's component under a manifest holding users' secrets.
fn holding_user_secrets(
    dir: &std::path::Path,
    wasm: &std::path::Path,
    per_user: bool,
) -> std::path::PathBuf {
    let manifest = format!(
        r#"
manifest_version = 1
plugin_id = "fixture-http"
display_name = "HTTP fixture"
version = "1"
noflex_api_version = "0.1"
capabilities = ["user-secrets.read"]
user_secrets_read = ["token"]

[[routes]]
method = "POST"
path = "plays/{{event}}"
key = "plays"
public = true
per_user = {per_user}
"#
    );
    let path = dir.join(format!("per-user-{per_user}.wasm"));
    let component = std::fs::read(wasm).unwrap();
    std::fs::write(
        &path,
        super::providers::with_manifest(&component, &manifest),
    )
    .unwrap();
    path
}

#[tokio::test]
async fn a_plugin_holding_users_secrets_may_serve_only_per_user_public_routes() {
    let Some(wasm) = super::fixtures::wasm("http-routes") else {
        eprintln!("skipping: could not build HTTP route fixture");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let registry = PluginRegistry::new(build_engine(&EngineConfig::default()).unwrap()).unwrap();
    let error = registry
        .load_from(&holding_user_secrets(dir.path(), &wasm, false))
        .unwrap_err();
    assert!(error.to_string().contains("users' secrets"), "{error}");
    registry
        .load_from(&holding_user_secrets(dir.path(), &wasm, true))
        .expect("a per-user route acts for one user");
}
