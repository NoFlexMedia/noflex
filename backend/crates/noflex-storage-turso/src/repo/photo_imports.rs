// SPDX-License-Identifier: AGPL-3.0-only

//! Imports into Photos libraries, and the server folders attached to them.

use noflex_core::{LibraryId, PhotoFolderId, PhotoImportId, WorkId};
use noflex_storage::{
    error::{StorageError, StorageResult},
    photo_imports::{
        AttachedPhotoFolder, ImportedPhotoDetails, PhotoImport, PhotoImportArchive,
        PhotoImportSource, PhotoImportState,
    },
};
use time::OffsetDateTime;
use turso::{Connection, Row, Value};

use super::photos::{id, opt_time, time_opt};
use crate::{
    convert::{
        blob_to_uuid, col_blob, col_blob_opt, col_int, col_int_opt, col_text, col_text_opt,
        dt_to_text, text_to_dt,
    },
    error::map_turso,
};

fn source_to_text(source: PhotoImportSource) -> &'static str {
    match source {
        PhotoImportSource::Takeout => "takeout",
        PhotoImportSource::Folder => "folder",
    }
}

fn text_to_source(text: &str) -> StorageResult<PhotoImportSource> {
    match text {
        "takeout" => Ok(PhotoImportSource::Takeout),
        "folder" => Ok(PhotoImportSource::Folder),
        other => Err(StorageError::Backend(
            format!("unknown import source: {other}").into(),
        )),
    }
}

fn state_to_text(state: PhotoImportState) -> &'static str {
    match state {
        PhotoImportState::Receiving => "receiving",
        PhotoImportState::Queued => "queued",
        PhotoImportState::Running => "running",
        PhotoImportState::Done => "done",
        PhotoImportState::Failed => "failed",
        PhotoImportState::Cancelled => "cancelled",
    }
}

fn text_to_state(text: &str) -> StorageResult<PhotoImportState> {
    Ok(match text {
        "receiving" => PhotoImportState::Receiving,
        "queued" => PhotoImportState::Queued,
        "running" => PhotoImportState::Running,
        "done" => PhotoImportState::Done,
        "failed" => PhotoImportState::Failed,
        "cancelled" => PhotoImportState::Cancelled,
        other => {
            return Err(StorageError::Backend(
                format!("unknown import state: {other}").into(),
            ));
        }
    })
}

const IMPORT_COLUMNS: &str = "id, library_id, source, folder_id, state, total, imported, skipped, \
     failed, error, created_at, finished_at";

fn count(value: u32) -> Value {
    Value::Integer(i64::from(value))
}

fn to_count(value: &Value) -> StorageResult<u32> {
    Ok(u32::try_from(col_int(value)?).unwrap_or_default())
}

fn import_from_row(row: &Row) -> StorageResult<PhotoImport> {
    let get = |index| row.get_value(index).map_err(map_turso);
    Ok(PhotoImport {
        id: PhotoImportId::from_uuid(blob_to_uuid(col_blob(&get(0)?)?)?),
        library_id: LibraryId::from_uuid(blob_to_uuid(col_blob(&get(1)?)?)?),
        source: text_to_source(col_text(&get(2)?)?)?,
        folder_id: col_blob_opt(&get(3)?)?
            .map(|blob| blob_to_uuid(&blob).map(PhotoFolderId::from_uuid))
            .transpose()?,
        state: text_to_state(col_text(&get(4)?)?)?,
        total: col_int_opt(&get(5)?)?.map(|v| u32::try_from(v).unwrap_or_default()),
        imported: to_count(&get(6)?)?,
        skipped: to_count(&get(7)?)?,
        failed: to_count(&get(8)?)?,
        error: col_text_opt(&get(9)?)?,
        created_at: text_to_dt(col_text(&get(10)?)?)?,
        finished_at: time_opt(&get(11)?)?,
    })
}

async fn imports_where(
    conn: &Connection,
    clause: &str,
    params: Vec<Value>,
) -> StorageResult<Vec<PhotoImport>> {
    let mut rows = conn
        .query(
            &format!("SELECT {IMPORT_COLUMNS} FROM photo_imports WHERE {clause}"),
            params,
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(import_from_row(&row)?);
    }
    Ok(out)
}

