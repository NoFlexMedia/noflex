// SPDX-License-Identifier: AGPL-3.0-only

use noflex_storage::{
    domain::{PluginEventId, ScanChanges, ScanEvent},
    error::{StorageError, StorageResult},
};
use turso::{Connection, Value};

use crate::{
    convert::{dt_to_text, uuid_to_blob},
    error::map_turso,
};

const INSERT: &str = "INSERT INTO scan_events (\
    library_id, started_at, finished_at, added, updated, removed, errored, completion_id\
) VALUES (?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(completion_id) DO NOTHING";

/// Record completion and publish the outbox payload in one serial transaction.
pub(crate) async fn complete(
    conn: &Connection,
    id: PluginEventId,
    event: &ScanEvent,
    works: &ScanChanges,
) -> StorageResult<bool> {
    let finished = event
        .finished_at
        .ok_or_else(|| StorageError::InvalidInput("scan has not finished".into()))?;
    let params: Vec<Value> = vec![
        Value::Blob(uuid_to_blob(event.library_id.into_uuid())),
        Value::Text(dt_to_text(event.started_at)?),
        Value::Text(dt_to_text(finished)?),
        Value::Integer(i64::from(event.added)),
        Value::Integer(i64::from(event.updated)),
        Value::Integer(i64::from(event.removed)),
        Value::Integer(i64::from(event.errored)),
        Value::Blob(uuid_to_blob(id.0)),
    ];
    if conn.execute(INSERT, params).await.map_err(map_turso)? == 0 {
        return Ok(false);
    }
    super::plugin_events::append_scan(conn, id, event, finished, works).await
}
