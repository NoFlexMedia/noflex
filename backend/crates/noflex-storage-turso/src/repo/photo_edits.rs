// SPDX-License-Identifier: AGPL-3.0-only

//! Photo edits, and the reads memories are picked from.

use noflex_core::{LibraryId, MediaFileId, WorkId};
use noflex_storage::{
    error::{StorageError, StorageResult},
    photo_edits::{EditRender, PhotoEdit, PhotoEditRecipe, PhotoEditState, PhotoRendition},
    photos::PhotoAsset,
};
use time::OffsetDateTime;
use turso::{Connection, Row, Value};

use super::{photo_sharing::NOT_BURST_FRAME, photos::assets_where};
use crate::{
    convert::{
        blob_to_uuid, col_blob, col_blob_opt, col_int, col_int_opt, col_text, dt_to_text,
        text_to_dt, uuid_to_blob,
    },
    error::map_turso,
};

/// The edition an edit's picture is kept as.
const EDITED: &str = "Edited";

const COLUMNS: &str =
    "work_id, recipe_json, revision, saved_at, state, rendition_id, width, height, thumbhash";

fn id(uuid: uuid::Uuid) -> Value {
    Value::Blob(uuid_to_blob(uuid))
}

fn state_to_text(state: PhotoEditState) -> &'static str {
    match state {
        PhotoEditState::Pending => "pending",
        PhotoEditState::Ready => "ready",
        PhotoEditState::Failed => "failed",
    }
}

fn text_to_state(text: &str) -> StorageResult<PhotoEditState> {
    match text {
        "pending" => Ok(PhotoEditState::Pending),
        "ready" => Ok(PhotoEditState::Ready),
        "failed" => Ok(PhotoEditState::Failed),
        other => Err(StorageError::Backend(
            format!("unknown photo edit state: {other}").into(),
        )),
    }
}

fn edit_from_row(row: &Row) -> StorageResult<PhotoEdit> {
    let get = |index| row.get_value(index).map_err(map_turso);
    let dimension = |value: Value| -> StorageResult<u32> {
        Ok(col_int_opt(&value)?
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or_default())
    };
    let rendition = match col_blob_opt(&get(5)?)? {
        Some(media) => Some(PhotoRendition {
            media_file_id: MediaFileId::from_uuid(blob_to_uuid(&media)?),
            width: dimension(get(6)?)?,
            height: dimension(get(7)?)?,
            thumbhash: col_blob_opt(&get(8)?)?.unwrap_or_default(),
        }),
        None => None,
    };
    Ok(PhotoEdit {
        work_id: WorkId::from_uuid(blob_to_uuid(col_blob(&get(0)?)?)?),
        recipe: serde_json::from_str(col_text(&get(1)?)?)
            .map_err(|e| StorageError::Backend(e.into()))?,
        revision: col_int(&get(2)?)?,
        saved_at: text_to_dt(col_text(&get(3)?)?)?,
        state: text_to_state(col_text(&get(4)?)?)?,
        rendition,
    })
}

async fn edits_where(
    conn: &Connection,
    clause: &str,
    params: Vec<Value>,
) -> StorageResult<Vec<PhotoEdit>> {
    let mut rows = conn
        .query(
            &format!("SELECT {COLUMNS} FROM photo_edits WHERE {clause}"),
            params,
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(edit_from_row(&row)?);
    }
    Ok(out)
}

pub(crate) async fn get(conn: &Connection, work: WorkId) -> StorageResult<Option<PhotoEdit>> {
    Ok(
        edits_where(conn, "work_id = ?1", vec![id(work.into_uuid())])
            .await?
            .pop(),
    )
}

/// Fill in each asset's edit, in one read.
pub(crate) async fn attach(conn: &Connection, assets: &mut [PhotoAsset]) -> StorageResult<()> {
    for chunk in assets.chunks_mut(200) {
        let placeholders = (1..=chunk.len())
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let params = chunk.iter().map(|a| id(a.work_id.into_uuid())).collect();
        let edits = edits_where(conn, &format!("work_id IN ({placeholders})"), params).await?;
        for edit in edits {
            if let Some(asset) = chunk.iter_mut().find(|a| a.work_id == edit.work_id) {
                asset.edit = Some(edit);
            }
        }
    }
    Ok(())
}

