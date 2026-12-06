// SPDX-License-Identifier: AGPL-3.0-only

//! The photos under a dot on Places' map are read by id, the caller's own only.

use std::sync::Arc;

use noflex_graphql::{SchemaContext, build_schema};
use noflex_storage::{PhotoLibrary, Storage};
use noflex_storage_turso::TursoStore;
use time::{Duration, OffsetDateTime};

use super::photos::{land, run, user};

#[tokio::test]
async fn photos_by_id_come_in_order_and_only_the_callers_own() {
    let store = Arc::new(TursoStore::open_temp().await.expect("store"));
    store.migrate().await.expect("migrate");
    let admin = user("admin", true);
    let owner = user("owner", false);
    let other = user("other", false);
    for who in [&admin, &owner, &other] {
        store.upsert_user(who).await.expect("user");
    }
    let schema = build_schema(SchemaContext::new(store.clone() as Arc<dyn Storage>));
    for who in [&owner, &other] {
        let set = format!(
            r#"mutation {{ setPhotoPolicy(userId: "{}", input: {{ canCreateLibrary: true, allowOriginal: true, allowPregeneratedPreviews: true }}) {{ userId }} }}"#,
            who.id.into_uuid()
        );
        run(&schema, &admin, &set).await.expect("policy");
        run(
            &schema,
            who,
            r#"mutation { createPhotoLibrary(name: "Mine") { libraryId } }"#,
        )
        .await
        .expect("library");
    }
    let library = |id| {
        let store = store.clone();
        async move {
            let found: PhotoLibrary = store
                .photo_library_of(id)
                .await
                .expect("read")
                .expect("library");
            found.library_id
        }
    };
    let now = OffsetDateTime::now_utc();
    let mine = library(owner.id).await;
    let older = land(store.as_ref(), mine, 1, now - Duration::days(3)).await;
    let newer = land(store.as_ref(), mine, 2, now).await;
    let trashed = land(store.as_ref(), mine, 3, now).await;
    let theirs = land(store.as_ref(), library(other.id).await, 4, now).await;
    run(
        &schema,
        &owner,
        format!(
            r#"mutation {{ trashPhotos(workIds: ["{}"]) {{ workId }} }}"#,
            trashed.into_uuid()
        ),
    )
    .await
    .expect("trash");

    let ids = [older, theirs, trashed, newer]
        .map(|id| format!("\"{}\"", id.into_uuid()))
        .join(", ");
    let read = format!("{{ photoAssets(workIds: [{ids}]) {{ workId }} }}");
    let found = run(&schema, &owner, &read).await.expect("owner");
    assert_eq!(
        found["photoAssets"],
        serde_json::json!([
            { "workId": older.into_uuid().to_string() },
            { "workId": newer.into_uuid().to_string() },
        ]),
        "in the order asked, without another's photo or a trashed one"
    );
    let none = run(&schema, &admin, &read).await.expect("admin");
    assert_eq!(
        none["photoAssets"],
        serde_json::json!([]),
        "no library, nothing"
    );

    let many = (0..501)
        .map(|_| format!("\"{}\"", older.into_uuid()))
        .collect::<Vec<_>>()
        .join(", ");
    let refused = run(
        &schema,
        &owner,
        format!("{{ photoAssets(workIds: [{many}]) {{ workId }} }}"),
    )
    .await;
    assert!(refused.is_err(), "more than 500 at once is refused");
}
