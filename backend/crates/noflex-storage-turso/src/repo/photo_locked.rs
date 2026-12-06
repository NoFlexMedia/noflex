// SPDX-License-Identifier: AGPL-3.0-only

//! A Photos library's Locked Folder, and the sealed files waiting to be
//! removed from disk.

use std::collections::HashMap;

use noflex_core::{LibraryId, MediaFileId, WorkId};
use noflex_storage::{
    domain::MediaFile,
    error::{StorageError, StorageResult},
    photo_edits::EditRender,
    photo_encryption::FileForm,
    photo_locked::{PhotoAssetFiles, ResealedFile, SealedUnder},
    photo_saver::Optimization,
    photos::{Derivation, PhotoAsset, PhotoDerivative, PhotoDerivativeKind},
};
use time::OffsetDateTime;
use turso::{Connection, Value};

use super::photos::{assets_where, id};
use crate::{
    convert::{blob_to_uuid, col_blob, col_blob_opt, col_text, dt_to_text},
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
    key_check: &[u8; 32],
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
            "INSERT INTO photo_locked_folders \
                 (library_id, wrapped_key, key_check, created_at, changed_at) \
             SELECT library_id, ?2, ?3, ?4, ?4 FROM photo_libraries WHERE library_id = ?1",
            vec![
                id(library.into_uuid()),
                Value::Blob(wrapped.to_vec()),
                Value::Blob(key_check.to_vec()),
                at,
            ],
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

/// Whether `library`'s Locked Folder is set up with the key whose check
/// value is `check`.
async fn folder_key_is(
    conn: &Connection,
    library: LibraryId,
    check: &[u8; 32],
) -> StorageResult<bool> {
    let mut rows = conn
        .query(
            "SELECT key_check FROM photo_locked_folders WHERE library_id = ?1",
            vec![id(library.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    match rows.next().await.map_err(map_turso)? {
        Some(row) => Ok(col_blob(&row.get_value(0).map_err(map_turso)?)? == check),
        None => Ok(false),
    }
}

/// `work`, as long as its files are still kept as `sealed` says:
/// otherwise [`StorageError::Conflict`], or [`StorageError::NotFound`] when
/// it's gone. A Locked Folder's key and an asset's side of it change only
/// in serial transactions, so this holds for whichever transaction reads it.
pub(crate) async fn sealed_asset(
    conn: &Connection,
    work: WorkId,
    sealed: SealedUnder,
) -> StorageResult<PhotoAsset> {
    let asset = super::photos::get_asset(conn, work)
        .await?
        .ok_or(StorageError::NotFound)?;
    let holds = match sealed {
        SealedUnder::Plain => !asset.locked,
        SealedUnder::Library(check) => {
            !asset.locked
                && super::photo_encryption::library_key_is(conn, asset.library_id, &check).await?
        }
        SealedUnder::Folder(check) => {
            asset.locked && folder_key_is(conn, asset.library_id, &check).await?
        }
    };
    if !holds {
        return Err(StorageError::Conflict(
            "its files aren't under that key any more".into(),
        ));
    }
    Ok(asset)
}

pub(crate) async fn record_derivation(
    conn: &Connection,
    work: WorkId,
    sealed: SealedUnder,
    derivation: &Derivation,
) -> StorageResult<()> {
    sealed_asset(conn, work, sealed).await?;
    super::photos::record_derivation(conn, work, derivation).await
}

pub(crate) async fn record_derivative(
    conn: &Connection,
    derivative: &PhotoDerivative,
    sealed: SealedUnder,
) -> StorageResult<()> {
    sealed_asset(conn, derivative.work_id, sealed).await?;
    super::photos::upsert_derivative(conn, derivative).await
}

/// Must run in a serial transaction, as `record_optimization` must.
pub(crate) async fn record_optimization(
    conn: &Connection,
    work: WorkId,
    sealed: SealedUnder,
    optimization: &Optimization,
) -> StorageResult<()> {
    sealed_asset(conn, work, sealed).await?;
    super::photo_saver::record_optimization(conn, work, optimization).await
}

/// Must run in a serial transaction, as `record_render` must.
pub(crate) async fn record_render(
    conn: &Connection,
    work: WorkId,
    revision: i64,
    sealed: SealedUnder,
    render: &EditRender,
) -> StorageResult<bool> {
    match sealed_asset(conn, work, sealed).await {
        Ok(_) => {}
        Err(StorageError::Conflict(_) | StorageError::NotFound) => return Ok(false),
        Err(error) => return Err(error),
    }
    super::photo_edits::record_render(conn, work, revision, sealed.locked(), render).await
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
                 JOIN photo_derivatives d ON d.work_id = pa.work_id \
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
    let locked = super::photo_sharing::work_ids(
        conn,
        "SELECT work_id FROM photo_assets WHERE library_id = ?1 AND locked = 1",
        vec![library_id.clone()],
    )
    .await?;
    let mut behind = super::photo_sharing::frames_behind(conn, &locked).await?;
    behind.retain(|frame| !locked.contains(frame));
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
    super::photo_sharing::elect_new_covers(conn, &behind).await?;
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
        "library_id = ?1 AND locked = 1 AND derived = 0 \
         ORDER BY taken_at DESC LIMIT ?2",
        vec![
            id(library.into_uuid()),
            Value::Integer(i64::from(limit.max(1))),
        ],
    )
    .await
}

pub(crate) fn text_to_kind(text: &str) -> StorageResult<PhotoDerivativeKind> {
    match text {
        "thumb" => Ok(PhotoDerivativeKind::Thumb),
        "preview" => Ok(PhotoDerivativeKind::Preview),
        "edited-thumb" => Ok(PhotoDerivativeKind::EditedThumb),
        "edited-preview" => Ok(PhotoDerivativeKind::EditedPreview),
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
    }
    files.derivatives = super::photos::derivatives_of(conn, work).await?;
    Ok(files)
}

/// Must run in a serial transaction: it checks the asset's state and files
/// before changing them.
pub(crate) async fn move_asset(
    conn: &Connection,
    work: WorkId,
    to: SealedUnder,
    files: &[ResealedFile],
) -> StorageResult<()> {
    let locked = to.locked();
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
    // Sealed under a key the folder no longer has, if it was reset (and set
    // up again) meanwhile, or the library's, if it was released.
    let key_held = match to {
        SealedUnder::Folder(check) => folder_key_is(conn, asset.library_id, &check).await?,
        SealedUnder::Library(check) => {
            super::photo_encryption::library_key_is(conn, asset.library_id, &check).await?
        }
        SealedUnder::Plain => true,
    };
    if !key_held {
        return Err(StorageError::Conflict(
            "its key was replaced while it was moving".into(),
        ));
    }
    if super::photos::asset_with_checksum(conn, asset.library_id, &asset.checksum, locked)
        .await?
        .is_some()
    {
        return Err(StorageError::Conflict(if locked {
            "the Locked Folder has this photo already".into()
        } else {
            "the library has this photo already".into()
        }));
    }
    republish(conn, work, to, files).await?;
    conn.execute(
        "UPDATE photo_assets SET locked = ?2 WHERE work_id = ?1",
        vec![id(work.into_uuid()), Value::Integer(i64::from(locked))],
    )
    .await
    .map_err(map_turso)?;
    regroup_after_move(conn, &asset, locked).await
}

/// Put `files`' new paths, each named as `to` keeps it, in place of
/// `work`'s, which must be exactly the ones they name, and queue the old
/// ones for removal. A file mapped to its own path stays.
pub(crate) async fn republish(
    conn: &Connection,
    work: WorkId,
    to: SealedUnder,
    files: &[ResealedFile],
) -> StorageResult<()> {
    if files.iter().any(|file| FileForm::of(&file.to) != to.form()) {
        return Err(StorageError::InvalidInput(
            "a file's new path doesn't say how it's kept".into(),
        ));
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
            "UPDATE photo_derivatives SET path = ?3 WHERE work_id = ?1 AND path = ?2",
            vec![
                id(derivative.work_id.into_uuid()),
                Value::Text(derivative.path.clone()),
                Value::Text(moves[derivative.path.as_str()].to_string()),
            ],
        )
        .await
        .map_err(map_turso)?;
    }
    // A file a conversion found kept as it should be keeps its path.
    let old: Vec<String> = current
        .paths()
        .filter(|path| moves[path] != *path)
        .map(str::to_string)
        .collect();
    queue_removals(conn, &old).await
}

/// A burst is grouped on each side of the folder apart, so a frame or cover
/// moving alone leaves its burst behind: the frames it stood for come out
/// under a cover of what's left, and it joins whatever of its burst is on
/// the side it moved to.
async fn regroup_after_move(
    conn: &Connection,
    asset: &PhotoAsset,
    locked: bool,
) -> StorageResult<()> {
    let behind = super::photo_sharing::frames_behind(conn, &[asset.work_id]).await?;
    conn.execute(
        "UPDATE works SET parent_id = NULL, root_id = id WHERE id = ?1",
        vec![id(asset.work_id.into_uuid())],
    )
    .await
    .map_err(map_turso)?;
    super::photo_sharing::elect_new_covers(conn, &behind).await?;
    super::photo_saver::regroup_burst(
        conn,
        &PhotoAsset {
            locked,
            ..asset.clone()
        },
    )
    .await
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
    // The optimized copy kept in place of a discarded original.
    let mut rows = conn
        .query(
            "SELECT media_file_id FROM photo_files \
             WHERE work_id = ?1 AND role = 'primary' AND origin = 'optimized' LIMIT 1",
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
