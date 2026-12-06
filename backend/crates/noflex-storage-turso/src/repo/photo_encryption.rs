// SPDX-License-Identifier: AGPL-3.0-only

//! Whether a Photos library's files are encrypted on disk, and converting
//! them when that changes. A file's path says how it's kept
//! (`FileForm`): one sealed under the library's data key ends `.sealed`.

use noflex_core::{LibraryId, WorkId};
use noflex_storage::{
    error::{StorageError, StorageResult},
    photo_encryption::PhotoConversion,
    photo_locked::{ResealedFile, SealedUnder},
    photos::PhotoAsset,
};
use turso::{Connection, Value};

use super::photos::{assets_where, id};
use crate::{
    convert::{blob_to_uuid, col_blob, col_blob_opt, col_int},
    error::map_turso,
};

/// Whether a path, `{path}`, is sealed under the library's data key, as
/// SQL: 1 or 0, to compare with `photo_libraries.encrypted`.
fn sealed(column: &str) -> String {
    format!(
        "({column} LIKE '%{}')",
        noflex_storage::photo_encryption::SEALED_SUFFIX
    )
}

/// Whether `asset` (a `photo_assets.work_id` expression) has a file kept
/// otherwise than `encrypted` (an expression) says.
fn misplaced(asset: &str, encrypted: &str) -> String {
    format!(
        "(EXISTS (SELECT 1 FROM editions e JOIN media_files m ON m.edition_id = e.id \
                  WHERE e.work_id = {asset} AND {} <> {encrypted}) \
          OR EXISTS (SELECT 1 FROM photo_derivatives d \
                  WHERE d.work_id = {asset} AND {} <> {encrypted}))",
        sealed("m.path"),
        sealed("d.path"),
    )
}

