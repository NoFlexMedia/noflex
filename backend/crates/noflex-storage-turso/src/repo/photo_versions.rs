// SPDX-License-Identifier: AGPL-3.0-only

//! Where photos' files and pictures are stored, read in batches for the
//! versions an owner's photo URLs carry.

use noflex_core::WorkId;
use noflex_storage::error::StorageResult;
use turso::Connection;

use super::photos::id;
use crate::{
    convert::{blob_to_uuid, col_blob, col_text},
    error::map_turso,
};

pub(crate) async fn stored_paths(
    conn: &Connection,
    works: &[WorkId],
) -> StorageResult<Vec<(WorkId, String)>> {
    let mut out = Vec::new();
    // One bounded query per chunk keeps the parameter count small.
    for chunk in works.chunks(200) {
        let placeholders = (1..=chunk.len())
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let mut rows = conn
            .query(
                &format!(
                    "SELECT work_id, path FROM photo_derivatives WHERE work_id IN ({placeholders}) \
                     UNION ALL SELECT f.work_id, m.path FROM photo_files f \
                         JOIN media_files m ON m.id = f.media_file_id \
                         WHERE f.work_id IN ({placeholders})"
                ),
                chunk
                    .iter()
                    .map(|work| id(work.into_uuid()))
                    .collect::<Vec<_>>(),
            )
            .await
            .map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            let work = WorkId::from_uuid(blob_to_uuid(col_blob(
                &row.get_value(0).map_err(map_turso)?,
            )?)?);
            let path = col_text(&row.get_value(1).map_err(map_turso)?)?.to_string();
            out.push((work, path));
        }
    }
    Ok(out)
}
