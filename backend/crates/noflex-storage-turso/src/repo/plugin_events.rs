// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{LibraryId, WorkKind};
use noflex_storage::{
    domain::{
        DurableTopic, MAX_DURABLE_SCAN_WORK_IDS, PLUGIN_EVENT_RETENTION, PluginEventDelivery,
        PluginEventDisposition, PluginEventId, PluginEventPayload, ScanChanges, ScanEvent,
        ScannedMediaFileChange,
    },
    error::StorageResult,
};
use time::{Duration, OffsetDateTime};
use turso::{Connection, Value};

use crate::{
    convert::{blob_to_uuid, col_blob, col_int, col_text, parse_json, to_json, uuid_to_blob},
    error::{backend, map_turso},
};

const CURSOR_RETENTION: Duration = Duration::days(30);

/// Resolve the live event's name and both Photos exclusions in one snapshot.
pub(crate) async fn library_name(
    conn: &Connection,
    library: LibraryId,
) -> StorageResult<Option<String>> {
    let mut rows = conn
        .query(
            "SELECT l.name FROM libraries l WHERE l.id = ?1 AND l.kind <> 'photos' \
             AND NOT EXISTS (SELECT 1 FROM photo_libraries p WHERE p.library_id = l.id)",
            vec![Value::Blob(uuid_to_blob(library.into_uuid()))],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    Ok(Some(
        col_text(&row.get_value(0).map_err(map_turso)?)?.into(),
    ))
}

/// Called in the serial scan transaction; checks the source at commit time,
/// rather than trusting an earlier snapshot of the library in the scanner.
pub(crate) async fn append_scan(
    conn: &Connection,
    id: PluginEventId,
    scan: &ScanEvent,
    finished: OffsetDateTime,
    changes: &ScanChanges,
) -> StorageResult<bool> {
    let bounded =
        |ids: &[noflex_core::WorkId]| ids[..ids.len().min(MAX_DURABLE_SCAN_WORK_IDS)].to_vec();
    let payload = PluginEventPayload::ScanCompleted {
        added: scan.added,
        updated: scan.updated,
        removed: scan.removed,
        works: ScanChanges {
            added: bounded(&changes.added),
            updated: bounded(&changes.updated),
            removed: bounded(&changes.removed),
        },
    };
    append(
        conn,
        id,
        DurableTopic::ScanCompleted,
        scan.library_id,
        finished,
        &payload,
    )
    .await
}

/// Append a file change captured in the same serial transaction as the mutation.
/// The boolean says whether a transient copy may also be published.
pub(crate) async fn append_media_change(
    conn: &Connection,
    id: PluginEventId,
    library: LibraryId,
    change: ScannedMediaFileChange,
) -> StorageResult<bool> {
    if change.kind == WorkKind::Photo {
        return Ok(false);
    }
    append(
        conn,
        id,
        DurableTopic::MediaFileChanged,
        library,
        OffsetDateTime::now_utc(),
        &PluginEventPayload::MediaFileChanged(change),
    )
    .await
}

async fn append(
    conn: &Connection,
    id: PluginEventId,
    topic: DurableTopic,
    library: LibraryId,
    occurred_at: OffsetDateTime,
    payload: &PluginEventPayload,
) -> StorageResult<bool> {
    let inserted = conn
        .execute(
            "INSERT INTO plugin_events (id, topic, library_id, occurred_at, payload) \
             SELECT ?1, ?2, l.id, ?4, ?5 FROM libraries l WHERE l.id = ?3 \
             AND l.kind <> 'photos' \
             AND NOT EXISTS (SELECT 1 FROM photo_libraries p WHERE p.library_id = l.id)",
            vec![
                Value::Blob(uuid_to_blob(id.0)),
                Value::Text(topic.as_str().into()),
                Value::Blob(uuid_to_blob(library.into_uuid())),
                Value::Integer(occurred_at.unix_timestamp()),
                Value::Text(to_json(payload)?),
            ],
        )
        .await
        .map_err(map_turso)?;
    Ok(inserted != 0)
}

/// Delete expired events, events every subscriber of their topic has
/// acknowledged, and idle cursors.
pub(crate) async fn prune(
    conn: &Connection,
    now: OffsetDateTime,
    subscribers: &[(&str, DurableTopic)],
) -> StorageResult<()> {
    conn.execute(
        "DELETE FROM plugin_events WHERE occurred_at <= ?1",
        [expires_before(now)],
    )
    .await
    .map_err(map_turso)?;
    for topic in DurableTopic::ALL {
        let mut floor = None::<i64>;
        for &(plugin, _) in subscribers.iter().filter(|(_, t)| *t == topic) {
            let mut rows = conn
                .query(
                    "SELECT acked FROM plugin_event_cursors WHERE plugin = ?1 AND topic = ?2",
                    subscriber(plugin, topic),
                )
                .await
                .map_err(map_turso)?;
            let acked = match rows.next().await.map_err(map_turso)? {
                Some(row) => col_int(&row.get_value(0).map_err(map_turso)?)?,
                None => 0,
            };
            floor = Some(floor.map_or(acked, |floor| floor.min(acked)));
        }
        // Without a subscriber, events wait out their retention so a later
        // grant can replay them.
        if let Some(floor) = floor.filter(|&floor| floor > 0) {
            conn.execute(
                "DELETE FROM plugin_events WHERE topic = ?1 AND sequence <= ?2",
                vec![Value::Text(topic.as_str().into()), Value::Integer(floor)],
            )
            .await
            .map_err(map_turso)?;
        }
    }
    conn.execute(
        "DELETE FROM plugin_event_cursors WHERE touched_at <= ?1",
        [(now - CURSOR_RETENTION).unix_timestamp()],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

fn expires_before(now: OffsetDateTime) -> i64 {
    (now - PLUGIN_EVENT_RETENTION).unix_timestamp()
}

fn subscriber(plugin: &str, topic: DurableTopic) -> [Value; 2] {
    [
        Value::Text(plugin.into()),
        Value::Text(topic.as_str().into()),
    ]
}

/// Read the first event after `plugin`'s cursor, unless a retry holds it.
/// The acknowledged sequence is bound as a parameter so the topic index
/// bounds the scan.
pub(crate) async fn claim(
    conn: &Connection,
    plugin: &str,
    topic: DurableTopic,
    now: OffsetDateTime,
) -> StorageResult<Option<PluginEventDelivery>> {
    let mut rows = conn
        .query(
            "SELECT acked, pending, failures, retry_at FROM plugin_event_cursors \
             WHERE plugin = ?1 AND topic = ?2",
            subscriber(plugin, topic),
        )
        .await
        .map_err(map_turso)?;
    let (acked, pending, failures, retry_at) = match rows.next().await.map_err(map_turso)? {
        Some(row) => {
            let int = |i| col_int(&row.get_value(i).map_err(map_turso)?);
            (int(0)?, int(1)?, int(2)?, int(3)?)
        }
        None => (0, 0, 0, 0),
    };
    let mut rows = conn
        .query(
            "SELECT e.sequence, e.id, e.library_id, e.occurred_at, e.payload \
             FROM plugin_events e INDEXED BY plugin_events_topic \
             WHERE e.topic = ?1 AND e.sequence > ?2 AND e.occurred_at > ?3 \
             AND EXISTS (SELECT 1 FROM libraries l WHERE l.id = e.library_id AND l.kind <> 'photos') \
             AND NOT EXISTS (SELECT 1 FROM photo_libraries p WHERE p.library_id = e.library_id) \
             ORDER BY e.sequence LIMIT 1",
            vec![
                Value::Text(topic.as_str().into()),
                Value::Integer(acked),
                Value::Integer(expires_before(now)),
            ],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    let int = |i| col_int(&row.get_value(i).map_err(map_turso)?);
    let sequence = int(0)?;
    let held = sequence == pending;
    if held && retry_at > now.unix_timestamp() {
        return Ok(None);
    }
    Ok(Some(PluginEventDelivery {
        id: PluginEventId(blob_to_uuid(col_blob(
            &row.get_value(1).map_err(map_turso)?,
        )?)?),
        library_id: LibraryId::from_uuid(blob_to_uuid(col_blob(
            &row.get_value(2).map_err(map_turso)?,
        )?)?),
        occurred_at: OffsetDateTime::from_unix_timestamp(int(3)?).map_err(backend)?,
        payload: parse_json(col_text(&row.get_value(4).map_err(map_turso)?)?)?,
        sequence,
        failures: if held {
            u32::try_from(failures).map_err(backend)?
        } else {
            0
        },
    }))
}

/// Move the cursor past `delivery` or hold it there, unless it has already
/// passed. A row touches nothing else, so this runs on the concurrent lane.
pub(crate) async fn settle(
    conn: &Connection,
    plugin: &str,
    topic: DurableTopic,
    delivery: &PluginEventDelivery,
    disposition: PluginEventDisposition,
    now: OffsetDateTime,
) -> StorageResult<bool> {
    let (acked, failures, retry_at) = match disposition {
        PluginEventDisposition::Advance => (Value::Integer(delivery.sequence), 0, 0),
        PluginEventDisposition::RetryAt(at) => (
            Value::Null,
            delivery.failures.saturating_add(1),
            at.unix_timestamp(),
        ),
        PluginEventDisposition::DeferUntil(at) => {
            (Value::Null, delivery.failures, at.unix_timestamp())
        }
    };
    let [plugin, topic] = subscriber(plugin, topic);
    let changed = conn
        .execute(
            "INSERT INTO plugin_event_cursors \
                (plugin, topic, acked, pending, failures, retry_at, touched_at) \
             VALUES (?1, ?2, coalesce(?3, 0), ?4, ?5, ?6, ?7) \
             ON CONFLICT (plugin, topic) DO UPDATE SET \
                acked = coalesce(?3, plugin_event_cursors.acked), pending = excluded.pending, \
                failures = excluded.failures, retry_at = excluded.retry_at, \
                touched_at = excluded.touched_at \
             WHERE plugin_event_cursors.acked < excluded.pending",
            vec![
                plugin,
                topic,
                acked,
                Value::Integer(delivery.sequence),
                Value::Integer(i64::from(failures)),
                Value::Integer(retry_at),
                Value::Integer(now.unix_timestamp()),
            ],
        )
        .await
        .map_err(map_turso)?;
    Ok(changed != 0)
}

#[cfg(test)]
mod tests {
    use noflex_core::{MediaFileId, WorkId, events::EventChange};
    use noflex_storage::{Storage, domain::Library};

    use super::*;
    use crate::{TursoStore, transaction};

    #[tokio::test]
    async fn unread_events_outlive_a_busy_topic() {
        let store = TursoStore::open_temp().await.unwrap();
        store.migrate().await.unwrap();
        let library = Library::default();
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
        let scan_id = PluginEventId::default();
        store
            .complete_scan(scan_id, &scan, &ScanChanges::default())
            .await
            .unwrap();

        let tx = transaction::begin(&store.writers, &store.gates, transaction::Lane::Serial)
            .await
            .unwrap();
        let file = ScannedMediaFileChange {
            media_file: MediaFileId::new(),
            work: WorkId::new(),
            kind: WorkKind::Movie,
            change: EventChange::Added,
        };
        let first = PluginEventId::default();
        assert!(
            append_media_change(tx.connection(), first, library.id, file)
                .await
                .unwrap()
        );
        for _ in 0..2048 {
            assert!(
                append_media_change(tx.connection(), PluginEventId::default(), library.id, file)
                    .await
                    .unwrap()
            );
        }
        tx.finish(Ok(())).await.unwrap();
        store.prune_plugin_events(now, &[]).await.unwrap();

        let subscriber = "all-events";
        let completion = store
            .claim_plugin_event(subscriber, DurableTopic::ScanCompleted, now)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(completion.id, scan_id);
        let file = store
            .claim_plugin_event(subscriber, DurableTopic::MediaFileChanged, now)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(file.id, first);
    }
}
