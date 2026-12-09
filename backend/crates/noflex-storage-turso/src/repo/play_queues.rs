// SPDX-License-Identifier: AGPL-3.0-only
//
// `play_queues` and `play_queue_items`: listeners' queues, written whole and
// guarded by their version.

use noflex_core::{PlayQueueId, UserId, WorkId};
use noflex_storage::{
    error::StorageResult,
    play_queue::{GuestDj, KEPT_QUEUES, PlayQueue, QueueItem, QueueItems, QueueOrigin, RepeatMode},
};
use turso::{Connection, Value};

use crate::{
    convert::{
        blob_to_uuid, col_blob, col_int, col_int_opt, col_text, col_text_opt, dt_to_text,
        text_to_dt, uuid_to_blob,
    },
    error::{backend_msg, map_turso},
};

const COLUMNS: &str = "q.id, q.owner_id, q.source_json, q.title, q.shuffle, q.repeat_mode, \
    q.current_item, q.position_ms, q.version, q.next_item_id, q.created_at, q.updated_at, \
    (SELECT count(*) FROM play_queue_items i WHERE i.queue_id = q.id), q.autoplay, q.dj";

fn blob(id: PlayQueueId) -> Value {
    Value::Blob(uuid_to_blob(id.into_uuid()))
}

fn user(id: UserId) -> Value {
    Value::Blob(uuid_to_blob(id.into_uuid()))
}

fn u32_of(value: i64) -> u32 {
    u32::try_from(value.max(0)).unwrap_or(u32::MAX)
}

fn row_to_queue(row: &turso::Row) -> StorageResult<PlayQueue> {
    let get = |i| row.get_value(i).map_err(map_turso);
    let source = get(2)?;
    let source = col_text(&source)?;
    Ok(PlayQueue {
        id: PlayQueueId::from_uuid(blob_to_uuid(col_blob(&get(0)?)?)?),
        owner: UserId::from_uuid(blob_to_uuid(col_blob(&get(1)?)?)?),
        source: serde_json::from_str(source).unwrap_or(serde_json::Value::Null),
        title: col_text(&get(3)?)?.to_string(),
        shuffle: col_int(&get(4)?)? != 0,
        repeat: RepeatMode::parse(col_text(&get(5)?)?),
        current: col_int_opt(&get(6)?)?.map(u32_of),
        position_ms: col_int(&get(7)?)?,
        version: col_int(&get(8)?)?,
        next_item_id: u32_of(col_int(&get(9)?)?),
        created_at: text_to_dt(col_text(&get(10)?)?)?,
        updated_at: text_to_dt(col_text(&get(11)?)?)?,
        length: u32_of(col_int(&get(12)?)?),
        autoplay: col_int(&get(13)?)? != 0,
        dj: col_text_opt(&get(14)?)?.and_then(|d| GuestDj::parse(&d)),
    })
}

pub(crate) async fn get(
    conn: &Connection,
    id: PlayQueueId,
    owner: UserId,
) -> StorageResult<Option<PlayQueue>> {
    let sql = format!("SELECT {COLUMNS} FROM play_queues q WHERE q.id = ?1 AND q.owner_id = ?2");
    let mut rows = conn
        .query(&sql, vec![blob(id), user(owner)])
        .await
        .map_err(map_turso)?;
    match rows.next().await.map_err(map_turso)? {
        Some(row) => Ok(Some(row_to_queue(&row)?)),
        None => Ok(None),
    }
}

pub(crate) async fn items(
    conn: &Connection,
    id: PlayQueueId,
    offset: u32,
    limit: u32,
) -> StorageResult<Vec<QueueItem>> {
    let mut rows = conn
        .query(
            "SELECT item_id, track_id, origin, original FROM play_queue_items \
             WHERE queue_id = ?1 ORDER BY position LIMIT ?2 OFFSET ?3",
            vec![
                blob(id),
                Value::Integer(limit.into()),
                Value::Integer(offset.into()),
            ],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let get = |i| row.get_value(i).map_err(map_turso);
        out.push(QueueItem {
            id: u32_of(col_int(&get(0)?)?),
            track: WorkId::from_uuid(blob_to_uuid(col_blob(&get(1)?)?)?),
            origin: QueueOrigin::parse(col_text(&get(2)?)?),
            original: u32_of(col_int(&get(3)?)?),
        });
    }
    Ok(out)
}

