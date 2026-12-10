// SPDX-License-Identifier: AGPL-3.0-only
//
// Library search surface: mode dispatch (lexical / vector / hybrid),
// the no-embedder degrade paths, and kinds/limit handling. Reads are
// use an authenticated admin request. Most tests wire no PluginRegistry
// into the schema — that is exactly the embedder-absent environment the
// degrade paths exist for.

use std::sync::Arc;

use noflex_core::{EmbeddingTarget, LibraryId, UserId, WorkId, WorkKind};
use noflex_graphql::{SchemaContext, build_schema};
use noflex_plugin_host::{EngineConfig, PluginRegistry, RemoteEmbedder, build_engine};
use noflex_storage::{
    RequestUser,
    domain::{Library, LibraryConfig, LibraryKind, User, Work},
    store::Storage,
};
use noflex_storage_turso::TursoStore;
use time::OffsetDateTime;

fn seed_work(library: LibraryId, kind: WorkKind, title: &str) -> Work {
    let now = OffsetDateTime::now_utc();
    Work {
        id: WorkId::new(),
        kind,
        parent_id: None,
        library_id: library,
        title: title.to_string(),
        sort_title: title.to_string(),
        year: None,
        release_date: None,
        overview: None,
        external_ids: vec![],
        index_number: None,
        index_end: None,
        parent_index: None,
        metadata_status: noflex_core::MetadataStatus::Unconfirmed,
        tagline: None,
        original_title: None,
        community_rating: None,
        locked_fields: vec![],
        metadata_provider: None,
        scan_key: None,
        added_at: now,
        updated_at: now,
    }
}

struct Seeded {
    schema: noflex_graphql::NoflexSchema,
    request_user: RequestUser,
    store: Arc<TursoStore>,
    dune: Work,
    dune_prophecy: Work,
    alien: Work,
}

async fn seeded() -> Seeded {
    seeded_with(None).await
}

async fn seeded_with(plugins: Option<Arc<PluginRegistry>>) -> Seeded {
    let store = Arc::new(TursoStore::open_temp().await.expect("temp store"));
    store.migrate().await.expect("migrate");
    let schema = build_schema(SchemaContext {
        plugins,
        ..SchemaContext::new(store.clone())
    });
    let user = User {
        id: UserId::new(),
        username: "search-admin".to_string(),
        display_name: None,
        password_hash: "argon2id$placeholder".to_string(),
        is_admin: true,
        role: noflex_core::UserRole::Admin,
        created_at: OffsetDateTime::now_utc(),
        avatar_updated_at: None,
        has_pin: false,
        browses_people: false,
    };
    store.upsert_user(&user).await.expect("user");

    let lib = Library {
        id: LibraryId::new(),
        name: "Films".to_string(),
        kind: LibraryKind::Movies,
        paths: vec!["/srv/films".to_string()],
        config: LibraryConfig::default(),
    };
    store.upsert_library(&lib).await.expect("library");
    let dune = seed_work(lib.id, WorkKind::Movie, "Dune");
    let dune_prophecy = seed_work(lib.id, WorkKind::Series, "Dune: Prophecy");
    let alien = seed_work(lib.id, WorkKind::Movie, "Alien");
    for w in [&dune, &dune_prophecy, &alien] {
        store.upsert_work(w).await.expect("work");
    }

    Seeded {
        schema,
        request_user: RequestUser {
            user_id: user.id,
            is_admin: true,
        },
        store,
        dune,
        dune_prophecy,
        alien,
    }
}

impl Seeded {
    fn request(&self, query: impl Into<String>) -> async_graphql::Request {
        async_graphql::Request::new(query).data(self.request_user)
    }
}

fn hit_ids(data: &serde_json::Value) -> Vec<&str> {
    data["search"]["nodes"]
        .as_array()
        .expect("search hits")
        .iter()
        .map(|h| h["id"].as_str().expect("work id"))
        .collect()
}

