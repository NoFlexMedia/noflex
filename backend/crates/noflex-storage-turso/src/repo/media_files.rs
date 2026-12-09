// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{EditionId, LibraryId, MediaFileId, WorkId, WorkKind, events::EventChange};
use noflex_storage::{
    domain::{MediaFile, MediaRemoval, PluginEventId, ScannedMediaFileChange},
    error::{StorageError, StorageResult},
};
use turso::{Connection, Value};

use crate::{
    convert::{
        blob_to_uuid, col_blob, col_int, col_text, col_text_opt, dt_to_text, parse_json,
        text_to_dt, text_to_work_kind, to_json, uuid_to_blob,
    },
    error::map_turso,
    repo::{media_streams, plugin_events},
};

const UPSERT: &str = "INSERT INTO media_files (\
    id, edition_id, path, part_index, size_bytes, mtime, container, probe_json, subtitle_tracks_json\
) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9) \
ON CONFLICT(id) DO UPDATE SET \
    edition_id = excluded.edition_id, \
    path = excluded.path, \
    part_index = excluded.part_index, \
    size_bytes = excluded.size_bytes, \
    mtime = excluded.mtime, \
    container = excluded.container, \
    probe_json = excluded.probe_json, \
    subtitle_tracks_json = excluded.subtitle_tracks_json";

const FOR_EDITION: &str = "SELECT id, edition_id, path, part_index, size_bytes, mtime, container, \
    probe_json, subtitle_tracks_json FROM media_files WHERE edition_id = ?1 ORDER BY part_index";

const BY_PATH: &str = "SELECT id, edition_id, path, part_index, size_bytes, mtime, container, \
    probe_json, subtitle_tracks_json FROM media_files WHERE path = ?1";

const BY_ID: &str = "SELECT id, edition_id, path, part_index, size_bytes, mtime, container, \
    probe_json, subtitle_tracks_json FROM media_files WHERE id = ?1";

const FOR_LIBRARY: &str = "SELECT m.id, m.edition_id, m.path, m.part_index, m.size_bytes, \
    m.mtime, m.container, m.probe_json, m.subtitle_tracks_json \
    FROM media_files m \
    JOIN editions e ON e.id = m.edition_id \
    JOIN works w ON w.id = e.work_id \
    WHERE w.library_id = ?1";

// A work's descendants are its children and, below a top-level work, everything
// sharing its root: no kind nests deeper than that.
const PATH_SPAN: &str = "SELECT MIN(m.path), MAX(m.path) \
    FROM media_files m \
    JOIN editions e ON e.id = m.edition_id \
    JOIN works w ON w.id = e.work_id \
    WHERE w.id = ?1 OR w.parent_id = ?1 OR w.root_id = ?1";

const DELETE: &str = "DELETE FROM media_files WHERE id = ?1";

pub(crate) async fn upsert(conn: &Connection, mf: &MediaFile) -> StorageResult<()> {
    let params: Vec<Value> = vec![
        Value::Blob(uuid_to_blob(mf.id.into_uuid())),
        Value::Blob(uuid_to_blob(mf.edition_id.into_uuid())),
        Value::Text(mf.path.clone()),
        Value::Integer(mf.part_index as i64),
        Value::Integer(mf.size_bytes as i64),
        Value::Text(dt_to_text(mf.mtime)?),
        mf.container.clone().map(Value::Text).unwrap_or(Value::Null),
        Value::Text(to_json(&mf.probe)?),
        Value::Text(to_json(&mf.subtitle_tracks)?),
    ];
    conn.execute(UPSERT, params).await.map_err(map_turso)?;
    media_streams::replace(
        conn,
        &uuid_to_blob(mf.id.into_uuid()),
        &mf.probe.0,
        &mf.subtitle_tracks,
    )
    .await
}

pub(crate) async fn delete(conn: &Connection, id: MediaFileId) -> StorageResult<()> {
    conn.execute(DELETE, vec![Value::Blob(uuid_to_blob(id.into_uuid()))])
        .await
        .map_err(map_turso)?;
    Ok(())
}