pub(crate) async fn save(
    conn: &Connection,
    queue: &PlayQueue,
    items: Option<&QueueItems>,
    expected: Option<i64>,
) -> StorageResult<Option<PlayQueue>> {
    let id = blob(queue.id);
    let now = dt_to_text(time::OffsetDateTime::now_utc())?;
    let current = items.map_or(queue.current, |i| i.current);
    let next_item_id = items.map_or(queue.next_item_id, |i| i.next_item_id);
    let fields = vec![
        id.clone(),
        user(queue.owner),
        Value::Text(queue.source.to_string()),
        Value::Text(queue.title.clone()),
        Value::Integer(queue.shuffle.into()),
        Value::Text(queue.repeat.as_str().to_string()),
        current.map_or(Value::Null, |c| Value::Integer(c.into())),
        Value::Integer(queue.position_ms),
        Value::Integer(next_item_id.into()),
        Value::Text(now.clone()),
        Value::Integer(queue.autoplay.into()),
        queue
            .dj
            .map_or(Value::Null, |d| Value::Text(d.as_str().to_string())),
    ];
    match expected {
        None => {
            let mut params = fields;
            params.push(Value::Text(now));
            conn.execute(
                "INSERT INTO play_queues (id, owner_id, source_json, title, shuffle, \
                 repeat_mode, current_item, position_ms, next_item_id, updated_at, autoplay, dj, \
                 created_at, version) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,1)",
                params,
            )
            .await
            .map_err(map_turso)?;
        }
        Some(version) => {
            let mut params = fields;
            params.push(Value::Integer(version));
            let updated = conn
                .execute(
                    "UPDATE play_queues SET source_json = ?3, title = ?4, shuffle = ?5, \
                     repeat_mode = ?6, current_item = ?7, position_ms = ?8, next_item_id = ?9, \
                     updated_at = ?10, autoplay = ?11, dj = ?12, version = version + 1 \
                     WHERE id = ?1 AND owner_id = ?2 AND version = ?13",
                    params,
                )
                .await
                .map_err(map_turso)?;
            if updated == 0 {
                return Ok(None);
            }
        }
    }
    if let Some(items) = items {
        conn.execute(
            "DELETE FROM play_queue_items WHERE queue_id = ?1",
            vec![id.clone()],
        )
        .await
        .map_err(map_turso)?;
        for (position, item) in items.items.iter().enumerate() {
            conn.execute(
                "INSERT INTO play_queue_items \
                 (queue_id, position, item_id, track_id, origin, original) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                vec![
                    id.clone(),
                    Value::Integer(i64::try_from(position).unwrap_or(i64::MAX)),
                    Value::Integer(item.id.into()),
                    Value::Blob(uuid_to_blob(item.track.into_uuid())),
                    Value::Text(item.origin.as_str().to_string()),
                    Value::Integer(item.original.into()),
                ],
            )
            .await
            .map_err(map_turso)?;
        }
    }
    // Only the newest few are kept; a listener's queues don't pile up.
    conn.execute(
        "DELETE FROM play_queues WHERE owner_id = ?1 AND id NOT IN \
         (SELECT id FROM play_queues WHERE owner_id = ?1 \
          ORDER BY updated_at DESC, id DESC LIMIT ?2)",
        vec![user(queue.owner), Value::Integer(KEPT_QUEUES.into())],
    )
    .await
    .map_err(map_turso)?;
    get(conn, queue.id, queue.owner).await
}

pub(crate) async fn set_position(
    conn: &Connection,
    id: PlayQueueId,
    owner: UserId,
    item: u32,
    position_ms: i64,
) -> StorageResult<Option<PlayQueue>> {
    let updated = conn
        .execute(
            "UPDATE play_queues SET \
             version = version + (CASE WHEN current_item IS ?3 THEN 0 ELSE 1 END), \
             current_item = ?3, position_ms = ?4, updated_at = ?5 \
             WHERE id = ?1 AND owner_id = ?2 AND EXISTS \
             (SELECT 1 FROM play_queue_items WHERE queue_id = ?1 AND item_id = ?3)",
            vec![
                blob(id),
                user(owner),
                Value::Integer(item.into()),
                Value::Integer(position_ms.max(0)),
                Value::Text(dt_to_text(time::OffsetDateTime::now_utc())?),
            ],
        )
        .await
        .map_err(map_turso)?;
    if updated == 0 {
        return Ok(None);
    }
    get(conn, id, owner).await
}

pub(crate) async fn list(
    conn: &Connection,
    owner: UserId,
    limit: u32,
) -> StorageResult<Vec<PlayQueue>> {
    let sql = format!(
        "SELECT {COLUMNS} FROM play_queues q WHERE q.owner_id = ?1 \
         ORDER BY q.updated_at DESC, q.id DESC LIMIT ?2"
    );
    let mut rows = conn
        .query(&sql, vec![user(owner), Value::Integer(limit.into())])
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(row_to_queue(&row)?);
    }
    Ok(out)
}

pub(crate) async fn delete(
    conn: &Connection,
    id: PlayQueueId,
    owner: UserId,
) -> StorageResult<Option<PlayQueue>> {
    let Some(queue) = get(conn, id, owner).await? else {
        return Ok(None);
    };
    let deleted = conn
        .execute(
            "DELETE FROM play_queues WHERE id = ?1 AND owner_id = ?2",
            vec![blob(id), user(owner)],
        )
        .await
        .map_err(map_turso)?;
    if deleted == 0 {
        return Err(backend_msg("play queue vanished mid-delete"));
    }
    Ok(Some(queue))
}
