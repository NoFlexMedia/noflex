// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::LibraryId;
use noflex_storage::error::StorageResult;
use turso::{Connection, Value};

use crate::{
    convert::{col_text, uuid_to_blob},
    error::map_turso,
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
