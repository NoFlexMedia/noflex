// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use noflex_core::UserId;
use noflex_plugin_host::{
    EngineConfig, LoadedPlugin, PluginGrant, PluginGrants, PluginId, PluginRegistry,
    ProviderDependencyResolution, build_engine,
};
use noflex_storage::{
    Storage,
    domain::{PluginKvOp, PluginKvScope, PluginSettingWrite},
};
use noflex_storage_turso::TursoStore;

fn leb(mut n: usize, bytes: &mut Vec<u8>) {
    while n >= 128 {
        bytes.push((n as u8 & 127) | 128);
        n >>= 7;
    }
    bytes.push(n as u8);
}

fn guest(dir: &Path, component: &[u8], id: &str, minor: u16, dependencies: &str) -> PathBuf {
    let capabilities = if id == "undeclared" {
        r#"["inference.run", "http.egress", "http.private-network"]"#
    } else if id == "per-user" {
        r#"["providers.call", "http.egress", "user-secrets.read"]
user_secrets_read = ["token"]"#
    } else {
        r#"["providers.call", "inference.run", "http.egress", "http.private-network"]"#
    };
    let manifest = format!(
        r#"
manifest_version = 1
plugin_id = "{id}"
display_name = "Provider fixture"
version = "1"
noflex_api_version = "0.1"
hooks = ["user-link", "provider-operations"]
capabilities = {capabilities}
provider_service = true
http_egress_hosts = ["127.0.0.1"]

[[providers]]
contract = "fixture/echo"
major = 1
minor = {minor}
operations = ["echo", "reject", "unsafe-reject", "large-response", "large-request", "nested", "cycle", "ungranted", "slow", "budget", "legacy-inference", "private-egress"]
idempotent = ["echo", "reject"]
{dependencies}
"#
    );
    let path = dir.join(format!("{id}.wasm"));
    std::fs::write(&path, with_manifest(component, &manifest)).unwrap();
    path
}

/// `component` with `manifest` as its first `noflex:manifest` section, which
/// the host reads ahead of the one it was built with.
pub(crate) fn with_manifest(component: &[u8], manifest: &str) -> Vec<u8> {
    let name = b"noflex:manifest";
    let mut section = Vec::new();
    leb(name.len(), &mut section);
    section.extend(name);
    section.extend(manifest.as_bytes());
    let mut bytes = component[..8].to_vec();
    bytes.push(0);
    leb(section.len(), &mut bytes);
    bytes.extend(section);
    bytes.extend_from_slice(&component[8..]);
    bytes
}

fn load(registry: &PluginRegistry, id: &str) -> Arc<LoadedPlugin> {
    registry.get_plugin(&PluginId(id.into())).unwrap()
}

/// Provider routes by caller and contract, unchecked against manifests.
async fn routed(routes: HashMap<String, HashMap<String, Vec<String>>>) -> Arc<PluginGrants> {
    let grants = Arc::new(PluginGrants::default());
    for (caller, contracts) in routes {
        for (contract, providers) in contracts {
            grants
                .set(
                    &caller,
                    PluginGrant::ProviderRoute {
                        contract,
                        providers,
                    },
                )
                .await
                .expect("route");
        }
    }
    grants
}

fn echo_routes(targets: &[&str]) -> HashMap<String, Vec<String>> {
    HashMap::from([(
        "fixture/echo".into(),
        targets.iter().map(|id| (*id).into()).collect(),
    )])
}

async fn invoke(caller: &LoadedPlugin, user: UserId, operation: &str, provider: &str) -> String {
    let mut values = caller
        .call_link_complete(user.to_string(), operation.into(), provider.into())
        .await
        .unwrap()
        .unwrap();
    values.pop().unwrap().value
}

#[tokio::test]
async fn a_provider_cannot_hold_users_secrets() {
    let Some(wasm) = crate::fixtures::wasm("providers") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let component = std::fs::read(wasm).unwrap();
    let registry = PluginRegistry::new(build_engine(&EngineConfig::default()).unwrap()).unwrap();
    let error = registry
        .load_from(&guest(dir.path(), &component, "per-user", 2, ""))
        .unwrap_err();
    assert!(error.to_string().contains("users' secrets"), "{error}");
}

