// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{WorkId, providers::TextSource};
use noflex_storage::{
    domain::{QueuedFill, WorkFill},
    error::{StorageError, StorageResult},
};
use time::OffsetDateTime;
use turso::{Connection, Value};

use crate::{
    convert::{blob_to_uuid, col_blob, col_int, col_text, col_text_opt, uuid_to_blob},
    error::map_turso,
};

const LIST: &str = "SELECT field, provider FROM work_fills WHERE work_id = ?1 ORDER BY field";

const DELETE: &str = "DELETE FROM work_fills WHERE work_id = ?1";

const INSERT: &str = "INSERT INTO work_fills (work_id, field, provider) VALUES (?1, ?2, ?3) \
    ON CONFLICT(work_id, field) DO UPDATE SET provider = excluded.provider";

// The clock may stand still or step back between two queuings of one work;
// the ticket must still change.
const QUEUE: &str = "INSERT INTO work_fill_queue (work_id, ticket) VALUES (?1, ?2) \
    ON CONFLICT(work_id) DO UPDATE SET ticket = CASE \
        WHEN excluded.ticket > work_fill_queue.ticket THEN excluded.ticket \
        ELSE work_fill_queue.ticket + 1 END";

const QUEUED: &str = "SELECT work_id, ticket FROM work_fill_queue \
    INDEXED BY work_fill_queue_order ORDER BY ticket LIMIT ?1";

const FINISH: &str = "DELETE FROM work_fill_queue WHERE work_id = ?1 AND ticket = ?2";

async fn require_work(conn: &Connection, id: &[u8]) -> StorageResult<()> {
    let mut rows = conn
        .query(
            "SELECT 1 FROM works WHERE id = ?1",
            [Value::Blob(id.to_vec())],
        )
        .await
        .map_err(map_turso)?;
    match rows.next().await.map_err(map_turso)? {
        Some(_) => Ok(()),
        None => Err(StorageError::NotFound),
    }
}

pub(crate) async fn list(conn: &Connection, work: WorkId) -> StorageResult<Vec<WorkFill>> {
    let mut rows = conn
        .query(LIST, [Value::Blob(uuid_to_blob(work.into_uuid()))])
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(WorkFill {
            field: col_text(&row.get_value(0).map_err(map_turso)?)?.to_string(),
            provider: col_text(&row.get_value(1).map_err(map_turso)?)?.to_string(),
        });
    }
    Ok(out)
}

pub(crate) async fn replace(
    conn: &Connection,
    work: WorkId,
    fills: &[WorkFill],
) -> StorageResult<()> {
    let id = uuid_to_blob(work.into_uuid());
    require_work(conn, &id).await?;
    conn.execute(DELETE, [Value::Blob(id.clone())])
        .await
        .map_err(map_turso)?;
    for fill in fills {
        conn.execute(
            INSERT,
            [
                Value::Blob(id.clone()),
                Value::Text(fill.field.clone()),
                Value::Text(fill.provider.clone()),
            ],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(())
}

pub(crate) async fn queue(conn: &Connection, work: WorkId) -> StorageResult<()> {
    let id = uuid_to_blob(work.into_uuid());
    require_work(conn, &id).await?;
    let now = i64::try_from(OffsetDateTime::now_utc().unix_timestamp_nanos()).unwrap_or(i64::MAX);
    conn.execute(QUEUE, [Value::Blob(id), Value::Integer(now)])
        .await
        .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn queued(conn: &Connection, limit: u32) -> StorageResult<Vec<QueuedFill>> {
    let mut rows = conn
        .query(QUEUED, [Value::Integer(i64::from(limit))])
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(QueuedFill {
            work: WorkId::from_uuid(blob_to_uuid(col_blob(
                &row.get_value(0).map_err(map_turso)?,
            )?)?),
            ticket: col_int(&row.get_value(1).map_err(map_turso)?)?,
        });
    }
    Ok(out)
}

pub(crate) async fn finish(conn: &Connection, fill: QueuedFill) -> StorageResult<bool> {
    let removed = conn
        .execute(
            FINISH,
            [
                Value::Blob(uuid_to_blob(fill.work.into_uuid())),
                Value::Integer(fill.ticket),
            ],
        )
        .await
        .map_err(map_turso)?;
    Ok(removed > 0)
}
/// Where `work`'s overview is quoted from, if it says.
pub(crate) async fn overview_source(
    conn: &Connection,
    work: WorkId,
) -> StorageResult<Option<TextSource>> {
    let mut rows = conn
        .query(
            "SELECT name, url, license, license_url FROM work_overview_sources WHERE work_id = ?1",
            [Value::Blob(uuid_to_blob(work.into_uuid()))],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    let text = |i| -> StorageResult<Option<String>> {
        col_text_opt(&row.get_value(i).map_err(map_turso)?)
    };
    Ok(Some(TextSource {
        name: text(0)?.unwrap_or_default(),
        url: text(1)?,
        license: text(2)?,
        license_url: text(3)?,
    }))
}

/// Records where `work`'s overview is from, or forgets it with `None`. A
/// missing work is [`StorageError::NotFound`].
pub(crate) async fn set_overview_source(
    conn: &Connection,
    work: WorkId,
    source: Option<&TextSource>,
) -> StorageResult<()> {
    let id = uuid_to_blob(work.into_uuid());
    let Some(source) = source else {
        conn.execute(
            "DELETE FROM work_overview_sources WHERE work_id = ?1",
            [Value::Blob(id)],
        )
        .await
        .map_err(map_turso)?;
        return Ok(());
    };
    require_work(conn, &id).await?;
    let text = |v: &Option<String>| v.clone().map(Value::Text).unwrap_or(Value::Null);
    conn.execute(
        "INSERT INTO work_overview_sources (work_id, name, url, license, license_url) \
         VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(work_id) DO UPDATE SET \
         name = excluded.name, url = excluded.url, license = excluded.license, \
         license_url = excluded.license_url",
        vec![
            Value::Blob(id),
            Value::Text(source.name.clone()),
            text(&source.url),
            text(&source.license),
            text(&source.license_url),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}
