// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{WorkId, WorkKind, events::EventChange};
use time::{Duration, OffsetDateTime};

use super::{make_edition, make_media, make_photo_library, make_user, make_work, test_library};
use crate::{
    Storage,
    domain::{
        DurableTopic, LibraryKind, MAX_DURABLE_SCAN_WORK_IDS, PLUGIN_EVENT_RETENTION,
        PluginEventDisposition, PluginEventId, PluginEventPayload, ScanChanges, ScanEvent,
    },
};

pub(super) async fn run<S: Storage + ?Sized>(store: &S) {
    let library = test_library("Replayable scans");
    store.upsert_library(&library).await.unwrap();
    let owner = make_user("durable-photos-owner", false);
    store.upsert_user(&owner).await.unwrap();
    let (mut private, photos) = make_photo_library(owner.id, "Private scans");
    private.kind = LibraryKind::Movies;
    store.create_photo_library(&private, &photos).await.unwrap();
    assert_eq!(
        store.plugin_event_library_name(library.id).await.unwrap(),
        Some(library.name.clone())
    );
    assert!(
        store
            .plugin_event_library_name(private.id)
            .await
            .unwrap()
            .is_none()
    );

    let now = OffsetDateTime::now_utc();
    let scan = ScanEvent {
        library_id: library.id,
        started_at: now - Duration::seconds(1),
        finished_at: Some(now),
        added: 7,
        updated: 0,
        removed: 0,
        errored: 0,
    };
    let changes = ScanChanges {
        added: (0..MAX_DURABLE_SCAN_WORK_IDS + 1)
            .map(|_| WorkId::new())
            .collect(),
        ..Default::default()
    };
    let private_scan = ScanEvent {
        library_id: private.id,
        ..scan.clone()
    };
    assert!(
        !store
            .complete_scan(PluginEventId::default(), &private_scan, &changes)
            .await
            .unwrap()
    );
    let mut photos_kind = test_library("Photos-kind scans");
    photos_kind.kind = LibraryKind::Photos;
    store.upsert_library(&photos_kind).await.unwrap();
    assert!(
        store
            .plugin_event_library_name(photos_kind.id)
            .await
            .unwrap()
            .is_none()
    );
    let photos_kind_scan = ScanEvent {
        library_id: photos_kind.id,
        ..scan.clone()
    };
    assert!(
        !store
            .complete_scan(PluginEventId::default(), &photos_kind_scan, &changes)
            .await
            .unwrap()
    );
    let topic = DurableTopic::ScanCompleted;
    assert!(
        store
            .claim_plugin_event("scan-a", topic, now)
            .await
            .unwrap()
            .is_none()
    );

    let id = PluginEventId::default();
    let second_id = PluginEventId::default();
    let incomplete = ScanEvent {
        finished_at: None,
        ..scan.clone()
    };
    assert!(
        store
            .complete_scan(id, &incomplete, &changes)
            .await
            .is_err()
    );
    assert!(store.complete_scan(id, &scan, &changes).await.unwrap());
    assert!(
        store
            .complete_scan(second_id, &scan, &changes)
            .await
            .unwrap()
    );

    let a = store
        .claim_plugin_event("scan-a", topic, now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(a.id, id);
    assert_eq!(a.library_id, library.id);
    let PluginEventPayload::ScanCompleted { added, works, .. } = &a.payload else {
        panic!("expected a scan completion")
    };
    assert_eq!(*added, 7);
    assert_eq!(works.added, changes.added[..MAX_DURABLE_SCAN_WORK_IDS]);
    assert_eq!(
        store
            .claim_plugin_event("scan-a", topic, now)
            .await
            .unwrap()
            .map(|again| again.id),
        Some(a.id),
        "claiming twice reads the same event"
    );

    let due = now + Duration::seconds(10);
    assert!(
        store
            .settle_plugin_event(
                "scan-a",
                topic,
                &a,
                PluginEventDisposition::RetryAt(due),
                now
            )
            .await
            .unwrap()
    );
    assert!(
        store
            .claim_plugin_event("scan-a", topic, now)
            .await
            .unwrap()
            .is_none()
    );
    let b = store
        .claim_plugin_event("scan-b", topic, now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(b.id, a.id);
    assert_eq!(b.failures, 0);

    let retry = store
        .claim_plugin_event("scan-a", topic, due)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retry.id, a.id);
    assert_eq!(retry.failures, 1);
    assert!(
        store
            .settle_plugin_event(
                "scan-a",
                topic,
                &retry,
                PluginEventDisposition::Advance,
                due
            )
            .await
            .unwrap()
    );
    assert!(
        !store
            .settle_plugin_event(
                "scan-a",
                topic,
                &retry,
                PluginEventDisposition::RetryAt(due + Duration::hours(1)),
                due
            )
            .await
            .unwrap(),
        "a cursor never moves back"
    );
    assert_eq!(
        store
            .claim_plugin_event("scan-a", topic, due)
            .await
            .unwrap()
            .unwrap()
            .id,
        second_id
    );

    let expired = now + PLUGIN_EVENT_RETENTION;
    assert!(
        store
            .claim_plugin_event("scan-fresh", topic, expired)
            .await
            .unwrap()
            .is_none()
    );
    store.prune_plugin_events(expired, &[]).await.unwrap();
    assert!(
        store
            .claim_plugin_event("scan-fresh", topic, now)
            .await
            .unwrap()
            .is_none()
    );

    assert!(
        store
            .complete_scan(PluginEventId::default(), &scan, &changes)
            .await
            .unwrap()
    );
    let later_owner = make_user("durable-photos-conversion-owner", false);
    store.upsert_user(&later_owner).await.unwrap();
    let (mut converted, mut converted_photos) = make_photo_library(later_owner.id, "Now private");
    converted.id = library.id;
    converted_photos.library_id = library.id;
    store
        .create_photo_library(&converted, &converted_photos)
        .await
        .unwrap();
    assert!(
        store
            .claim_plugin_event("scan-fresh", topic, now)
            .await
            .unwrap()
            .is_none()
    );
    store.delete_user(later_owner.id).await.unwrap();
    store.delete_user(owner.id).await.unwrap();
    store.delete_library(photos_kind.id).await.unwrap();
    scanned_file_writes_and_removals(store).await;
    scanned_files_exclude_photos(store).await;
    acknowledged_events_are_pruned(store).await;
}

async fn scanned_file_writes_and_removals<S: Storage + ?Sized>(store: &S) {
    let library = test_library("Replayable files");
    store.upsert_library(&library).await.unwrap();
    let now = OffsetDateTime::now_utc();
    let work = make_work(library.id, "Scanned file", now);
    store.upsert_work(&work).await.unwrap();
    let edition = make_edition(work.id, "Default");
    store.upsert_edition(&edition).await.unwrap();
    let file = make_media(edition.id, "/srv/tx/plugin-event.mkv", now);
    let id = PluginEventId::default();
    let topic = DurableTopic::MediaFileChanged;

    let mut tx = store.begin().await.unwrap();
    let add = tx
        .upsert_scanned_media_file(library.id, &file, id)
        .await
        .unwrap()
        .unwrap();
    tx.rollback().await.unwrap();
    assert!(store.media_file_by_id(file.id).await.unwrap().is_none());
    assert!(
        store
            .claim_plugin_event("files", topic, now)
            .await
            .unwrap()
            .is_none()
    );

    let mut tx = store.begin().await.unwrap();
    assert_eq!(
        tx.upsert_scanned_media_file(library.id, &file, id)
            .await
            .unwrap(),
        Some(add)
    );
    tx.commit().await.unwrap();
    assert_eq!(add.change, EventChange::Added);

    let mut tx = store.begin().await.unwrap();
    let mut updated = file.clone();
    updated.size_bytes += 1;
    let update_id = PluginEventId::default();
    let update = tx
        .upsert_scanned_media_file(library.id, &updated, update_id)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(update.change, EventChange::Updated);

    let mut tx = store.begin().await.unwrap();
    assert!(
        tx.remove_scanned_media_file(library.id, file.id, id)
            .await
            .is_err(),
        "outbox insertion must reject a duplicate ID"
    );
    tx.rollback().await.unwrap();
    assert!(store.media_file_by_id(file.id).await.unwrap().is_some());
    assert!(store.get_work(work.id).await.unwrap().is_some());

    let removal_id = PluginEventId::default();
    let mut tx = store.begin().await.unwrap();
    assert!(
        tx.remove_scanned_media_file(test_library("other").id, file.id, removal_id)
            .await
            .unwrap()
            .is_none()
    );
    let (pruned, removal) = tx
        .remove_scanned_media_file(library.id, file.id, removal_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pruned.removed_works, [work.id]);
    assert!(
        tx.remove_scanned_media_file(library.id, file.id, PluginEventId::default())
            .await
            .unwrap()
            .is_none()
    );
    tx.commit().await.unwrap();
    let removal = removal.unwrap();
    assert_eq!(removal.change, EventChange::Removed);
    assert_eq!(
        (removal.media_file, removal.work, removal.kind),
        (file.id, work.id, WorkKind::Movie)
    );
    assert!(store.get_work(work.id).await.unwrap().is_none());

    for (id, event) in [(id, add), (update_id, update), (removal_id, removal)] {
        let delivery = store
            .claim_plugin_event("files", topic, now)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(delivery.id, id);
        assert_eq!(
            delivery.payload,
            PluginEventPayload::MediaFileChanged(event)
        );
        assert!(
            store
                .settle_plugin_event(
                    "files",
                    topic,
                    &delivery,
                    PluginEventDisposition::Advance,
                    now
                )
                .await
                .unwrap()
        );
    }
    assert!(
        store
            .claim_plugin_event("files", topic, now)
            .await
            .unwrap()
            .is_none()
    );

    let mut private = library;
    private.kind = LibraryKind::Photos;
    store.upsert_library(&private).await.unwrap();
    assert!(
        store
            .claim_plugin_event("late-files", topic, now)
            .await
            .unwrap()
            .is_none()
    );
    store.delete_library(private.id).await.unwrap();
}

async fn scanned_files_exclude_photos<S: Storage + ?Sized>(store: &S) {
    let now = OffsetDateTime::now_utc();
    let owner = make_user("durable-files-photos-owner", false);
    store.upsert_user(&owner).await.unwrap();
    let (mut private, photos) = make_photo_library(owner.id, "Private files");
    // Exercise the subtype check independently of the library kind.
    private.kind = LibraryKind::Movies;
    store.create_photo_library(&private, &photos).await.unwrap();
    let mut photos_kind = test_library("Photos-kind files");
    photos_kind.kind = LibraryKind::Photos;
    store.upsert_library(&photos_kind).await.unwrap();
    for library in [private.id, photos_kind.id] {
        let work = make_work(library, "File in Photos library", now);
        let edition = make_edition(work.id, "Default");
        let file = make_media(edition.id, "/srv/tx/plugin-event-private.mkv", now);
        let mut tx = store.begin().await.unwrap();
        tx.upsert_work(&work).await.unwrap();
        tx.upsert_edition(&edition).await.unwrap();
        assert!(
            tx.upsert_scanned_media_file(library, &file, PluginEventId::default())
                .await
                .unwrap()
                .is_none()
        );
        let (_, event) = tx
            .remove_scanned_media_file(library, file.id, PluginEventId::default())
            .await
            .unwrap()
            .unwrap();
        assert!(event.is_none());
        tx.commit().await.unwrap();
    }
    assert!(
        store
            .claim_plugin_event("private-files", DurableTopic::MediaFileChanged, now)
            .await
            .unwrap()
            .is_none()
    );
    store.delete_user(owner.id).await.unwrap();
    store.delete_library(photos_kind.id).await.unwrap();
}

/// Claims and acknowledges `plugin`'s events in order until `id`, returning
/// whether it was still there.
async fn ack_through<S: Storage + ?Sized>(
    store: &S,
    plugin: &str,
    topic: DurableTopic,
    id: PluginEventId,
    now: OffsetDateTime,
) -> bool {
    while let Some(delivery) = store.claim_plugin_event(plugin, topic, now).await.unwrap() {
        assert!(
            store
                .settle_plugin_event(
                    plugin,
                    topic,
                    &delivery,
                    PluginEventDisposition::Advance,
                    now
                )
                .await
                .unwrap()
        );
        if delivery.id == id {
            return true;
        }
    }
    false
}

async fn acknowledged_events_are_pruned<S: Storage + ?Sized>(store: &S) {
    let library = test_library("Pruned scans");
    store.upsert_library(&library).await.unwrap();
    let now = OffsetDateTime::now_utc();
    let scan = ScanEvent {
        library_id: library.id,
        started_at: now,
        finished_at: Some(now),
        added: 1,
        updated: 0,
        removed: 0,
        errored: 0,
    };
    let (first, second) = (PluginEventId::default(), PluginEventId::default());
    for id in [first, second] {
        assert!(
            store
                .complete_scan(id, &scan, &ScanChanges::default())
                .await
                .unwrap()
        );
    }
    let topic = DurableTopic::ScanCompleted;
    let subscribers = [("prune-a", topic), ("prune-b", topic)];

    assert!(ack_through(store, "prune-a", topic, first, now).await);
    store.prune_plugin_events(now, &subscribers).await.unwrap();
    assert!(
        ack_through(store, "prune-late-1", topic, first, now).await,
        "a subscriber that hasn't acknowledged it keeps it"
    );
    assert!(ack_through(store, "prune-b", topic, first, now).await);
    store.prune_plugin_events(now, &subscribers).await.unwrap();
    assert!(!ack_through(store, "prune-late-2", topic, first, now).await);
    assert!(ack_through(store, "prune-late-3", topic, second, now).await);
    store.delete_library(library.id).await.unwrap();
}
