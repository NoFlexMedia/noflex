// SPDX-License-Identifier: AGPL-3.0-only
//
// Writers racing on separate threads, which the single-task conformance
// suite can't make overlap.

use std::sync::Arc;

use noflex_core::{TagTarget, WorkId};
use noflex_storage::{Storage, domain::ProviderTag};
use noflex_storage_turso::TursoStore;
use tempfile::TempDir;

fn keep_stored(_: &serde_json::Value, _: &serde_json::Value) -> Option<serde_json::Value> {
    None
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn works_credited_with_a_new_tag_at_once_share_it() {
    let dir = TempDir::new().expect("tempdir");
    let store = Arc::new(
        TursoStore::open(&dir.path().join("race.db"))
            .await
            .expect("open"),
    );
    store.migrate().await.expect("migrate");
    const CALLS: usize = 8;
    for round in 0..20 {
        // A cast in common, as the episodes of one season have.
        let cast: Vec<ProviderTag> = (0..20)
            .map(|n| ProviderTag {
                namespace: "person".into(),
                slug: format!("guest-{round}-{n}"),
                display: format!("Guest {round} {n}"),
                metadata: serde_json::json!({}),
                assignment: serde_json::json!({}),
            })
            .collect();
        let start = Arc::new(tokio::sync::Barrier::new(CALLS));
        let calls: Vec<_> = (0..CALLS)
            .map(|_| {
                let (store, cast, start) = (Arc::clone(&store), cast.clone(), Arc::clone(&start));
                tokio::spawn(async move {
                    start.wait().await;
                    store
                        .replace_provider_tags(
                            TagTarget::Work(WorkId::new()),
                            "provider:test",
                            &cast,
                            keep_stored,
                        )
                        .await
                })
            })
            .collect();
        let mut credited = Vec::new();
        for call in calls {
            credited.push(call.await.expect("joined").expect("credited"));
        }
        assert!(
            credited.iter().all(|ids| *ids == credited[0]),
            "round {round}"
        );
    }
}