#[tokio::test]
async fn nested_provider_calls_keep_provenance_and_reject_reentry() {
    let Some(wasm) = crate::fixtures::wasm("providers") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let component = std::fs::read(wasm).unwrap();
    let registry = PluginRegistry::new(build_engine(&EngineConfig::default()).unwrap())
        .unwrap()
        .with_grants(
            routed(HashMap::from([
                (
                    "caller".into(),
                    echo_routes(&["old", "preferred", "other", "caller"]),
                ),
                ("preferred".into(), echo_routes(&["caller", "other"])),
                ("undeclared".into(), echo_routes(&["preferred"])),
            ]))
            .await,
        );
    for (id, minor) in [
        ("caller", 3),
        ("old", 1),
        ("other", 8),
        ("preferred", 3),
        ("undeclared", 3),
    ] {
        registry
            .load_from(&guest(dir.path(), &component, id, minor, ""))
            .unwrap();
    }
    let caller = load(&registry, "caller");
    let user = UserId::new();
    assert_eq!(
        invoke(&load(&registry, "undeclared"), user, "echo", "").await,
        "denied"
    );
    let discovery = caller
        .call_link_start(user.to_string())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(discovery.state, "preferred:3,other:8");
    assert_eq!(
        invoke(&caller, user, "echo", "").await,
        format!("preferred:caller:caller:hook:{user}:hello")
    );
    assert_eq!(
        invoke(&caller, user, "nested", "").await,
        format!("preferred:other:preferred:caller:hook:{user}:hello")
    );
    assert_eq!(
        invoke(&caller, user, "cycle", "").await,
        "preferred:reentrant"
    );
    assert_eq!(
        invoke(&caller, user, "budget", "").await,
        "preferred:limit-exceeded"
    );
    assert_eq!(
        invoke(&caller, user, "ungranted", "").await,
        "preferred:denied"
    );
    assert_eq!(
        invoke(&caller, user, "legacy-inference", "").await,
        "preferred:denied"
    );
    assert_eq!(
        invoke(&caller, user, "private-egress", "").await,
        "preferred:denied"
    );
    assert_eq!(invoke(&caller, user, "echo", "caller").await, "reentrant");
    assert_eq!(invoke(&caller, user, "echo", "old").await, "unavailable");
    assert_eq!(invoke(&caller, user, "echo", "ungranted").await, "denied");
    assert_eq!(invoke(&caller, user, "reject", "").await, "failed");
    assert_eq!(
        invoke(&caller, user, "fallback", "reject").await,
        format!("other:caller:caller:hook:{user}:hello")
    );
    assert_eq!(
        invoke(&caller, user, "fallback", "unsafe-reject").await,
        "failed"
    );
    assert_eq!(
        invoke(&caller, user, "large-request", "").await,
        "payload-too-large"
    );
    assert_eq!(
        invoke(&caller, user, "large-response", "").await,
        "payload-too-large"
    );

    let preferred = load(&registry, "preferred");
    let waiting = tokio::spawn({
        let caller = caller.clone();
        async move { invoke(&caller, user, "slow", "preferred").await }
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let state = preferred
                .call_link_start("waiting".into())
                .await
                .unwrap()
                .unwrap()
                .state;
            if state == "true" {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("provider received the call before it was retired");
    assert!(registry.unload(&PluginId("preferred".into())));
    assert_eq!(waiting.await.unwrap(), "unavailable");
    assert_eq!(
        invoke(&caller, user, "echo", "").await,
        format!("other:caller:caller:hook:{user}:hello")
    );

    let caller_id = PluginId("caller".into());
    let route = |providers: &[&str]| PluginGrant::ProviderRoute {
        contract: "fixture/echo".into(),
        providers: providers.iter().map(|id| (*id).into()).collect(),
    };
    registry.set_grant(&caller_id, route(&[])).await.unwrap();
    assert_eq!(
        invoke(&caller, user, "echo", "").await,
        "denied",
        "a revoked route stops the next call"
    );
    registry
        .set_grant(&caller_id, route(&["other"]))
        .await
        .unwrap();
    assert_eq!(
        invoke(&caller, user, "echo", "").await,
        format!("other:caller:caller:hook:{user}:hello"),
        "a granted route serves the next call"
    );
    assert!(
        registry
            .set_grant(&caller_id, route(&["caller"]))
            .await
            .is_err_and(|e| e.is_bad_input()),
        "a plugin isn't routed to itself"
    );

    registry
        .load_from(&guest(dir.path(), &component, "caller", 3, ""))
        .unwrap();
    assert_eq!(invoke(&caller, user, "echo", "").await, "denied");
}

const REQUIRED_ECHO: &str = r#"
[[provider_dependencies]]
contract = "fixture/echo"
operation = "echo"
major = 1
min_minor = 2
required = true
"#;
const OPTIONAL_RATINGS: &str = r#"
[[provider_dependencies]]
contract = "noflex/ratings"
operation = "fetch"
"#;

#[tokio::test]
async fn dependency_status_tracks_live_choices_and_failed_cycle_updates() {
    let Some(wasm) = crate::fixtures::wasm("providers") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let component = std::fs::read(wasm).unwrap();
    let registry = PluginRegistry::new(build_engine(&EngineConfig::default()).unwrap())
        .unwrap()
        .with_grants(
            routed(HashMap::from([
                ("root".into(), echo_routes(&["consumer"])),
                ("consumer".into(), echo_routes(&["old", "target"])),
                ("target".into(), echo_routes(&["consumer"])),
            ]))
            .await,
        );
    for (id, minor, deps) in [
        ("root", 3, ""),
        ("old", 1, ""),
        ("consumer", 3, &format!("{REQUIRED_ECHO}{OPTIONAL_RATINGS}")),
    ] {
        registry
            .load_from(&guest(dir.path(), &component, id, minor, deps))
            .unwrap();
    }
    let consumer = PluginId("consumer".into());
    let status = || registry.provider_dependencies(&consumer).unwrap();
    let root = load(&registry, "root");
    let user = UserId::new();
    assert_eq!(
        status()[0].resolution,
        ProviderDependencyResolution::Unavailable
    );
    assert!(!status()[1].dependency.required);
    assert_eq!(status()[1].resolution, ProviderDependencyResolution::Denied);
    assert_eq!(invoke(&root, user, "echo", "").await, "unavailable");

    registry
        .load_from(&guest(dir.path(), &component, "target", 3, ""))
        .unwrap();
    assert_eq!(
        status()[0].resolution,
        ProviderDependencyResolution::Ready {
            provider: PluginId("target".into()),
            minor: 3
        }
    );
    assert_eq!(
        invoke(&root, user, "nested", "").await,
        format!("consumer:target:consumer:root:hook:{user}:hello")
    );
    registry
        .load_from(&guest(dir.path(), &component, "target", 5, ""))
        .unwrap();
    assert_eq!(
        status()[0].resolution,
        ProviderDependencyResolution::Ready {
            provider: PluginId("target".into()),
            minor: 5
        },
    );
    let target = load(&registry, "target");
    let cycle = registry
        .load_from(&guest(dir.path(), &component, "target", 3, REQUIRED_ECHO))
        .unwrap_err();
    assert!(cycle.to_string().contains("dependency cycle"), "{cycle}");
    assert!(Arc::ptr_eq(&target, &load(&registry, "target")));
    assert_eq!(
        invoke(&root, user, "nested", "").await,
        format!("consumer:target:consumer:root:hook:{user}:hello")
    );

    let target_id = PluginId("target".into());
    let route = |ids: &[&str]| PluginGrant::ProviderRoute {
        contract: "fixture/echo".into(),
        providers: ids.iter().map(|id| (*id).into()).collect(),
    };
    registry.set_grant(&target_id, route(&[])).await.unwrap();
    registry
        .load_from(&guest(dir.path(), &component, "target", 3, REQUIRED_ECHO))
        .unwrap();
    let cycle = registry
        .set_grant(&target_id, route(&["consumer"]))
        .await
        .unwrap_err();
    assert!(cycle.to_string().contains("dependency cycle"), "{cycle}");
    registry
        .load_from(&guest(dir.path(), &component, "target", 5, ""))
        .unwrap();
    registry
        .set_grant(&target_id, route(&["consumer"]))
        .await
        .unwrap();
    assert_eq!(
        invoke(&root, user, "nested", "").await,
        format!("consumer:target:consumer:root:hook:{user}:hello")
    );
    assert!(registry.unload(&PluginId("target".into())));
    assert_eq!(
        status()[0].resolution,
        ProviderDependencyResolution::Unavailable
    );
    assert_eq!(invoke(&root, user, "echo", "").await, "unavailable");
}

fn first_party(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../plugins/{name}/target/wasm32-wasip3/release/{}.wasm",
        name.replace('-', "_"),
    ))
}

#[tokio::test]
async fn standard_contracts_use_first_party_hooks_and_exact_vector_identity() {
    let Some(wasm) = crate::fixtures::wasm("providers") else {
        return;
    };
    let Some(embedder) = crate::fixtures::wasm("embedder") else {
        return;
    };
    let artifacts = [
        "noflex-ratings-omdb",
        "noflex-embeddings-local",
        "noflex-siglip",
    ]
    .map(first_party);
    if artifacts.iter().any(|wasm| !wasm.is_file()) {
        eprintln!("skipping: build OMDb, local embeddings and SigLIP first");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let storage = Arc::new(
        TursoStore::open(dir.path().join("providers.db"))
            .await
            .unwrap(),
    );
    storage.migrate().await.unwrap();
    // Exercise the real plugin's service credential and parsed cache without upstream egress.
    storage
        .update_plugin_settings(
            "omdb",
            &[PluginSettingWrite {
                key: "api_key".into(),
                value: Some("cached-fixture".into()),
                secret: true,
            }],
        )
        .await
        .unwrap();
    storage
        .plugin_kv_apply(
            "omdb",
            PluginKvScope::Plugin,
            &[PluginKvOp::Put {
                key: "ratings/v1/tt0133093".into(),
                value: br#"{"ratings":[{"source":"imdb","value":8.5,"scale":10.0,"votes":42}]}"#
                    .to_vec(),
                expires_at: Some(time::OffsetDateTime::now_utc() + time::Duration::minutes(5)),
            }],
        )
        .await
        .unwrap();
    let registry = PluginRegistry::new(build_engine(&EngineConfig::default()).unwrap())
        .unwrap()
        .with_storage(storage)
        .with_grants(
            routed(HashMap::from([(
                "caller".into(),
                HashMap::from([
                    ("noflex/ratings".into(), vec!["omdb".into()]),
                    (
                        "noflex/text-embeddings".into(),
                        vec![
                            "local-embeddings".into(),
                            "siglip".into(),
                            "fixture-embedder".into(),
                        ],
                    ),
                ]),
            )]))
            .await,
        );
    for artifact in artifacts {
        registry.load_from(&artifact).unwrap();
    }
    registry.load_from(&embedder).unwrap();
    registry
        .load_from(&guest(
            dir.path(),
            &std::fs::read(wasm).unwrap(),
            "caller",
            3,
            OPTIONAL_RATINGS,
        ))
        .unwrap();
    let caller = load(&registry, "caller");
    let user = UserId::new();
    assert_eq!(
        invoke(&caller, user, "fetch-ratings", "").await,
        "omdb:imdb:8.5"
    );
    assert_eq!(
        invoke(&caller, user, "discover-embeddings", "").await,
        "local-embeddings:embeddinggemma-2-512:google/embeddinggemma-2:512:works,siglip:siglip2-base-p16-224:google/siglip2-base-patch16-224:768:photos,fixture-embedder:fixture-embed:fixture/embed-v1:8:works"
    );
    assert_eq!(
        invoke(&caller, user, "embed", "fixture-embedder").await,
        "fixture-embedder:fixture-embed:8"
    );
    assert_eq!(
        invoke(&caller, user, "embed-mismatch", "fixture-embedder").await,
        "unavailable"
    );
    assert_eq!(
        invoke(&caller, user, "embed", "local-embeddings").await,
        "failed",
        "a failing works embedder cannot fall back into a different namespace"
    );
    assert_eq!(invoke(&caller, user, "embed", "siglip").await, "failed");
}
