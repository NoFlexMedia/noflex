// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{LibraryId, UserId};
use noflex_storage::{
    domain::Library,
    error::{StorageError, StorageResult},
    photos::{PhotoFidelity, PhotoLibrary, PhotoPolicy},
};
use turso::{Connection, Row, Value};

use crate::{
    convert::{
        blob_to_uuid, col_blob, col_int, col_int_opt, col_text, dt_to_text, text_to_dt,
        uuid_to_blob,
    },
    error::map_turso,
};

const LIBRARY_COLUMNS: &str =
    "library_id, owner_id, default_fidelity, original_grace_days, pregenerate_previews, created_at";

fn id(uuid: uuid::Uuid) -> Value {
    Value::Blob(uuid_to_blob(uuid))
}

fn fidelity_to_text(fidelity: PhotoFidelity) -> &'static str {
    match fidelity {
        PhotoFidelity::Optimized => "optimized",
        PhotoFidelity::Original => "original",
    }
}

fn text_to_fidelity(text: &str) -> StorageResult<PhotoFidelity> {
    match text {
        "optimized" => Ok(PhotoFidelity::Optimized),
        "original" => Ok(PhotoFidelity::Original),
        other => Err(StorageError::Backend(
            format!("unknown photo fidelity: {other}").into(),
        )),
    }
}

