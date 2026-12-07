// SPDX-License-Identifier: AGPL-3.0-only

use noflex_storage::{
    Storage,
    domain::{
        DurableTopic, Library, PluginEventDisposition, PluginEventId, ScanChanges, ScanEvent,
    },
};
use noflex_storage_turso::TursoStore;
use tempfile::TempDir;
use time::{Duration, OffsetDateTime};

#[tokio::test]
async fn interrupted_claim_and_ack_both_survive_reopen() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("replay.db");
    let topic = DurableTopic::ScanCompleted;
    let id = PluginEventId::default();
    let now = OffsetDateTime::now_utc();
    let later = now + Duration::minutes(10);
    let attempt = {
        let store = TursoStore::open(&path).await.unwrap();
        store.migrate().await.unwrap();
        let library = Library {
            name: "Movies".into(),
            ..Default::default()
        };
        store.upsert_library(&library).await.unwrap();
        let scan = ScanEvent {
            library_id: library.id,
            started_at: now,
            finished_at: Some(now),
            added: 1,
            updated: 0,
            removed: 0,
            errored: 0,
        };
        assert!(
            store
                .complete_scan(id, &scan, &ScanChanges::default())
                .await
                .unwrap()
        );
        store
            .claim_plugin_event("restart", topic, now)
            .await
            .unwrap()
            .unwrap()
    };
    assert_eq!(attempt.id, id);
    {
        let store = TursoStore::open(&path).await.unwrap();
        store.migrate().await.unwrap();
        assert!(
            store
                .claim_plugin_event("restart", topic, now)
                .await
                .unwrap()
                .is_none()
        );
        let resumed = store
            .claim_plugin_event("restart", topic, later)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(resumed.id, id);
        assert_ne!(resumed.generation, attempt.generation);
        assert!(
            store
                .settle_plugin_event(
                    "restart",
                    topic,
                    &resumed,
                    PluginEventDisposition::Advance,
                    later
                )
                .await
                .unwrap()
        );
    }
    let store = TursoStore::open(&path).await.unwrap();
    assert!(
        store
            .claim_plugin_event("restart", topic, later)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        store
            .claim_plugin_event("another-plugin", topic, later)
            .await
            .unwrap()
            .unwrap()
            .id,
        id
    );
}