/// Must run in the scanner's serial write transaction.
pub(crate) async fn upsert_scanned(
    conn: &Connection,
    library: LibraryId,
    media: &MediaFile,
    id: PluginEventId,
) -> StorageResult<Option<ScannedMediaFileChange>> {
    let change = match scanned_scope(conn, media.id).await? {
        Some((source, ..)) if source == library => EventChange::Updated,
        Some(_) => {
            return Err(StorageError::InvalidInput(
                "scanned file is outside its library".into(),
            ));
        }
        None => EventChange::Added,
    };
    upsert(conn, media).await?;
    let (_, work, kind) = scanned_scope(conn, media.id)
        .await?
        .filter(|(source, ..)| *source == library)
        .ok_or_else(|| StorageError::InvalidInput("scanned file is outside its library".into()))?;
    let event = ScannedMediaFileChange {
        media_file: media.id,
        work,
        kind,
        change,
    };
    Ok(plugin_events::append_media_change(conn, id, library, event)
        .await?
        .then_some(event))
}

/// Must run in the scanner's serial write transaction.
pub(crate) async fn remove_scanned(
    conn: &Connection,
    library: LibraryId,
    media: MediaFileId,
    id: PluginEventId,
) -> StorageResult<Option<(MediaRemoval, Option<ScannedMediaFileChange>)>> {
    let Some((_, work, kind)) = scanned_scope(conn, media)
        .await?
        .filter(|(source, ..)| *source == library)
    else {
        return Ok(None);
    };
    let pruned = remove_and_prune(conn, media).await?;
    let event = ScannedMediaFileChange {
        media_file: media,
        work,
        kind,
        change: EventChange::Removed,
    };
    let published = plugin_events::append_media_change(conn, id, library, event).await?;
    Ok(Some((pruned, published.then_some(event))))
}