/// Whether `library`'s data key is the one whose check value is `check`.
pub(crate) async fn library_key_is(
    conn: &Connection,
    library: LibraryId,
    check: &[u8; 32],
) -> StorageResult<bool> {
    let mut rows = conn
        .query(
            "SELECT key_check FROM photo_libraries WHERE library_id = ?1",
            vec![id(library.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    match rows.next().await.map_err(map_turso)? {
        Some(row) => {
            Ok(col_blob_opt(&row.get_value(0).map_err(map_turso)?)?
                .is_some_and(|kept| kept == check))
        }
        None => Ok(false),
    }
}

/// `library`'s setting, and whether it holds a data key.
async fn setting(conn: &Connection, library: LibraryId) -> StorageResult<(bool, bool)> {
    let mut rows = conn
        .query(
            "SELECT encrypted, wrapped_key IS NOT NULL FROM photo_libraries \
             WHERE library_id = ?1",
            vec![id(library.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let row = rows
        .next()
        .await
        .map_err(map_turso)?
        .ok_or(StorageError::NotFound)?;
    Ok((
        col_int(&row.get_value(0).map_err(map_turso)?)? != 0,
        col_int(&row.get_value(1).map_err(map_turso)?)? != 0,
    ))
}

async fn exists(conn: &Connection, sql: &str, params: Vec<Value>) -> StorageResult<bool> {
    let mut rows = conn
        .query(&format!("SELECT EXISTS ({sql})"), params)
        .await
        .map_err(map_turso)?;
    match rows.next().await.map_err(map_turso)? {
        Some(row) => Ok(col_int(&row.get_value(0).map_err(map_turso)?)? != 0),
        None => Ok(false),
    }
}

/// Whether an upload into `library` outside its Locked Folder is arriving
/// otherwise than `encrypted` says.
async fn uploads_otherwise(
    conn: &Connection,
    library: LibraryId,
    encrypted: bool,
) -> StorageResult<bool> {
    exists(
        conn,
        "SELECT 1 FROM photo_uploads WHERE library_id = ?1 AND locked = 0 AND sealed <> ?2",
        vec![
            id(library.into_uuid()),
            Value::Integer(i64::from(encrypted)),
        ],
    )
    .await
}

pub(crate) async fn libraries_to_convert(conn: &Connection) -> StorageResult<Vec<LibraryId>> {
    let mut rows = conn
        .query("SELECT library_id FROM photo_libraries", ())
        .await
        .map_err(map_turso)?;
    let mut libraries = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        libraries.push(LibraryId::from_uuid(blob_to_uuid(col_blob(
            &row.get_value(0).map_err(map_turso)?,
        )?)?));
    }
    drop(rows);
    let mut out = Vec::new();
    for library in libraries {
        let (encrypted, keyed) = setting(conn, library).await?;
        if (!encrypted && keyed)
            || uploads_otherwise(conn, library, encrypted).await?
            || !assets_to_convert(conn, library, 1).await?.is_empty()
        {
            out.push(library);
        }
    }
    Ok(out)
}

pub(crate) async fn assets_to_convert(
    conn: &Connection,
    library: LibraryId,
    limit: u32,
) -> StorageResult<Vec<PhotoAsset>> {
    let (encrypted, _) = setting(conn, library).await?;
    assets_where(
        conn,
        &format!(
            "library_id = ?1 AND locked = 0 AND {} ORDER BY taken_at DESC, work_id LIMIT ?3",
            misplaced("photo_assets.work_id", "?2")
        ),
        vec![
            id(library.into_uuid()),
            Value::Integer(i64::from(encrypted)),
            Value::Integer(i64::from(limit.max(1))),
        ],
    )
    .await
}

pub(crate) async fn conversion(
    conn: &Connection,
    library: LibraryId,
) -> StorageResult<PhotoConversion> {
    let (encrypted, _) = setting(conn, library).await?;
    let mut conversion = PhotoConversion {
        total: 0,
        remaining: 0,
    };
    for files in [
        format!(
            "SELECT COUNT(*), COALESCE(SUM({} <> ?2), 0) FROM photo_assets pa \
             JOIN editions e ON e.work_id = pa.work_id \
             JOIN media_files m ON m.edition_id = e.id \
             WHERE pa.library_id = ?1 AND pa.locked = 0",
            sealed("m.path")
        ),
        format!(
            "SELECT COUNT(*), COALESCE(SUM({} <> ?2), 0) FROM photo_assets pa \
             JOIN photo_derivatives d ON d.work_id = pa.work_id \
             WHERE pa.library_id = ?1 AND pa.locked = 0",
            sealed("d.path")
        ),
    ] {
        let mut rows = conn
            .query(
                &files,
                vec![
                    id(library.into_uuid()),
                    Value::Integer(i64::from(encrypted)),
                ],
            )
            .await
            .map_err(map_turso)?;
        if let Some(row) = rows.next().await.map_err(map_turso)? {
            let count = |index| -> StorageResult<u64> {
                Ok(u64::try_from(col_int(&row.get_value(index).map_err(map_turso)?)?).unwrap_or(0))
            };
            conversion.total += count(0)?;
            conversion.remaining += count(1)?;
        }
    }
    Ok(conversion)
}

/// Must run in a serial transaction, as `republish` checks the asset's
/// files before changing them.
pub(crate) async fn convert_asset(
    conn: &Connection,
    work: WorkId,
    to: SealedUnder,
    files: &[ResealedFile],
) -> StorageResult<()> {
    let asset = super::photos::get_asset(conn, work)
        .await?
        .ok_or(StorageError::NotFound)?;
    if asset.locked {
        return Err(StorageError::Conflict(
            "it moved into the Locked Folder while it was converting".into(),
        ));
    }
    match to {
        SealedUnder::Plain => {}
        SealedUnder::Library(check) => {
            if !library_key_is(conn, asset.library_id, &check).await? {
                return Err(StorageError::Conflict(
                    "the library's key was released while it was converting".into(),
                ));
            }
        }
        SealedUnder::Folder(_) => {
            return Err(StorageError::InvalidInput(
                "converting keeps a photo outside the Locked Folder".into(),
            ));
        }
    }
    super::photo_locked::republish(conn, work, to, files).await
}

/// Must run in a serial transaction: what it checks is written by
/// concurrent ones, which a serial one shuts out.
pub(crate) async fn release_key(conn: &Connection, library: LibraryId) -> StorageResult<bool> {
    let (encrypted, keyed) = setting(conn, library).await?;
    if encrypted || !keyed {
        return Ok(false);
    }
    let lib = || vec![id(library.into_uuid())];
    let sealed_files = exists(
        conn,
        &format!(
            "SELECT 1 FROM photo_assets pa WHERE pa.library_id = ?1 AND pa.locked = 0 AND {}",
            misplaced("pa.work_id", "0")
        ),
        lib(),
    )
    .await?;
    let sealed_uploads = uploads_otherwise(conn, library, false).await?;
    // An import seals what it reads under the key it started with.
    let importing = exists(
        conn,
        "SELECT 1 FROM photo_imports WHERE library_id = ?1 \
         AND state IN ('receiving', 'queued', 'running')",
        lib(),
    )
    .await?;
    if sealed_files || sealed_uploads || importing {
        return Ok(false);
    }
    conn.execute(
        "UPDATE photo_libraries SET wrapped_key = NULL, key_check = NULL WHERE library_id = ?1",
        lib(),
    )
    .await
    .map_err(map_turso)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sql_names_the_suffix() {
        assert_eq!(sealed("m.path"), "(m.path LIKE '%.sealed')");
    }
}
