// SPDX-License-Identifier: AGPL-3.0-only

//! A Photos library's Locked Folder, and the sealed files waiting to be
//! removed from disk.

use std::collections::HashMap;

use noflex_core::{LibraryId, MediaFileId, WorkId};
use noflex_storage::{
    domain::MediaFile,
    error::{StorageError, StorageResult},
    photo_locked::{PhotoAssetFiles, ResealedFile},
    photos::{PhotoAsset, PhotoDerivative, PhotoDerivativeKind},
};
use time::OffsetDateTime;
use turso::{Connection, Value};

use super::photos::{assets_where, derivative_kind_to_text, id};
use crate::{
    convert::{blob_to_uuid, col_blob, col_blob_opt, col_int, col_text, dt_to_text},
    error::map_turso,
};

pub(crate) async fn locked_key(
    conn: &Connection,
    library: LibraryId,
) -> StorageResult<Option<Vec<u8>>> {
    let mut rows = conn
        .query(
            "SELECT wrapped_key FROM photo_locked_folders WHERE library_id = ?1",
            vec![id(library.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    match rows.next().await.map_err(map_turso)? {
        Some(row) => col_blob_opt(&row.get_value(0).map_err(map_turso)?),
        None => Ok(None),
    }
}

/// Must run in a serial transaction: it checks there's none before adding.
pub(crate) async fn create_folder(
    conn: &Connection,
    library: LibraryId,
    wrapped: &[u8],
    at: OffsetDateTime,
) -> StorageResult<()> {
    if locked_key(conn, library).await?.is_some() {
        return Err(StorageError::Conflict(
            "the Locked Folder is already set up".into(),
        ));
    }
    let at = Value::Text(dt_to_text(at)?);
    let changed = conn
        .execute(
            "INSERT INTO photo_locked_folders (library_id, wrapped_key, created_at, changed_at) \
             SELECT library_id, ?2, ?3, ?3 FROM photo_libraries WHERE library_id = ?1",
            vec![id(library.into_uuid()), Value::Blob(wrapped.to_vec()), at],
        )
        .await
        .map_err(map_turso)?;
    if changed == 0 {
        return Err(StorageError::NotFound);
    }
    Ok(())
}

pub(crate) async fn replace_key(
    conn: &Connection,
    library: LibraryId,
    wrapped: &[u8],
    at: OffsetDateTime,
) -> StorageResult<()> {
    let changed = conn
        .execute(
            "UPDATE photo_locked_folders SET wrapped_key = ?2, changed_at = ?3 \
             WHERE library_id = ?1",
            vec![
                id(library.into_uuid()),
                Value::Blob(wrapped.to_vec()),
                Value::Text(dt_to_text(at)?),
            ],
        )
        .await
        .map_err(map_turso)?;
    if changed == 0 {
        return Err(StorageError::NotFound);
    }
    Ok(())
}

async fn queue_removals(conn: &Connection, paths: &[String]) -> StorageResult<()> {
    let at = Value::Text(dt_to_text(OffsetDateTime::now_utc())?);
    for path in paths {
        conn.execute(
            "INSERT INTO photo_file_removals (path, queued_at) VALUES (?1, ?2) \
             ON CONFLICT(path) DO NOTHING",
            vec![Value::Text(path.clone()), at.clone()],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(())
}

pub(crate) async fn queue_file_removals(conn: &Connection, paths: &[String]) -> StorageResult<()> {
    queue_removals(conn, paths).await
}

/// Must run in a serial transaction: it deletes works others may be
/// writing to.
pub(crate) async fn reset_folder(conn: &Connection, library: LibraryId) -> StorageResult<u32> {
    let library_id = id(library.into_uuid());
    let mut rows = conn
        .query(
            "SELECT m.path FROM photo_assets pa \
                 JOIN editions e ON e.work_id = pa.work_id \
                 JOIN media_files m ON m.edition_id = e.id \
                 WHERE pa.library_id = ?1 AND pa.locked = 1 \
             UNION SELECT d.path FROM photo_assets pa \
                 JOIN editions e ON e.work_id = pa.work_id \
                 JOIN media_files m ON m.edition_id = e.id \
                 JOIN photo_derivatives d ON d.media_file_id = m.id \
                 WHERE pa.library_id = ?1 AND pa.locked = 1",
            vec![library_id.clone()],
        )
        .await
        .map_err(map_turso)?;
    let mut paths = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        paths.push(col_text(&row.get_value(0).map_err(map_turso)?)?.to_string());
    }
    drop(rows);
    queue_removals(conn, &paths).await?;
    let removed = conn
        .execute(
            "DELETE FROM works WHERE id IN \
                 (SELECT work_id FROM photo_assets WHERE library_id = ?1 AND locked = 1)",
            vec![library_id.clone()],
        )
        .await
        .map_err(map_turso)?;
    // Uploads bound for the folder would land under a key that's gone.
    conn.execute(
        "DELETE FROM photo_uploads WHERE library_id = ?1 AND locked = 1",
        vec![library_id.clone()],
    )
    .await
    .map_err(map_turso)?;
    conn.execute(
        "DELETE FROM photo_locked_folders WHERE library_id = ?1",
        vec![library_id],
    )
    .await
    .map_err(map_turso)?;
    Ok(u32::try_from(removed).unwrap_or(u32::MAX))
}

pub(crate) async fn locked_assets(
    conn: &Connection,
    library: LibraryId,
) -> StorageResult<Vec<PhotoAsset>> {
    assets_where(
        conn,
        "library_id = ?1 AND locked = 1 ORDER BY taken_at DESC, work_id DESC",
        vec![id(library.into_uuid())],
    )
    .await
}

pub(crate) async fn locked_assets_to_derive(
    conn: &Connection,
    library: LibraryId,
    limit: u32,
) -> StorageResult<Vec<PhotoAsset>> {
    assets_where(
        conn,
        "library_id = ?1 AND locked = 1 AND derived = 0 AND media = 'still' \
         ORDER BY taken_at DESC LIMIT ?2",
        vec![
            id(library.into_uuid()),
            Value::Integer(i64::from(limit.max(1))),
        ],
    )
    .await
}

fn text_to_kind(text: &str) -> StorageResult<PhotoDerivativeKind> {
    match text {
        "thumb" => Ok(PhotoDerivativeKind::Thumb),
        "preview" => Ok(PhotoDerivativeKind::Preview),
        other => Err(StorageError::Backend(
            format!("unknown photo derivative: {other}").into(),
        )),
    }
}

pub(crate) async fn asset_files(conn: &Connection, work: WorkId) -> StorageResult<PhotoAssetFiles> {
    let mut rows = conn
        .query(
            "SELECT m.id FROM editions e JOIN media_files m ON m.edition_id = e.id \
             WHERE e.work_id = ?1 ORDER BY e.id, m.part_index",
            vec![id(work.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let mut ids = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        ids.push(MediaFileId::from_uuid(blob_to_uuid(col_blob(
            &row.get_value(0).map_err(map_turso)?,
        )?)?));
    }
    drop(rows);
    let mut files = PhotoAssetFiles::default();
    for media in ids {
        if let Some(file) = crate::repo::media_files::by_id(conn, media).await? {
            files.media.push(file);
        }
        let mut rows = conn
            .query(
                "SELECT kind, path, width, height, size_bytes FROM photo_derivatives \
                 WHERE media_file_id = ?1 ORDER BY kind",
                vec![id(media.into_uuid())],
            )
            .await
            .map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            let get = |index| row.get_value(index).map_err(map_turso);
            files.derivatives.push(PhotoDerivative {
                media_file_id: media,
                kind: text_to_kind(col_text(&get(0)?)?)?,
                path: col_text(&get(1)?)?.to_string(),
                width: u32::try_from(col_int(&get(2)?)?).unwrap_or_default(),
                height: u32::try_from(col_int(&get(3)?)?).unwrap_or_default(),
                size_bytes: u64::try_from(col_int(&get(4)?)?).unwrap_or_default(),
            });
        }
    }
    Ok(files)
}

/// Must run in a serial transaction: it checks the asset's state and files
/// before changing them.
pub(crate) async fn move_asset(
    conn: &Connection,
    work: WorkId,
    locked: bool,
    files: &[ResealedFile],
) -> StorageResult<()> {
    let asset = super::photos::get_asset(conn, work)
        .await?
        .ok_or(StorageError::NotFound)?;
    if asset.locked == locked {
        return Err(StorageError::Conflict(if locked {
            "it's in the Locked Folder already".into()
        } else {
            "it isn't in the Locked Folder".into()
        }));
    }
    let current = asset_files(conn, work).await?;
    let moves: HashMap<&str, &str> = files
        .iter()
        .map(|file| (file.from.as_str(), file.to.as_str()))
        .collect();
    if moves.len() != files.len()
        || current.paths().count() != files.len()
        || !current.paths().all(|path| moves.contains_key(path))
    {
        return Err(StorageError::Conflict(
            "its files changed while it was moving".into(),
        ));
    }
    for media in &current.media {
        conn.execute(
            "UPDATE media_files SET path = ?2 WHERE id = ?1",
            vec![
                id(media.id.into_uuid()),
                Value::Text(moves[media.path.as_str()].to_string()),
            ],
        )
        .await
        .map_err(map_turso)?;
    }
    for derivative in &current.derivatives {
        conn.execute(
            "UPDATE photo_derivatives SET path = ?3 WHERE media_file_id = ?1 AND kind = ?2",
            vec![
                id(derivative.media_file_id.into_uuid()),
                Value::Text(derivative_kind_to_text(derivative.kind).to_string()),
                Value::Text(moves[derivative.path.as_str()].to_string()),
            ],
        )
        .await
        .map_err(map_turso)?;
    }
    conn.execute(
        "UPDATE photo_assets SET locked = ?2 WHERE work_id = ?1",
        vec![id(work.into_uuid()), Value::Integer(i64::from(locked))],
    )
    .await
    .map_err(map_turso)?;
    let old: Vec<String> = current.paths().map(str::to_string).collect();
    queue_removals(conn, &old).await
}

pub(crate) async fn file_removals(conn: &Connection, limit: u32) -> StorageResult<Vec<String>> {
    let mut rows = conn
        .query(
            "SELECT path FROM photo_file_removals ORDER BY queued_at, path LIMIT ?1",
            vec![Value::Integer(i64::from(limit.max(1)))],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(col_text(&row.get_value(0).map_err(map_turso)?)?.to_string());
    }
    Ok(out)
}

pub(crate) async fn forget_file_removals(conn: &Connection, paths: &[String]) -> StorageResult<()> {
    for path in paths {
        conn.execute(
            "DELETE FROM photo_file_removals WHERE path = ?1",
            vec![Value::Text(path.clone())],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(())
}

pub(crate) async fn download_file(
    conn: &Connection,
    work: WorkId,
) -> StorageResult<Option<MediaFile>> {
    if let Some(original) = super::photos::original_file(conn, work).await? {
        return Ok(Some(original));
    }
    let mut rows = conn
        .query(
            "SELECT m.id FROM editions e JOIN media_files m ON m.edition_id = e.id \
             WHERE e.work_id = ?1 ORDER BY e.name, m.part_index LIMIT 1",
            vec![id(work.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    let media = MediaFileId::from_uuid(blob_to_uuid(col_blob(
        &row.get_value(0).map_err(map_turso)?,
    )?)?);
    drop(rows);
    crate::repo::media_files::by_id(conn, media).await
}