pub(crate) async fn create_import(
    conn: &Connection,
    import: &PhotoImport,
    archives: &[PhotoImportArchive],
    quota_bytes: Option<u64>,
) -> StorageResult<()> {
    if archives
        .iter()
        .any(|archive| archive.import_id != import.id)
    {
        return Err(StorageError::InvalidInput(
            "an import's archives must name it".into(),
        ));
    }
    if import.state == PhotoImportState::Receiving {
        let waiting = imports_where(
            conn,
            "library_id = ?1 AND state = 'receiving' LIMIT 1",
            vec![id(import.library_id.into_uuid())],
        )
        .await?;
        if !waiting.is_empty() {
            return Err(StorageError::Conflict(
                "another import is still waiting for its archives".into(),
            ));
        }
        let declared = archives
            .iter()
            .fold(0u64, |sum, archive| sum.saturating_add(archive.size_bytes));
        let used = super::photos::usage(conn, import.library_id).await?.total();
        if let Some(quota) = quota_bytes
            && used.saturating_add(declared) > quota
        {
            return Err(StorageError::InvalidInput(format!(
                "these archives would take your library past its {quota}-byte quota"
            )));
        }
    }
    conn.execute(
        &format!(
            "INSERT INTO photo_imports ({IMPORT_COLUMNS}) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)"
        ),
        vec![
            id(import.id.into_uuid()),
            id(import.library_id.into_uuid()),
            Value::Text(source_to_text(import.source).to_string()),
            import
                .folder_id
                .map_or(Value::Null, |folder| id(folder.into_uuid())),
            Value::Text(state_to_text(import.state).to_string()),
            import.total.map_or(Value::Null, count),
            count(import.imported),
            count(import.skipped),
            count(import.failed),
            import.error.clone().map_or(Value::Null, Value::Text),
            Value::Text(dt_to_text(import.created_at)?),
            opt_time(import.finished_at)?,
        ],
    )
    .await
    .map_err(map_turso)?;
    for archive in archives {
        conn.execute(
            "INSERT INTO photo_import_archives \
                 (import_id, position, file_name, size_bytes, path) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            vec![
                id(archive.import_id.into_uuid()),
                count(archive.position),
                Value::Text(archive.file_name.clone()),
                Value::Integer(
                    i64::try_from(archive.size_bytes)
                        .map_err(|_| StorageError::InvalidInput("archive too large".into()))?,
                ),
                Value::Text(archive.path.clone()),
            ],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(())
}

pub(crate) async fn stale_imports(
    conn: &Connection,
    before: OffsetDateTime,
) -> StorageResult<Vec<PhotoImport>> {
    imports_where(
        conn,
        "state = 'receiving' AND created_at < ?1 ORDER BY created_at, id",
        vec![Value::Text(dt_to_text(before)?)],
    )
    .await
}

pub(crate) async fn get_import(
    conn: &Connection,
    import: PhotoImportId,
) -> StorageResult<Option<PhotoImport>> {
    Ok(imports_where(conn, "id = ?1", vec![id(import.into_uuid())])
        .await?
        .pop())
}

pub(crate) async fn imports(
    conn: &Connection,
    library: LibraryId,
    limit: u32,
) -> StorageResult<Vec<PhotoImport>> {
    imports_where(
        conn,
        "library_id = ?1 ORDER BY created_at DESC, id DESC LIMIT ?2",
        vec![
            id(library.into_uuid()),
            Value::Integer(i64::from(limit.max(1))),
        ],
    )
    .await
}

/// A cancelled import stays cancelled: the worker's last progress report
/// may cross the owner's cancel. Only one still receiving is queued: the
/// last two archives can arrive together, and the later must not queue
/// again an import the earlier's already started, or finished.
pub(crate) async fn update_import(
    conn: &Connection,
    import: &PhotoImport,
) -> StorageResult<PhotoImportState> {
    let Some(stored) = get_import(conn, import.id).await? else {
        return Err(StorageError::NotFound);
    };
    if import.state == PhotoImportState::Queued && stored.state != PhotoImportState::Receiving {
        return Ok(stored.state);
    }
    let state = if stored.state == PhotoImportState::Cancelled {
        PhotoImportState::Cancelled
    } else {
        import.state
    };
    conn.execute(
        "UPDATE photo_imports SET state = ?2, total = ?3, imported = ?4, skipped = ?5, \
             failed = ?6, error = ?7, finished_at = ?8 \
         WHERE id = ?1",
        vec![
            id(import.id.into_uuid()),
            Value::Text(state_to_text(state).to_string()),
            import.total.map_or(Value::Null, count),
            count(import.imported),
            count(import.skipped),
            count(import.failed),
            import.error.clone().map_or(Value::Null, Value::Text),
            opt_time(import.finished_at)?,
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(state)
}

pub(crate) async fn next_queued(conn: &Connection) -> StorageResult<Option<PhotoImport>> {
    Ok(imports_where(
        conn,
        "state = 'queued' ORDER BY created_at, id LIMIT 1",
        Vec::new(),
    )
    .await?
    .pop())
}

pub(crate) async fn requeue_running(conn: &Connection) -> StorageResult<u32> {
    let changed = conn
        .execute(
            "UPDATE photo_imports SET state = 'queued' WHERE state = 'running'",
            (),
        )
        .await
        .map_err(map_turso)?;
    Ok(u32::try_from(changed).unwrap_or(u32::MAX))
}

pub(crate) async fn archives(
    conn: &Connection,
    import: PhotoImportId,
) -> StorageResult<Vec<PhotoImportArchive>> {
    let mut rows = conn
        .query(
            "SELECT position, file_name, size_bytes, path FROM photo_import_archives \
             WHERE import_id = ?1 ORDER BY position",
            vec![id(import.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let get = |index| row.get_value(index).map_err(map_turso);
        out.push(PhotoImportArchive {
            import_id: import,
            position: to_count(&get(0)?)?,
            file_name: col_text(&get(1)?)?.to_string(),
            size_bytes: u64::try_from(col_int(&get(2)?)?).unwrap_or_default(),
            path: col_text(&get(3)?)?.to_string(),
        });
    }
    Ok(out)
}

/// Must run in a serial transaction: an album is found by name before it's
/// made, and items reference a work a purge could be deleting.
pub(crate) async fn record_details(
    conn: &Connection,
    work: WorkId,
    details: &ImportedPhotoDetails,
) -> StorageResult<()> {
    let work_id = id(work.into_uuid());
    if details.favorite {
        conn.execute(
            "UPDATE photo_assets SET favorite = 1 WHERE work_id = ?1",
            vec![work_id.clone()],
        )
        .await
        .map_err(map_turso)?;
    }
    if details.archived {
        conn.execute(
            "UPDATE photo_assets SET archived = 1 WHERE work_id = ?1",
            vec![work_id.clone()],
        )
        .await
        .map_err(map_turso)?;
    }
    if let Some(location) = details.location {
        conn.execute(
            "UPDATE photo_assets SET latitude = ?2, longitude = ?3, altitude = ?4 \
             WHERE work_id = ?1 AND latitude IS NULL",
            vec![
                work_id.clone(),
                Value::Real(location.latitude),
                Value::Real(location.longitude),
                location.altitude.map_or(Value::Null, Value::Real),
            ],
        )
        .await
        .map_err(map_turso)?;
    }
    if let Some(description) = details.description.as_ref().filter(|d| !d.is_empty()) {
        conn.execute(
            "UPDATE works SET overview = ?2 WHERE id = ?1 AND overview IS NULL",
            vec![work_id.clone(), Value::Text(description.clone())],
        )
        .await
        .map_err(map_turso)?;
    }
    crate::repo::photo_sharing::file_in_named_albums(conn, work, &details.albums).await
}

const FOLDER_COLUMNS: &str = "id, library_id, path, attached_at";

fn folder_from_row(row: &Row) -> StorageResult<AttachedPhotoFolder> {
    let get = |index| row.get_value(index).map_err(map_turso);
    Ok(AttachedPhotoFolder {
        id: PhotoFolderId::from_uuid(blob_to_uuid(col_blob(&get(0)?)?)?),
        library_id: LibraryId::from_uuid(blob_to_uuid(col_blob(&get(1)?)?)?),
        path: col_text(&get(2)?)?.to_string(),
        attached_at: text_to_dt(col_text(&get(3)?)?)?,
    })
}

async fn folders_where(
    conn: &Connection,
    clause: &str,
    params: Vec<Value>,
) -> StorageResult<Vec<AttachedPhotoFolder>> {
    let mut rows = conn
        .query(
            &format!("SELECT {FOLDER_COLUMNS} FROM photo_attached_folders WHERE {clause}"),
            params,
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(folder_from_row(&row)?);
    }
    Ok(out)
}

/// Must run in a serial transaction: it checks for the same path first.
pub(crate) async fn attach_folder(
    conn: &Connection,
    folder: &AttachedPhotoFolder,
) -> StorageResult<()> {
    let library = id(folder.library_id.into_uuid());
    if !folders_where(
        conn,
        "library_id = ?1 AND path = ?2",
        vec![library.clone(), Value::Text(folder.path.clone())],
    )
    .await?
    .is_empty()
    {
        return Err(StorageError::Conflict(
            "that folder is attached to this library already".into(),
        ));
    }
    let changed = conn
        .execute(
            &format!(
                "INSERT INTO photo_attached_folders ({FOLDER_COLUMNS}) \
                 SELECT ?1, library_id, ?3, ?4 FROM photo_libraries WHERE library_id = ?2"
            ),
            vec![
                id(folder.id.into_uuid()),
                library,
                Value::Text(folder.path.clone()),
                Value::Text(dt_to_text(folder.attached_at)?),
            ],
        )
        .await
        .map_err(map_turso)?;
    if changed == 0 {
        return Err(StorageError::NotFound);
    }
    Ok(())
}

pub(crate) async fn get_folder(
    conn: &Connection,
    folder: PhotoFolderId,
) -> StorageResult<Option<AttachedPhotoFolder>> {
    Ok(folders_where(conn, "id = ?1", vec![id(folder.into_uuid())])
        .await?
        .pop())
}

pub(crate) async fn detach_folder(
    conn: &Connection,
    folder: PhotoFolderId,
) -> StorageResult<Option<AttachedPhotoFolder>> {
    let found = get_folder(conn, folder).await?;
    if found.is_some() {
        conn.execute(
            "DELETE FROM photo_attached_folders WHERE id = ?1",
            vec![id(folder.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(found)
}

pub(crate) async fn folders(
    conn: &Connection,
    library: Option<LibraryId>,
) -> StorageResult<Vec<AttachedPhotoFolder>> {
    match library {
        Some(library) => {
            folders_where(
                conn,
                "library_id = ?1 ORDER BY path, id",
                vec![id(library.into_uuid())],
            )
            .await
        }
        None => folders_where(conn, "1 ORDER BY path, id", Vec::new()).await,
    }
}
