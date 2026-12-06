// SPDX-License-Identifier: AGPL-3.0-only

//! What a photo library's videos were probed as, kept as a library file's
//! probe is, in `media_files.probe_json`.

use noflex_core::MediaFileId;
use noflex_storage::error::{StorageError, StorageResult};
use turso::{Connection, Value};

use super::photos::id;
use crate::error::map_turso;

/// Only a photo's file is written: a library's files are probed by the
/// scanner, which owns their `probe_json`.
pub(crate) async fn record_probe(
    conn: &Connection,
    file: MediaFileId,
    probe: &serde_json::Value,
) -> StorageResult<()> {
    let json =
        serde_json::to_string(probe).map_err(|e| StorageError::InvalidInput(e.to_string()))?;
    conn.execute(
        "UPDATE media_files SET probe_json = ?2 WHERE id = ?1 \
         AND EXISTS (SELECT 1 FROM photo_files f WHERE f.media_file_id = ?1)",
        vec![id(file.into_uuid()), Value::Text(json)],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}
