// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::BTreeMap;

use noflex_core::LibraryId;
use noflex_storage::{error::StorageResult, photo_saver::PhotoHeldOriginal, photos::PhotoFidelity};
use turso::{Connection, Value};

use crate::{
    convert::{col_text, uuid_to_blob},
    error::map_turso,
    repo::photos::{checksum_blob, checksum_text, text_to_fidelity, time_opt},
};

pub(crate) async fn present(
    conn: &Connection,
    library: LibraryId,
    device_asset_ids: &[String],
) -> StorageResult<Vec<String>> {
    // Deduplicated up front so an id repeated across chunks is answered once.
    let mut asked = device_asset_ids.to_vec();
    asked.sort_unstable();
    asked.dedup();
    let mut present = Vec::new();
    // One bounded query per chunk keeps the parameter count small.
    for chunk in asked.chunks(200) {
        let placeholders = (2..chunk.len() + 2)
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let mut params = vec![Value::Blob(uuid_to_blob(library.into_uuid()))];
        params.extend(chunk.iter().map(|id| Value::Text(id.clone())));
        let mut rows = conn
            .query(
                &format!(
                    "SELECT DISTINCT device_asset_id FROM photo_assets WHERE library_id = ?1 \
                     AND device_asset_id IN ({placeholders})"
                ),
                params,
            )
            .await
            .map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            present.push(col_text(&row.get_value(0).map_err(map_turso)?)?.to_owned());
        }
    }
    Ok(present)
}

pub(crate) async fn originals_held(
    conn: &Connection,
    library: LibraryId,
    checksums: &[String],
) -> StorageResult<Vec<PhotoHeldOriginal>> {
    let mut held = BTreeMap::<String, PhotoHeldOriginal>::new();
    // One bounded query per chunk keeps the parameter count small.
    for chunk in checksums.chunks(200) {
        let placeholders = (2..chunk.len() + 2)
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let mut params = vec![Value::Blob(uuid_to_blob(library.into_uuid()))];
        for checksum in chunk {
            params.push(checksum_blob(checksum)?);
        }
        // A discarded original's file row goes with it, so an upload's row
        // is the exact bytes, kept now.
        let mut rows = conn
            .query(
                &format!(
                    "SELECT f.checksum, a.fidelity, a.original_discard_at FROM photo_files f \
                     JOIN photo_assets a ON a.work_id = f.work_id \
                     WHERE a.library_id = ?1 AND a.locked = 0 AND a.trashed_at IS NULL \
                         AND f.origin = 'upload' AND f.checksum IN ({placeholders})"
                ),
                params,
            )
            .await
            .map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            let next = PhotoHeldOriginal {
                checksum: checksum_text(&row.get_value(0).map_err(map_turso)?)?,
                fidelity: text_to_fidelity(col_text(&row.get_value(1).map_err(map_turso)?)?)?,
                original_discard_at: time_opt(&row.get_value(2).map_err(map_turso)?)?,
            };
            match held.get(&next.checksum) {
                Some(kept) if kept.fidelity == PhotoFidelity::Original => {}
                Some(kept)
                    if next.fidelity == PhotoFidelity::Optimized
                        && kept.original_discard_at >= next.original_discard_at => {}
                _ => {
                    held.insert(next.checksum.clone(), next);
                }
            }
        }
    }
    Ok(held.into_values().collect())
}