pub(crate) async fn save(
    conn: &Connection,
    work: WorkId,
    recipe: &PhotoEditRecipe,
    at: OffsetDateTime,
) -> StorageResult<PhotoEdit> {
    conn.execute(
        "UPDATE photo_assets SET edit_revision = edit_revision + 1 WHERE work_id = ?1",
        vec![id(work.into_uuid())],
    )
    .await
    .map_err(map_turso)?;
    let mut rows = conn
        .query(
            "SELECT media, edit_revision FROM photo_assets WHERE work_id = ?1",
            vec![id(work.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let (media, revision) = match rows.next().await.map_err(map_turso)? {
        Some(row) => (
            col_text(&row.get_value(0).map_err(map_turso)?)?.to_string(),
            col_int(&row.get_value(1).map_err(map_turso)?)?,
        ),
        None => return Err(StorageError::NotFound),
    };
    drop(rows);
    let state = if media == "video" {
        PhotoEditState::Ready
    } else {
        PhotoEditState::Pending
    };
    let json = serde_json::to_string(recipe).map_err(|e| StorageError::Backend(e.into()))?;
    conn.execute(
        "INSERT INTO photo_edits (work_id, recipe_json, revision, saved_at, state) \
         VALUES (?1, ?2, ?3, ?4, ?5) \
         ON CONFLICT(work_id) DO UPDATE SET recipe_json = excluded.recipe_json, \
             revision = excluded.revision, saved_at = excluded.saved_at, \
             state = excluded.state",
        vec![
            id(work.into_uuid()),
            Value::Text(json),
            Value::Integer(revision),
            Value::Text(dt_to_text(at)?),
            Value::Text(state_to_text(state).to_string()),
        ],
    )
    .await
    .map_err(map_turso)?;
    get(conn, work).await?.ok_or(StorageError::NotFound)
}

/// Must run in a serial transaction: it deletes the edition the routes read.
pub(crate) async fn revert(conn: &Connection, work: WorkId) -> StorageResult<Option<PhotoEdit>> {
    let Some(edit) = get(conn, work).await? else {
        return Ok(None);
    };
    let work_value = id(work.into_uuid());
    conn.execute(
        "DELETE FROM photo_edits WHERE work_id = ?1",
        vec![work_value.clone()],
    )
    .await
    .map_err(map_turso)?;
    delete_edition(conn, &work_value).await?;
    Ok(Some(edit))
}

/// The kinds of picture made from the Edited edition, as stored.
const EDITED_KINDS: &str = "('edited-thumb', 'edited-preview')";

/// The Edited edition goes with its file and that file's pictures, whose
/// sealed files are queued for removal in the same transaction.
async fn delete_edition(conn: &Connection, work: &Value) -> StorageResult<()> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT m.path FROM editions e JOIN media_files m ON m.edition_id = e.id \
                     WHERE e.work_id = ?1 AND e.name = ?2 \
                 UNION SELECT path FROM photo_derivatives \
                     WHERE work_id = ?1 AND kind IN {EDITED_KINDS}"
            ),
            vec![work.clone(), Value::Text(EDITED.into())],
        )
        .await
        .map_err(map_turso)?;
    let mut paths = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        paths.push(col_text(&row.get_value(0).map_err(map_turso)?)?.to_string());
    }
    drop(rows);
    super::photo_locked::queue_file_removals(conn, &paths).await?;
    conn.execute(
        &format!("DELETE FROM photo_derivatives WHERE work_id = ?1 AND kind IN {EDITED_KINDS}"),
        vec![work.clone()],
    )
    .await
    .map_err(map_turso)?;
    conn.execute(
        "DELETE FROM media_files WHERE edition_id IN \
             (SELECT id FROM editions WHERE work_id = ?1 AND name = ?2)",
        vec![work.clone(), Value::Text(EDITED.into())],
    )
    .await
    .map_err(map_turso)?;
    conn.execute(
        "DELETE FROM editions WHERE work_id = ?1 AND name = ?2",
        vec![work.clone(), Value::Text(EDITED.into())],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn to_render(
    conn: &Connection,
    limit: u32,
    locked_in: Option<LibraryId>,
) -> StorageResult<Vec<PhotoEdit>> {
    let (which, mut params) = match locked_in {
        None => ("pa.locked = 0", Vec::new()),
        Some(library) => (
            "pa.locked = 1 AND pa.library_id = ?2",
            vec![id(library.into_uuid())],
        ),
    };
    params.insert(0, Value::Integer(i64::from(limit.max(1))));
    let mut rows = conn
        .query(
            &format!(
                "SELECT pe.work_id FROM photo_edits pe \
                 JOIN photo_assets pa ON pa.work_id = pe.work_id \
                 WHERE pe.state = 'pending' AND pa.media = 'still' AND {which} \
                 ORDER BY pe.saved_at LIMIT ?1"
            ),
            params,
        )
        .await
        .map_err(map_turso)?;
    let mut works = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        works.push(WorkId::from_uuid(blob_to_uuid(col_blob(
            &row.get_value(0).map_err(map_turso)?,
        )?)?));
    }
    drop(rows);
    let mut out = Vec::with_capacity(works.len());
    for work in works {
        out.extend(get(conn, work).await?);
    }
    Ok(out)
}