async fn scanned_scope(
    conn: &Connection,
    media_file: MediaFileId,
) -> StorageResult<Option<(LibraryId, WorkId, WorkKind)>> {
    let mut rows = conn
        .query(
            "SELECT w.library_id, w.id, w.kind FROM media_files m \
             JOIN editions e ON e.id = m.edition_id JOIN works w ON w.id = e.work_id \
             WHERE m.id = ?1",
            vec![Value::Blob(uuid_to_blob(media_file.into_uuid()))],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    let uuid = |index| blob_to_uuid(col_blob(&row.get_value(index).map_err(map_turso)?)?);
    Ok(Some((
        LibraryId::from_uuid(uuid(0)?),
        WorkId::from_uuid(uuid(1)?),
        text_to_work_kind(col_text(&row.get_value(2).map_err(map_turso)?)?)?,
    )))
}

/// Runs inside the caller's transaction. Target-polymorphic rows have no
/// foreign keys, so they are removed explicitly before their catalog target.
pub(crate) async fn remove_and_prune(
    conn: &Connection,
    id: MediaFileId,
) -> StorageResult<MediaRemoval> {
    let media_id = uuid_to_blob(id.into_uuid());
    let mut rows = conn
        .query(
            "SELECT e.id, e.work_id FROM media_files m \
             JOIN editions e ON e.id = m.edition_id WHERE m.id = ?1",
            vec![Value::Blob(media_id.clone())],
        )
        .await
        .map_err(map_turso)?;
    let row = rows
        .next()
        .await
        .map_err(map_turso)?
        .ok_or(StorageError::NotFound)?;
    let edition_id = col_blob(&row.get_value(0).map_err(map_turso)?)?.to_vec();
    let work_id = col_blob(&row.get_value(1).map_err(map_turso)?)?.to_vec();
    drop(rows);

    delete_target_rows(conn, "media_file", &media_id).await?;
    conn.execute(DELETE, vec![Value::Blob(media_id)])
        .await
        .map_err(map_turso)?;
    prune_edition_rows(conn, edition_id, work_id).await
}

/// Runs inside the caller's transaction.
pub(crate) async fn prune_edition(
    conn: &Connection,
    edition: EditionId,
) -> StorageResult<MediaRemoval> {
    let edition_id = uuid_to_blob(edition.into_uuid());
    let mut rows = conn
        .query(
            "SELECT work_id FROM editions WHERE id = ?1",
            vec![Value::Blob(edition_id.clone())],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(MediaRemoval::default());
    };
    let work_id = col_blob(&row.get_value(0).map_err(map_turso)?)?.to_vec();
    drop(rows);
    prune_edition_rows(conn, edition_id, work_id).await
}

/// Deletes the edition unless media files still reference it, then walks
/// up from `work_id` as [`prune_upwards`] does.
async fn prune_edition_rows(
    conn: &Connection,
    edition_id: Vec<u8>,
    work_id: Vec<u8>,
) -> StorageResult<MediaRemoval> {
    if exists(
        conn,
        "SELECT 1 FROM media_files WHERE edition_id = ?1",
        &edition_id,
    )
    .await?
    {
        return Ok(MediaRemoval::default());
    }
    delete_target_rows(conn, "edition", &edition_id).await?;
    conn.execute(
        "DELETE FROM editions WHERE id = ?1",
        vec![Value::Blob(edition_id)],
    )
    .await
    .map_err(map_turso)?;

    Ok(MediaRemoval {
        removed_works: prune_upwards(conn, work_id).await?,
    })
}

/// Deletes `work_id` and then each ancestor while it has no editions,
/// children or track credits, and the artists the deleted tracks credited
/// that are left the same way. Returns what it deleted.
pub(crate) async fn prune_upwards(
    conn: &Connection,
    mut work_id: Vec<u8>,
) -> StorageResult<Vec<WorkId>> {
    let mut removed_works = Vec::new();
    let mut credited = Vec::new();
    loop {
        if in_use(conn, &work_id).await? {
            break;
        }
        credited.extend(crate::repo::music::credited_artists(conn, &work_id).await?);
        let parent = optional_parent(conn, &work_id).await?;
        delete_work_row(conn, &work_id).await?;
        removed_works.push(WorkId::from_uuid(blob_to_uuid(&work_id)?));
        let Some(parent) = parent else {
            break;
        };
        work_id = parent;
    }
    // A performer who only appeared on the deleted tracks goes with them;
    // their own parent chain never holds anything, as an artist is top-level.
    for artist in credited {
        if exists(conn, "SELECT 1 FROM works WHERE id = ?1", &artist).await?
            && !in_use(conn, &artist).await?
        {
            delete_work_row(conn, &artist).await?;
            removed_works.push(WorkId::from_uuid(blob_to_uuid(&artist)?));
        }
    }
    Ok(removed_works)
}

/// Whether anything still hangs off `work`: an edition, a child, or a
/// track crediting it.
async fn in_use(conn: &Connection, work: &[u8]) -> StorageResult<bool> {
    Ok(
        exists(conn, "SELECT 1 FROM editions WHERE work_id = ?1", work).await?
            || exists(conn, "SELECT 1 FROM works WHERE parent_id = ?1", work).await?
            || exists(
                conn,
                "SELECT 1 FROM music_track_artists WHERE artist_id = ?1",
                work,
            )
            .await?,
    )
}

async fn delete_work_row(conn: &Connection, work: &[u8]) -> StorageResult<()> {
    delete_target_rows(conn, "work", work).await?;
    conn.execute(
        "DELETE FROM works WHERE id = ?1",
        vec![Value::Blob(work.to_vec())],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

async fn exists(conn: &Connection, sql: &str, id: &[u8]) -> StorageResult<bool> {
    let mut rows = conn
        .query(sql, vec![Value::Blob(id.to_vec())])
        .await
        .map_err(map_turso)?;
    Ok(rows.next().await.map_err(map_turso)?.is_some())
}

async fn optional_parent(conn: &Connection, work_id: &[u8]) -> StorageResult<Option<Vec<u8>>> {
    let mut rows = conn
        .query(
            "SELECT parent_id FROM works WHERE id = ?1",
            vec![Value::Blob(work_id.to_vec())],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    match row.get_value(0).map_err(map_turso)? {
        Value::Null => Ok(None),
        Value::Blob(id) => Ok(Some(id)),
        _ => Err(crate::error::backend_msg("work parent_id is not a blob")),
    }
}

async fn delete_target_rows(conn: &Connection, kind: &str, id: &[u8]) -> StorageResult<()> {
    for table in [
        "playlist_items",
        "user_data",
        "tag_assignments",
        "images",
        "embeddings",
    ] {
        let sql = format!("DELETE FROM {table} WHERE target_kind = ?1 AND target_id = ?2");
        conn.execute(
            &sql,
            vec![Value::Text(kind.to_string()), Value::Blob(id.to_vec())],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(())
}

pub(crate) async fn for_edition(
    conn: &Connection,
    edition: EditionId,
) -> StorageResult<Vec<MediaFile>> {
    let mut rows = conn
        .query(
            FOR_EDITION,
            vec![Value::Blob(uuid_to_blob(edition.into_uuid()))],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(row_to_mf(&row)?);
    }
    Ok(out)
}

pub(crate) async fn by_path(conn: &Connection, path: &str) -> StorageResult<Option<MediaFile>> {
    let mut rows = conn
        .query(BY_PATH, vec![Value::Text(path.to_string())])
        .await
        .map_err(map_turso)?;
    match rows.next().await.map_err(map_turso)? {
        Some(row) => Ok(Some(row_to_mf(&row)?)),
        None => Ok(None),
    }
}

pub(crate) async fn by_id(conn: &Connection, id: MediaFileId) -> StorageResult<Option<MediaFile>> {
    let mut rows = conn
        .query(BY_ID, vec![Value::Blob(uuid_to_blob(id.into_uuid()))])
        .await
        .map_err(map_turso)?;
    match rows.next().await.map_err(map_turso)? {
        Some(row) => Ok(Some(row_to_mf(&row)?)),
        None => Ok(None),
    }
}

pub(crate) async fn for_library(
    conn: &Connection,
    library: LibraryId,
) -> StorageResult<Vec<MediaFile>> {
    let mut rows = conn
        .query(
            FOR_LIBRARY,
            vec![Value::Blob(uuid_to_blob(library.into_uuid()))],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(row_to_mf(&row)?);
    }
    Ok(out)
}

pub(crate) async fn path_span(
    conn: &Connection,
    work: WorkId,
) -> StorageResult<Option<(String, String)>> {
    let mut rows = conn
        .query(PATH_SPAN, vec![Value::Blob(uuid_to_blob(work.into_uuid()))])
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    let first = col_text_opt(&row.get_value(0).map_err(map_turso)?)?;
    let last = col_text_opt(&row.get_value(1).map_err(map_turso)?)?;
    Ok(first.zip(last))
}

pub(crate) fn row_to_mf(row: &turso::Row) -> StorageResult<MediaFile> {
    let id = row.get_value(0).map_err(map_turso)?;
    let edition_id = row.get_value(1).map_err(map_turso)?;
    let path = row.get_value(2).map_err(map_turso)?;
    let part_index = row.get_value(3).map_err(map_turso)?;
    let size_bytes = row.get_value(4).map_err(map_turso)?;
    let mtime = row.get_value(5).map_err(map_turso)?;
    let container = row.get_value(6).map_err(map_turso)?;
    let probe_json = row.get_value(7).map_err(map_turso)?;
    let subtitle_tracks_json = row.get_value(8).map_err(map_turso)?;
    Ok(MediaFile {
        id: MediaFileId::from_uuid(blob_to_uuid(col_blob(&id)?)?),
        edition_id: EditionId::from_uuid(blob_to_uuid(col_blob(&edition_id)?)?),
        path: col_text(&path)?.to_string(),
        part_index: col_int(&part_index)? as u32,
        size_bytes: col_int(&size_bytes)? as u64,
        mtime: text_to_dt(col_text(&mtime)?)?,
        container: col_text_opt(&container)?,
        probe: parse_json(col_text(&probe_json)?)?,
        subtitle_tracks: parse_json(col_text(&subtitle_tracks_json)?)?,
    })
}