#[tokio::test]
async fn lexical_search_matches_and_filters() {
    let s = seeded().await;

    let resp = s
        .schema
        .execute(s.request(
            r#"{ search(text: "dune", mode: LEXICAL) { nodes { id score matchedFields } } }"#,
        ))
        .await;
    assert!(resp.errors.is_empty(), "lexical: {:?}", resp.errors);
    let data = resp.data.into_json().unwrap();
    let hits = data["search"]["nodes"].as_array().expect("hits");
    assert_eq!(hits.len(), 2, "both dune works, not the unrelated one");
    for hit in hits {
        assert!(
            !hit["matchedFields"].as_array().expect("fields").is_empty(),
            "matched fields reported"
        );
    }

    // kinds restricts to the requested work kinds.
    let resp =
        s.schema
            .execute(s.request(
                r#"{ search(text: "dune", mode: LEXICAL, kinds: [MOVIE]) { nodes { id } } }"#,
            ))
            .await;
    assert!(resp.errors.is_empty(), "kinds: {:?}", resp.errors);
    let data = resp.data.into_json().unwrap();
    assert_eq!(hit_ids(&data), [s.dune.id.to_string().as_str()]);

    // `first` is clamped to 1..=100, so `first: 0` still returns one hit.
    let resp = s
        .schema
        .execute(s.request(r#"{ search(text: "dune", mode: LEXICAL, first: 0) { nodes { id } } }"#))
        .await;
    assert!(resp.errors.is_empty(), "first: {:?}", resp.errors);
    let data = resp.data.into_json().unwrap();
    assert_eq!(hit_ids(&data).len(), 1, "first: 0 clamps to 1");
}

#[tokio::test]
async fn hybrid_without_embedder_degrades_to_lexical() {
    let s = seeded().await;

    // Default mode is HYBRID; with no registry in the schema context
    // the resolver degrades to vectorless hybrid — the same hit set
    // lexical search returns.
    let resp = s
        .schema
        .execute(s.request(r#"{ search(text: "dune") { nodes { id } } }"#))
        .await;
    assert!(resp.errors.is_empty(), "hybrid: {:?}", resp.errors);
    let data = resp.data.into_json().unwrap();
    let mut hybrid_ids = hit_ids(&data);
    hybrid_ids.sort_unstable();

    let mut expected = vec![s.dune.id.to_string(), s.dune_prophecy.id.to_string()];
    expected.sort_unstable();
    assert_eq!(hybrid_ids, expected);
}

#[tokio::test]
async fn vector_mode_without_embedder_errors() {
    let s = seeded().await;

    let resp = s
        .schema
        .execute(s.request(r#"{ search(text: "dune", mode: VECTOR) { nodes { id } } }"#))
        .await;
    assert_eq!(resp.errors.len(), 1, "vector without embedder errors");
    assert!(
        resp.errors[0]
            .message
            .contains("no embedder plugin is available"),
        "unexpected error: {}",
        resp.errors[0].message
    );
}

/// An embedder whose every vector is zeros, as one misbehaving on its
/// hardware can return.
async fn zero_embedder() -> Arc<RemoteEmbedder> {
    use axum::{Json, routing::post};

    let app = axum::Router::new().route(
        "/v1/embeddings",
        post(|Json(body): Json<serde_json::Value>| async move {
            let data = (0..body["input"].as_array().expect("input").len())
                .map(|index| serde_json::json!({ "index": index, "embedding": [0.0, 0.0, 0.0] }))
                .collect::<Vec<_>>();
            Json(serde_json::json!({ "data": data }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move { axum::serve(listener, app).await });
    Arc::new(
        RemoteEmbedder::new(noflex_storage::domain::EmbeddingEndpoint {
            url: format!("http://{address}/v1"),
            api_key: None,
            model: "zeros".to_string(),
            dimensions: 3,
            request_dimensions: None,
            query_prefix: String::new(),
            document_prefix: String::new(),
        })
        .expect("client"),
    )
}

#[tokio::test]
async fn zero_query_vector_ranks_nothing_by_meaning() {
    let embedder = zero_embedder().await;
    let claim = embedder.claim().clone();
    let registry = Arc::new(
        PluginRegistry::new(build_engine(&EngineConfig::default()).expect("engine"))
            .expect("registry"),
    );
    registry.set_remote_embedder(Some(embedder));
    let s = seeded_with(Some(registry)).await;
    // A zero query is equally far from every real vector and right on top of
    // a zero one, so had it been used, Alien would come back as a match.
    for (work, vector) in [(&s.dune, [1.0, 0.0, 0.0]), (&s.alien, [0.0; 3])] {
        s.store
            .upsert_embedding(
                EmbeddingTarget::Work(work.id),
                &claim.namespace,
                &claim.model_id,
                &vector,
            )
            .await
            .expect("embedding");
    }

    let resp = s
        .schema
        .execute(s.request(r#"{ search(text: "dune") { nodes { id } } }"#))
        .await;
    assert!(resp.errors.is_empty(), "hybrid: {:?}", resp.errors);
    let data = resp.data.into_json().unwrap();
    let mut hybrid_ids = hit_ids(&data);
    hybrid_ids.sort_unstable();
    let mut expected = vec![s.dune.id.to_string(), s.dune_prophecy.id.to_string()];
    expected.sort_unstable();
    assert_eq!(hybrid_ids, expected, "hybrid falls back to lexical");

    let resp = s
        .schema
        .execute(s.request(r#"{ search(text: "dune", mode: VECTOR) { nodes { id } } }"#))
        .await;
    assert_eq!(resp.errors.len(), 1, "vector mode reports it: {resp:?}");
}

#[tokio::test]
async fn forbidden_search_hydration_stays_hidden() {
    let store = Arc::new(TursoStore::open_temp().await.expect("temp store"));
    store.migrate().await.expect("migrate");
    let user = User {
        id: UserId::new(),
        username: "restricted-search".to_string(),
        display_name: None,
        password_hash: "argon2id$placeholder".to_string(),
        is_admin: false,
        role: noflex_core::UserRole::User,
        created_at: OffsetDateTime::now_utc(),
        avatar_updated_at: None,
        has_pin: false,
        browses_people: false,
    };
    store.upsert_user(&user).await.expect("user");
    let allowed = Library {
        id: LibraryId::new(),
        name: "Allowed".to_string(),
        kind: LibraryKind::Movies,
        paths: vec!["/srv/allowed-search".to_string()],
        config: LibraryConfig::default(),
    };
    let forbidden = Library {
        id: LibraryId::new(),
        name: "Forbidden".to_string(),
        kind: LibraryKind::Movies,
        paths: vec!["/srv/forbidden-search".to_string()],
        config: LibraryConfig::default(),
    };
    store.upsert_library(&allowed).await.expect("allowed");
    store.upsert_library(&forbidden).await.expect("forbidden");
    store
        .grant_library_access(user.id, allowed.id)
        .await
        .expect("grant");
    let mut visible = seed_work(allowed.id, WorkKind::Movie, "Shared title");
    visible.year = Some(2024);
    let mut hidden = seed_work(forbidden.id, WorkKind::Movie, "Shared title");
    hidden.year = visible.year;
    store.upsert_work(&visible).await.expect("visible work");
    store.upsert_work(&hidden).await.expect("hidden work");

    let schema = build_schema(SchemaContext::new(store.clone()));
    let request_user = RequestUser {
        user_id: user.id,
        is_admin: false,
    };
    let response = schema
        .execute(
            async_graphql::Request::new(
                r#"{ search(text: "shared", mode: LEXICAL) { nodes { id work { id title } } } }"#,
            )
            .data(request_user),
        )
        .await;
    assert!(response.errors.is_empty(), "search: {:?}", response.errors);
    let data = response.data.into_json().expect("json");
    let hits = data["search"]["nodes"].as_array().expect("hits");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["id"], visible.id.to_string());
    assert_eq!(hits[0]["work"]["id"], visible.id.to_string());

    let mut other_kind = seed_work(allowed.id, WorkKind::Series, "Shared");
    other_kind.year = visible.year;
    let mut other_year = seed_work(allowed.id, WorkKind::Movie, "Shared");
    other_year.year = Some(2023);
    store.upsert_work(&other_kind).await.expect("other kind");
    store.upsert_work(&other_year).await.expect("other year");

    for mode in ["LEXICAL", "HYBRID"] {
        for (library, expected) in [(allowed.id, Some(visible.id)), (forbidden.id, None)] {
            let response = schema
                .execute(
                    async_graphql::Request::new(format!(
                        r#"{{ search(text: "shared", mode: {mode}, kinds: [MOVIE], first: 1,
                        filters: {{libraryId: "{library}", year: 2024}}) {{ nodes {{ id }} }} }}"#,
                    ))
                    .data(request_user),
                )
                .await;
            assert!(response.errors.is_empty(), "{mode}: {:?}", response.errors);
            let data = response.data.into_json().expect("json");
            let expected = expected.map(|id| id.to_string());
            assert_eq!(
                hit_ids(&data),
                expected.as_deref().into_iter().collect::<Vec<_>>()
            );
        }
    }
}

#[tokio::test]
async fn lexical_hit_hydrates_work_and_round_trips_id() {
    let s = seeded().await;

    // Hydrated `work { title }` matches the inserted row, and
    // `id` round-trips back to the same id — so clients can
    // consume hits without a follow-up `getWork` roundtrip.
    let resp = s
        .schema
        .execute(s.request(
            r#"{ search(text: "dune", mode: LEXICAL, kinds: [MOVIE]) { nodes {
                id
                work { id title kind }
            } } }"#,
        ))
        .await;
    assert!(resp.errors.is_empty(), "hydrate: {:?}", resp.errors);
    let data = resp.data.into_json().unwrap();
    let hits = data["search"]["nodes"].as_array().expect("hits");
    assert_eq!(hits.len(), 1, "kinds narrows to the movie");
    let hit = &hits[0];
    assert_eq!(
        hit["id"].as_str().expect("id"),
        s.dune.id.to_string(),
        "id round-trips"
    );
    assert_eq!(
        hit["work"]["title"].as_str().expect("hydrated title"),
        s.dune.title,
        "hydrated title matches the seeded row"
    );
    assert_eq!(
        hit["work"]["id"].as_str().expect("hydrated id"),
        s.dune.id.to_string(),
        "hydrated id matches id"
    );
}