/// Must run in a serial transaction: it checks the edit is still the one
/// rendered before replacing the edition.
pub(crate) async fn record_render(
    conn: &Connection,
    work: WorkId,
    revision: i64,
    locked: bool,
    render: &EditRender,
) -> StorageResult<bool> {
    match get(conn, work).await? {
        Some(edit) if edit.revision == revision => {}
        _ => return Ok(false),
    }
    // Moved into or out of the Locked Folder meanwhile: what was made is
    // sealed under the key it left.
    match super::photos::get_asset(conn, work).await? {
        Some(asset) if asset.locked == locked => {}
        _ => return Ok(false),
    }
    let work_value = id(work.into_uuid());
    match render {
        EditRender::Unreadable => {
            conn.execute(
                "UPDATE photo_edits SET state = 'failed' WHERE work_id = ?1",
                vec![work_value],
            )
            .await
            .map_err(map_turso)?;
        }
        EditRender::Made {
            edition,
            media_file,
            derivatives,
            width,
            height,
            thumbhash,
        } => {
            if edition.work_id != work
                || edition.name != EDITED
                || media_file.edition_id != edition.id
            {
                return Err(StorageError::InvalidInput(
                    "an edit's picture is its work's Edited edition".into(),
                ));
            }
            delete_edition(conn, &work_value).await?;
            crate::repo::editions::upsert(conn, edition).await?;
            crate::repo::media_files::upsert(conn, media_file).await?;
            for derivative in derivatives {
                if derivative.work_id != work || derivative.kind.edited() != derivative.kind {
                    return Err(StorageError::InvalidInput(
                        "an edit's pictures are its work's edited kinds".into(),
                    ));
                }
                super::photos::upsert_derivative(conn, derivative).await?;
            }
            conn.execute(
                "UPDATE photo_edits SET state = 'ready', rendition_id = ?2, width = ?3, \
                     height = ?4, thumbhash = ?5 WHERE work_id = ?1",
                vec![
                    work_value,
                    id(media_file.id.into_uuid()),
                    Value::Integer(i64::from(*width)),
                    Value::Integer(i64::from(*height)),
                    Value::Blob(thumbhash.clone()),
                ],
            )
            .await
            .map_err(map_turso)?;
        }
    }
    Ok(true)
}

pub(crate) async fn timeline_between(
    conn: &Connection,
    library: LibraryId,
    ranges: &[(OffsetDateTime, OffsetDateTime)],
) -> StorageResult<Vec<PhotoAsset>> {
    let mut out = Vec::new();
    // A bounded query per handful of ranges keeps the parameter count small.
    for chunk in ranges.chunks(50) {
        let mut params = vec![id(library.into_uuid())];
        let mut spans = Vec::with_capacity(chunk.len());
        for (start, end) in chunk {
            let n = params.len();
            spans.push(format!(
                "(taken_at >= ?{} AND taken_at < ?{})",
                n + 1,
                n + 2
            ));
            params.push(Value::Text(dt_to_text(*start)?));
            params.push(Value::Text(dt_to_text(*end)?));
        }
        out.extend(
            assets_where(
                conn,
                &format!(
                    "library_id = ?1 AND archived = 0 AND trashed_at IS NULL AND locked = 0 \
                     AND {NOT_BURST_FRAME} AND ({})",
                    spans.join(" OR ")
                ),
                params,
            )
            .await?,
        );
    }
    out.sort_by(|a, b| {
        a.taken_at
            .cmp(&b.taken_at)
            .then(a.work_id.into_uuid().cmp(&b.work_id.into_uuid()))
    });
    out.dedup_by_key(|a| a.work_id);
    Ok(out)
}

pub(crate) async fn dismiss_memory(
    conn: &Connection,
    library: LibraryId,
    key: &str,
    at: OffsetDateTime,
    forget_before: OffsetDateTime,
) -> StorageResult<()> {
    let library = id(library.into_uuid());
    conn.execute(
        "DELETE FROM photo_memory_dismissals WHERE library_id = ?1 AND dismissed_at < ?2",
        vec![library.clone(), Value::Text(dt_to_text(forget_before)?)],
    )
    .await
    .map_err(map_turso)?;
    conn.execute(
        "INSERT INTO photo_memory_dismissals (library_id, memory_key, dismissed_at) \
         VALUES (?1, ?2, ?3) ON CONFLICT(library_id, memory_key) DO NOTHING",
        vec![
            library,
            Value::Text(key.to_string()),
            Value::Text(dt_to_text(at)?),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn dismissed_memories(
    conn: &Connection,
    library: LibraryId,
) -> StorageResult<Vec<String>> {
    let mut rows = conn
        .query(
            "SELECT memory_key FROM photo_memory_dismissals WHERE library_id = ?1",
            vec![id(library.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(col_text(&row.get_value(0).map_err(map_turso)?)?.to_string());
    }
    Ok(out)
}