pub(crate) async fn get_policy(
    conn: &Connection,
    user: UserId,
) -> StorageResult<Option<PhotoPolicy>> {
    let mut rows = conn
        .query(
            "SELECT can_create_library, quota_bytes, allow_original, allow_pregenerated_previews \
             FROM user_photo_policies WHERE user_id = ?1",
            vec![id(user.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    let get = |index| row.get_value(index).map_err(map_turso);
    Ok(Some(PhotoPolicy {
        user_id: user,
        can_create_library: col_int(&get(0)?)? != 0,
        quota_bytes: col_int_opt(&get(1)?)?
            .map(|bytes| {
                u64::try_from(bytes)
                    .map_err(|_| StorageError::InvalidInput("negative photo quota".into()))
            })
            .transpose()?,
        allow_original: col_int(&get(2)?)? != 0,
        allow_pregenerated_previews: col_int(&get(3)?)? != 0,
    }))
}

pub(crate) async fn set_policy(conn: &Connection, policy: &PhotoPolicy) -> StorageResult<()> {
    let quota = policy
        .quota_bytes
        .map(|bytes| {
            i64::try_from(bytes)
                .map_err(|_| StorageError::InvalidInput("photo quota exceeds storage range".into()))
        })
        .transpose()?;
    let changed = conn
        .execute(
            "INSERT INTO user_photo_policies \
                 (user_id, can_create_library, quota_bytes, allow_original, allow_pregenerated_previews) \
             SELECT id, ?2, ?3, ?4, ?5 FROM users WHERE id = ?1 \
             ON CONFLICT(user_id) DO UPDATE SET \
                 can_create_library = excluded.can_create_library, \
                 quota_bytes = excluded.quota_bytes, \
                 allow_original = excluded.allow_original, \
                 allow_pregenerated_previews = excluded.allow_pregenerated_previews",
            vec![
                id(policy.user_id.into_uuid()),
                Value::Integer(i64::from(policy.can_create_library)),
                quota.map_or(Value::Null, Value::Integer),
                Value::Integer(i64::from(policy.allow_original)),
                Value::Integer(i64::from(policy.allow_pregenerated_previews)),
            ],
        )
        .await
        .map_err(map_turso)?;
    if changed == 0 {
        return Err(StorageError::NotFound);
    }
    Ok(())
}

fn grace_days(photos: &PhotoLibrary) -> Value {
    photos
        .original_grace_days
        .map_or(Value::Null, |days| Value::Integer(i64::from(days)))
}

/// Must run in a serial transaction: the one-library-per-owner check reads
/// before it writes.
pub(crate) async fn create_library(
    conn: &Connection,
    library: &Library,
    photos: &PhotoLibrary,
) -> StorageResult<()> {
    if photos.library_id != library.id {
        return Err(StorageError::InvalidInput(
            "a Photos library's settings must name the library they're for".into(),
        ));
    }
    let owner = id(photos.owner_id.into_uuid());
    let mut rows = conn
        .query(
            "SELECT EXISTS (SELECT 1 FROM users WHERE id = ?1), \
                    EXISTS (SELECT 1 FROM photo_libraries WHERE owner_id = ?1)",
            vec![owner.clone()],
        )
        .await
        .map_err(map_turso)?;
    let row = rows
        .next()
        .await
        .map_err(map_turso)?
        .ok_or(StorageError::NotFound)?;
    if col_int(&row.get_value(0).map_err(map_turso)?)? == 0 {
        return Err(StorageError::NotFound);
    }
    if col_int(&row.get_value(1).map_err(map_turso)?)? != 0 {
        return Err(StorageError::Conflict(
            "this user already has a Photos library".into(),
        ));
    }
    drop(rows);
    crate::repo::libraries::upsert(conn, library).await?;
    conn.execute(
        &format!("INSERT INTO photo_libraries ({LIBRARY_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6)"),
        vec![
            id(library.id.into_uuid()),
            owner,
            Value::Text(fidelity_to_text(photos.default_fidelity).to_string()),
            grace_days(photos),
            Value::Integer(i64::from(photos.pregenerate_previews)),
            Value::Text(dt_to_text(photos.created_at)?),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

fn library_from_row(row: &Row) -> StorageResult<PhotoLibrary> {
    let get = |index| row.get_value(index).map_err(map_turso);
    Ok(PhotoLibrary {
        library_id: LibraryId::from_uuid(blob_to_uuid(col_blob(&get(0)?)?)?),
        owner_id: UserId::from_uuid(blob_to_uuid(col_blob(&get(1)?)?)?),
        default_fidelity: text_to_fidelity(col_text(&get(2)?)?)?,
        original_grace_days: col_int_opt(&get(3)?)?
            .map(|days| {
                u32::try_from(days)
                    .map_err(|_| StorageError::InvalidInput("invalid grace period".into()))
            })
            .transpose()?,
        pregenerate_previews: col_int(&get(4)?)? != 0,
        created_at: text_to_dt(col_text(&get(5)?)?)?,
    })
}

async fn library_where(
    conn: &Connection,
    column: &str,
    value: Value,
) -> StorageResult<Option<PhotoLibrary>> {
    let mut rows = conn
        .query(
            &format!("SELECT {LIBRARY_COLUMNS} FROM photo_libraries WHERE {column} = ?1"),
            vec![value],
        )
        .await
        .map_err(map_turso)?;
    match rows.next().await.map_err(map_turso)? {
        Some(row) => Ok(Some(library_from_row(&row)?)),
        None => Ok(None),
    }
}

pub(crate) async fn library_of(
    conn: &Connection,
    owner: UserId,
) -> StorageResult<Option<PhotoLibrary>> {
    library_where(conn, "owner_id", id(owner.into_uuid())).await
}

pub(crate) async fn get_library(
    conn: &Connection,
    library: LibraryId,
) -> StorageResult<Option<PhotoLibrary>> {
    library_where(conn, "library_id", id(library.into_uuid())).await
}

pub(crate) async fn update_library(conn: &Connection, photos: &PhotoLibrary) -> StorageResult<()> {
    let changed = conn
        .execute(
            "UPDATE photo_libraries SET default_fidelity = ?2, original_grace_days = ?3, \
                 pregenerate_previews = ?4 \
             WHERE library_id = ?1",
            vec![
                id(photos.library_id.into_uuid()),
                Value::Text(fidelity_to_text(photos.default_fidelity).to_string()),
                grace_days(photos),
                Value::Integer(i64::from(photos.pregenerate_previews)),
            ],
        )
        .await
        .map_err(map_turso)?;
    if changed == 0 {
        return Err(StorageError::NotFound);
    }
    Ok(())
}

/// Deletes `owner`'s Photos library, and with it every work in it. Runs
/// before the owner's own row goes, which `photo_libraries` restricts.
pub(crate) async fn delete_library_of(conn: &Connection, owner: UserId) -> StorageResult<()> {
    conn.execute(
        "DELETE FROM libraries WHERE id IN \
             (SELECT library_id FROM photo_libraries WHERE owner_id = ?1)",
        vec![id(owner.into_uuid())],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn visible_library_ids(
    conn: &Connection,
    user: UserId,
) -> StorageResult<Vec<LibraryId>> {
    let mut rows = conn
        .query(
            "SELECT l.id FROM libraries l \
             LEFT JOIN photo_libraries pl ON pl.library_id = l.id \
             WHERE CASE WHEN pl.owner_id IS NOT NULL THEN pl.owner_id = ?1 \
                 ELSE EXISTS (SELECT 1 FROM users u WHERE u.id = ?1 AND u.is_admin = 1) \
                     OR EXISTS (SELECT 1 FROM user_library_access ula \
                         WHERE ula.user_id = ?1 AND ula.library_id = l.id) END \
             ORDER BY l.name, l.id",
            vec![id(user.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let value = row.get_value(0).map_err(map_turso)?;
        out.push(LibraryId::from_uuid(blob_to_uuid(col_blob(&value)?)?));
    }
    Ok(out)
}
