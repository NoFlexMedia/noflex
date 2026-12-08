// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{LibraryId, MediaFileId, UserId, WorkId};
use noflex_storage::{
    domain::{Library, MediaFile},
    error::{StorageError, StorageResult},
    photo_saver::{
        PhotoCommit, PhotoFileRole, PhotoImageFormat, PhotoVideoEffort, PhotoVideoEncoding,
    },
    photos::{
        Derivation, NewPhotoAsset, PhotoAsset, PhotoDerivative, PhotoDerivativeKind, PhotoFidelity,
        PhotoLibrary, PhotoLocation, PhotoMedia, PhotoPolicy, PhotoUpload, PhotoUsage, UploadStart,
    },
};
use time::OffsetDateTime;
use turso::{Connection, Row, Value};

use crate::{
    convert::{
        blob_to_uuid, col_blob, col_blob_opt, col_int, col_int_opt, col_text, col_text_opt,
        dt_to_text, text_to_dt, uuid_to_blob,
    },
    error::map_turso,
};

const LIBRARY_COLUMNS: &str = "library_id, owner_id, default_fidelity, original_grace_days, \
     pregenerate_previews, created_at, encrypted, saver_format, saver_max_megapixels, \
     video_encoding, video_effort";

pub(crate) fn id(uuid: uuid::Uuid) -> Value {
    Value::Blob(uuid_to_blob(uuid))
}

pub(crate) fn fidelity_to_text(fidelity: PhotoFidelity) -> &'static str {
    match fidelity {
        PhotoFidelity::Optimized => "optimized",
        PhotoFidelity::Original => "original",
    }
}

pub(crate) fn text_to_fidelity(text: &str) -> StorageResult<PhotoFidelity> {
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
            "SELECT can_create_library, quota_bytes, allow_original, allow_pregenerated_previews, \
                 require_encryption \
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
        require_encryption: col_int(&get(4)?)? != 0,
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
                 (user_id, can_create_library, quota_bytes, allow_original, \
                  allow_pregenerated_previews, require_encryption) \
             SELECT id, ?2, ?3, ?4, ?5, ?6 FROM users WHERE id = ?1 \
             ON CONFLICT(user_id) DO UPDATE SET \
                 can_create_library = excluded.can_create_library, \
                 quota_bytes = excluded.quota_bytes, \
                 allow_original = excluded.allow_original, \
                 allow_pregenerated_previews = excluded.allow_pregenerated_previews, \
                 require_encryption = excluded.require_encryption",
            vec![
                id(policy.user_id.into_uuid()),
                Value::Integer(i64::from(policy.can_create_library)),
                quota.map_or(Value::Null, Value::Integer),
                Value::Integer(i64::from(policy.allow_original)),
                Value::Integer(i64::from(policy.allow_pregenerated_previews)),
                Value::Integer(i64::from(policy.require_encryption)),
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
        &format!(
            "INSERT INTO photo_libraries ({LIBRARY_COLUMNS}) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)"
        ),
        vec![
            id(library.id.into_uuid()),
            owner,
            Value::Text(fidelity_to_text(photos.default_fidelity).to_string()),
            grace_days(photos),
            Value::Integer(i64::from(photos.pregenerate_previews)),
            Value::Text(dt_to_text(photos.created_at)?),
            Value::Integer(i64::from(photos.encrypted)),
            Value::Text(saver_format_to_text(photos.saver_format).to_string()),
            opt_u32(photos.saver_max_megapixels),
            video_encoding(photos),
            Value::Text(photos.video_effort.as_str().into()),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

fn video_encoding(photos: &PhotoLibrary) -> Value {
    photos
        .video_encoding
        .map_or(Value::Null, |e| Value::Text(e.as_str().into()))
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
        encrypted: col_int(&get(6)?)? != 0,
        saver_format: text_to_saver_format(col_text(&get(7)?)?)?,
        saver_max_megapixels: u32_opt(&get(8)?)?,
        video_encoding: col_text_opt(&get(9)?)?
            .map(|text| {
                PhotoVideoEncoding::parse(&text).ok_or_else(|| {
                    StorageError::Backend(format!("unknown video encoding: {text}").into())
                })
            })
            .transpose()?,
        video_effort: {
            let value = get(10)?;
            let text = col_text(&value)?;
            PhotoVideoEffort::parse(text).ok_or_else(|| {
                StorageError::Backend(format!("unknown video effort: {text}").into())
            })?
        },
    })
}

fn saver_format_to_text(format: PhotoImageFormat) -> &'static str {
    match format {
        PhotoImageFormat::Avif => "avif",
        PhotoImageFormat::Jpeg => "jpeg",
    }
}

fn text_to_saver_format(text: &str) -> StorageResult<PhotoImageFormat> {
    match text {
        "avif" => Ok(PhotoImageFormat::Avif),
        "jpeg" => Ok(PhotoImageFormat::Jpeg),
        other => Err(StorageError::Backend(
            format!("unknown saver format: {other}").into(),
        )),
    }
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
                 pregenerate_previews = ?4, encrypted = ?5, saver_format = ?6, \
                 saver_max_megapixels = ?7, video_encoding = ?8, video_effort = ?9 \
             WHERE library_id = ?1",
            vec![
                id(photos.library_id.into_uuid()),
                Value::Text(fidelity_to_text(photos.default_fidelity).to_string()),
                grace_days(photos),
                Value::Integer(i64::from(photos.pregenerate_previews)),
                Value::Integer(i64::from(photos.encrypted)),
                Value::Text(saver_format_to_text(photos.saver_format).to_string()),
                opt_u32(photos.saver_max_megapixels),
                video_encoding(photos),
                Value::Text(photos.video_effort.as_str().into()),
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

/// Tests whether `?{user_param}` can see `library_id`. `photo_owner_id` must
/// be the owner's id from a left join on `photo_libraries` for that library.
pub(crate) fn visible_library_predicate(
    library_id: &str,
    photo_owner_id: &str,
    user_param: usize,
) -> String {
    format!(
        "CASE WHEN {photo_owner_id} IS NOT NULL THEN {photo_owner_id} = ?{user_param} \
         ELSE EXISTS (SELECT 1 FROM users u WHERE u.id = ?{user_param} AND u.is_admin = 1) \
             OR EXISTS (SELECT 1 FROM user_library_access ula \
                 WHERE ula.user_id = ?{user_param} AND ula.library_id = {library_id}) END"
    )
}

pub(crate) async fn visible_library_ids(
    conn: &Connection,
    user: UserId,
) -> StorageResult<Vec<LibraryId>> {
    let visible = visible_library_predicate("l.id", "pl.owner_id", 1);
    let mut rows = conn
        .query(
            &format!(
                "SELECT l.id FROM libraries l \
                 LEFT JOIN photo_libraries pl ON pl.library_id = l.id \
                 WHERE {visible} ORDER BY l.name, l.id"
            ),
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

pub(crate) async fn library_key(
    conn: &Connection,
    library: LibraryId,
) -> StorageResult<Option<Vec<u8>>> {
    let mut rows = conn
        .query(
            "SELECT wrapped_key FROM photo_libraries WHERE library_id = ?1",
            vec![id(library.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Err(StorageError::NotFound);
    };
    col_blob_opt(&row.get_value(0).map_err(map_turso)?)
}

pub(crate) async fn init_library_key(
    conn: &Connection,
    library: LibraryId,
    wrapped: &[u8],
    key_check: &[u8; 32],
) -> StorageResult<Vec<u8>> {
    conn.execute(
        "UPDATE photo_libraries SET wrapped_key = ?2, key_check = ?3 \
         WHERE library_id = ?1 AND wrapped_key IS NULL",
        vec![
            id(library.into_uuid()),
            Value::Blob(wrapped.to_vec()),
            Value::Blob(key_check.to_vec()),
        ],
    )
    .await
    .map_err(map_turso)?;
    library_key(conn, library)
        .await?
        .ok_or_else(|| StorageError::Backend("a set key read back empty".into()))
}

pub(crate) async fn key_in_use(conn: &Connection) -> StorageResult<bool> {
    let mut rows = conn
        .query(
            "SELECT EXISTS (SELECT 1 FROM photo_libraries WHERE wrapped_key IS NOT NULL) \
                 OR EXISTS (SELECT 1 FROM photo_locked_folders)",
            (),
        )
        .await
        .map_err(map_turso)?;
    let row = rows
        .next()
        .await
        .map_err(map_turso)?
        .ok_or(StorageError::NotFound)?;
    Ok(col_int(&row.get_value(0).map_err(map_turso)?)? != 0)
}

pub(crate) fn checksum_blob(hex_text: &str) -> StorageResult<Value> {
    let bytes = hex::decode(hex_text)
        .ok()
        .filter(|b| b.len() == 32)
        .ok_or_else(|| StorageError::InvalidInput("a checksum is 64 hex digits".into()))?;
    Ok(Value::Blob(bytes))
}

pub(crate) fn checksum_text(value: &Value) -> StorageResult<String> {
    Ok(hex::encode(col_blob(value)?))
}

pub(crate) fn opt_text(value: Option<String>) -> Value {
    value.map_or(Value::Null, Value::Text)
}

pub(crate) fn opt_time(value: Option<OffsetDateTime>) -> StorageResult<Value> {
    Ok(match value {
        Some(at) => Value::Text(dt_to_text(at)?),
        None => Value::Null,
    })
}

pub(crate) fn time_opt(value: &Value) -> StorageResult<Option<OffsetDateTime>> {
    col_text_opt(value)?.map(|t| text_to_dt(&t)).transpose()
}

pub(crate) async fn usage(conn: &Connection, library: LibraryId) -> StorageResult<PhotoUsage> {
    // A file counts exactly when it has no source: see `photo_files`.
    let mut rows = conn
        .query(
            "SELECT \
                 (SELECT COALESCE(SUM(m.size_bytes), 0) FROM photo_files f \
                     JOIN media_files m ON m.id = f.media_file_id \
                     JOIN photo_assets a ON a.work_id = f.work_id \
                     WHERE a.library_id = ?1 AND f.origin = 'upload'), \
                 (SELECT COALESCE(SUM(m.size_bytes), 0) FROM photo_files f \
                     JOIN media_files m ON m.id = f.media_file_id \
                     JOIN photo_assets a ON a.work_id = f.work_id \
                     WHERE a.library_id = ?1 AND f.origin <> 'upload' AND f.source_id IS NULL), \
                 (SELECT COALESCE(SUM(m.size_bytes), 0) FROM photo_files f \
                     JOIN media_files m ON m.id = f.media_file_id \
                     JOIN photo_assets a ON a.work_id = f.work_id \
                     WHERE a.library_id = ?1 AND f.source_id IS NULL \
                         AND a.trashed_at IS NOT NULL), \
                 (SELECT COALESCE(SUM(m.size_bytes), 0) FROM photo_files f \
                     JOIN media_files m ON m.id = f.media_file_id \
                     JOIN photo_assets a ON a.work_id = f.work_id \
                     WHERE a.library_id = ?1 AND f.source_id IS NOT NULL) \
                 + (SELECT COALESCE(SUM(d.size_bytes), 0) FROM photo_derivatives d \
                     JOIN photo_assets a ON a.work_id = d.work_id WHERE a.library_id = ?1) \
                 + (SELECT COALESCE(SUM(m.size_bytes), 0) FROM editions e \
                     JOIN media_files m ON m.edition_id = e.id \
                     JOIN photo_assets a ON a.work_id = e.work_id \
                     WHERE a.library_id = ?1 AND e.name = 'Edited'), \
                 (SELECT COALESCE(SUM(size_bytes), 0) FROM photo_uploads WHERE library_id = ?1) \
                 + (SELECT COALESCE(SUM(r.size_bytes), 0) FROM photo_import_archives r \
                     JOIN photo_imports i ON i.id = r.import_id \
                     WHERE i.library_id = ?1 AND i.state = 'receiving')",
            vec![id(library.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let row = rows
        .next()
        .await
        .map_err(map_turso)?
        .ok_or(StorageError::NotFound)?;
    let bytes = |index| -> StorageResult<u64> {
        let value = col_int(&row.get_value(index).map_err(map_turso)?)?;
        u64::try_from(value).map_err(|_| StorageError::Backend("negative size".into()))
    };
    let (original_bytes, optimized_bytes) = (bytes(0)?, bytes(1)?);
    Ok(PhotoUsage {
        stored_bytes: original_bytes + optimized_bytes,
        reserved_bytes: bytes(4)?,
        original_bytes,
        optimized_bytes,
        trash_bytes: bytes(2)?,
        derived_bytes: bytes(3)?,
    })
}

const UPLOAD_COLUMNS: &str = "id, library_id, file_name, size_bytes, checksum, device_asset_id, \
     fidelity, taken_at_hint, created_at, locked, restores, sealed";

fn upload_from_row(row: &Row) -> StorageResult<PhotoUpload> {
    let get = |index| row.get_value(index).map_err(map_turso);
    Ok(PhotoUpload {
        id: MediaFileId::from_uuid(blob_to_uuid(col_blob(&get(0)?)?)?),
        library_id: LibraryId::from_uuid(blob_to_uuid(col_blob(&get(1)?)?)?),
        file_name: col_text(&get(2)?)?.to_string(),
        size_bytes: u64::try_from(col_int(&get(3)?)?)
            .map_err(|_| StorageError::Backend("negative upload size".into()))?,
        checksum: checksum_text(&get(4)?)?,
        device_asset_id: col_text_opt(&get(5)?)?,
        fidelity: col_text_opt(&get(6)?)?
            .map(|f| text_to_fidelity(&f))
            .transpose()?,
        taken_at_hint: time_opt(&get(7)?)?,
        created_at: text_to_dt(col_text(&get(8)?)?)?,
        locked: col_int(&get(9)?)? != 0,
        restores: col_blob_opt(&get(10)?)?
            .map(|b| blob_to_uuid(b.as_slice()).map(WorkId::from_uuid))
            .transpose()?,
        sealed: col_int(&get(11)?)? != 0,
    })
}

async fn uploads_where(
    conn: &Connection,
    clause: &str,
    params: Vec<Value>,
) -> StorageResult<Vec<PhotoUpload>> {
    let mut rows = conn
        .query(
            &format!("SELECT {UPLOAD_COLUMNS} FROM photo_uploads WHERE {clause}"),
            params,
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(upload_from_row(&row)?);
    }
    Ok(out)
}

pub(crate) async fn get_upload(
    conn: &Connection,
    upload: MediaFileId,
) -> StorageResult<Option<PhotoUpload>> {
    Ok(uploads_where(conn, "id = ?1", vec![id(upload.into_uuid())])
        .await?
        .pop())
}

pub(crate) async fn stale_uploads(
    conn: &Connection,
    before: OffsetDateTime,
) -> StorageResult<Vec<PhotoUpload>> {
    uploads_where(
        conn,
        "created_at < ?1 ORDER BY created_at, id",
        vec![Value::Text(dt_to_text(before)?)],
    )
    .await
}

pub(crate) async fn delete_upload(
    conn: &Connection,
    upload: MediaFileId,
) -> StorageResult<Option<PhotoUpload>> {
    let found = get_upload(conn, upload).await?;
    if found.is_some() {
        conn.execute(
            "DELETE FROM photo_uploads WHERE id = ?1",
            vec![id(upload.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(found)
}

/// The asset holding content `checksum`, as itself or as one of its parts,
/// in the Locked Folder if `locked` and out of it otherwise. The two are
/// never matched across: outside the folder nothing may learn what's in it.
pub(crate) async fn asset_with_checksum(
    conn: &Connection,
    library: LibraryId,
    checksum: &str,
    locked: bool,
) -> StorageResult<Option<WorkId>> {
    let mut rows = conn
        .query(
            "SELECT work_id FROM photo_assets WHERE library_id = ?1 AND checksum = ?2 \
                 AND locked = ?3 \
             UNION ALL SELECT f.work_id FROM photo_files f \
                 JOIN photo_assets a ON a.work_id = f.work_id \
                 WHERE a.library_id = ?1 AND f.checksum = ?2 AND a.locked = ?3 \
             UNION ALL SELECT f.work_id FROM photo_files f \
                 JOIN photo_assets a ON a.work_id = f.work_id \
                 WHERE a.library_id = ?1 AND f.original_checksum = ?2 AND a.locked = ?3 \
             LIMIT 1",
            vec![
                id(library.into_uuid()),
                checksum_blob(checksum)?,
                Value::Integer(i64::from(locked)),
            ],
        )
        .await
        .map_err(map_turso)?;
    match rows.next().await.map_err(map_turso)? {
        Some(row) => Ok(Some(WorkId::from_uuid(blob_to_uuid(col_blob(
            &row.get_value(0).map_err(map_turso)?,
        )?)?))),
        None => Ok(None),
    }
}

/// Must run in a serial transaction: the quota check reads every reservation
/// before adding one.
pub(crate) async fn begin_upload(
    conn: &Connection,
    upload: &PhotoUpload,
    quota_bytes: Option<u64>,
) -> StorageResult<UploadStart> {
    let restores = crate::repo::photo_saver::restorable(conn, upload).await?;
    if restores.is_none() {
        // A Locked Folder upload of a photo out in the library finds it, for
        // the caller to move in; nothing outside the folder finds what's in.
        let found =
            match asset_with_checksum(conn, upload.library_id, &upload.checksum, upload.locked)
                .await?
            {
                None if upload.locked => {
                    asset_with_checksum(conn, upload.library_id, &upload.checksum, false).await?
                }
                found => found,
            };
        if let Some(work) = found {
            return Ok(UploadStart::Existing(work));
        }
    }
    let same = uploads_where(
        conn,
        "library_id = ?1 AND checksum = ?2 AND locked = ?3",
        vec![
            id(upload.library_id.into_uuid()),
            checksum_blob(&upload.checksum)?,
            Value::Integer(i64::from(upload.locked)),
        ],
    )
    .await?;
    if let Some(existing) = same.into_iter().next() {
        return Ok(UploadStart::Resume(existing));
    }
    let used = usage(conn, upload.library_id).await?.total();
    if let Some(quota) = quota_bytes
        && used.saturating_add(upload.size_bytes) > quota
    {
        return Ok(UploadStart::OverQuota {
            used_bytes: used,
            quota_bytes: quota,
        });
    }
    let size = i64::try_from(upload.size_bytes)
        .map_err(|_| StorageError::InvalidInput("upload too large".into()))?;
    conn.execute(
        &format!(
            "INSERT INTO photo_uploads ({UPLOAD_COLUMNS}) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)"
        ),
        vec![
            id(upload.id.into_uuid()),
            id(upload.library_id.into_uuid()),
            Value::Text(upload.file_name.clone()),
            Value::Integer(size),
            checksum_blob(&upload.checksum)?,
            opt_text(upload.device_asset_id.clone()),
            opt_text(upload.fidelity.map(|f| fidelity_to_text(f).to_string())),
            opt_time(upload.taken_at_hint)?,
            Value::Text(dt_to_text(upload.created_at)?),
            Value::Integer(i64::from(upload.locked)),
            restores.map_or(Value::Null, |work| id(work.into_uuid())),
            Value::Integer(i64::from(upload.sealed || upload.locked)),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(UploadStart::New(PhotoUpload {
        restores,
        sealed: upload.sealed || upload.locked,
        ..upload.clone()
    }))
}

pub(crate) const ASSET_COLUMNS: &str = "work_id, library_id, media, taken_at, taken_offset_min, latitude, \
     longitude, altitude, width, height, orientation, camera_make, camera_model, lens, has_motion, \
     has_gain_map, is_panorama, fidelity, original_discard_at, checksum, device_asset_id, \
     favorite, archived, trashed_at, taken_month, thumbhash, locked, fidelity_override, \
     fidelity_hint, content_id, burst_id, burst_pick, file_stem, is_animated, parts_unread";

/// [`ASSET_COLUMNS`] as read, with what's worked out from other rows: the
/// owner the library gives it, whether the original is kept, and how many
/// frames a burst's cover stands for. Read from `photo_assets` unaliased.
pub(crate) fn asset_select() -> String {
    format!(
        "{ASSET_COLUMNS}, \
         (SELECT owner_id FROM photo_libraries WHERE library_id = photo_assets.library_id), \
         EXISTS (SELECT 1 FROM photo_files f WHERE f.work_id = photo_assets.work_id \
             AND f.role = 'primary' AND f.origin = 'upload'), \
         CASE WHEN burst_id IS NULL THEN 0 ELSE \
             (SELECT COUNT(*) FROM works c WHERE c.parent_id = photo_assets.work_id) END"
    )
}

fn media_to_text(media: PhotoMedia) -> &'static str {
    match media {
        PhotoMedia::Still => "still",
        PhotoMedia::Video => "video",
    }
}

fn text_to_media(text: &str) -> StorageResult<PhotoMedia> {
    match text {
        "still" => Ok(PhotoMedia::Still),
        "video" => Ok(PhotoMedia::Video),
        other => Err(StorageError::Backend(
            format!("unknown photo media: {other}").into(),
        )),
    }
}

pub(crate) fn opt_u32(value: Option<u32>) -> Value {
    value.map_or(Value::Null, |v| Value::Integer(i64::from(v)))
}

pub(crate) fn opt_real(value: Option<f64>) -> Value {
    value.map_or(Value::Null, Value::Real)
}

fn real_opt(value: &Value) -> StorageResult<Option<f64>> {
    Ok(match value {
        Value::Null => None,
        Value::Real(v) => Some(*v),
        Value::Integer(v) => Some(*v as f64),
        _ => return Err(StorageError::Backend("expected a number".into())),
    })
}

pub(crate) fn u32_opt(value: &Value) -> StorageResult<Option<u32>> {
    col_int_opt(value)?
        .map(|v| u32::try_from(v).map_err(|_| StorageError::Backend("out of range".into())))
        .transpose()
}

pub(crate) fn asset_from_row(row: &Row) -> StorageResult<PhotoAsset> {
    let get = |index| row.get_value(index).map_err(map_turso);
    let latitude = real_opt(&get(5)?)?;
    let longitude = real_opt(&get(6)?)?;
    let altitude = real_opt(&get(7)?)?;
    Ok(PhotoAsset {
        work_id: WorkId::from_uuid(blob_to_uuid(col_blob(&get(0)?)?)?),
        library_id: LibraryId::from_uuid(blob_to_uuid(col_blob(&get(1)?)?)?),
        owner_id: UserId::from_uuid(blob_to_uuid(col_blob(&get(35)?)?)?),
        media: text_to_media(col_text(&get(2)?)?)?,
        taken_at: text_to_dt(col_text(&get(3)?)?)?,
        taken_offset_minutes: col_int_opt(&get(4)?)?
            .map(|v| i32::try_from(v).map_err(|_| StorageError::Backend("bad offset".into())))
            .transpose()?,
        location: latitude
            .zip(longitude)
            .map(|(latitude, longitude)| PhotoLocation {
                latitude,
                longitude,
                altitude,
            }),
        width: u32_opt(&get(8)?)?,
        height: u32_opt(&get(9)?)?,
        orientation: u8::try_from(col_int(&get(10)?)?).unwrap_or(1),
        camera_make: col_text_opt(&get(11)?)?,
        camera_model: col_text_opt(&get(12)?)?,
        lens: col_text_opt(&get(13)?)?,
        has_motion: col_int(&get(14)?)? != 0,
        has_gain_map: col_int(&get(15)?)? != 0,
        is_panorama: col_int(&get(16)?)? != 0,
        fidelity: text_to_fidelity(col_text(&get(17)?)?)?,
        original_discard_at: time_opt(&get(18)?)?,
        checksum: checksum_text(&get(19)?)?,
        device_asset_id: col_text_opt(&get(20)?)?,
        favorite: col_int(&get(21)?)? != 0,
        archived: col_int(&get(22)?)? != 0,
        trashed_at: time_opt(&get(23)?)?,
        taken_month: col_text(&get(24)?)?.to_string(),
        thumbhash: col_blob_opt(&get(25)?)?,
        locked: col_int(&get(26)?)? != 0,
        fidelity_override: col_text_opt(&get(27)?)?
            .map(|f| text_to_fidelity(&f))
            .transpose()?,
        fidelity_hint: col_text_opt(&get(28)?)?
            .map(|f| text_to_fidelity(&f))
            .transpose()?,
        content_id: col_text_opt(&get(29)?)?,
        burst_id: col_text_opt(&get(30)?)?,
        burst_pick: col_int(&get(31)?)? != 0,
        file_stem: col_text_opt(&get(32)?)?,
        is_animated: col_int(&get(33)?)? != 0,
        parts_unread: col_int(&get(34)?)? != 0,
        edit: None,
        has_original: col_int(&get(36)?)? != 0,
        burst_count: match u32::try_from(col_int(&get(37)?)?).unwrap_or_default() {
            0 => 0,
            children => children + 1,
        },
    })
}

async fn insert_asset(conn: &Connection, asset: &PhotoAsset) -> StorageResult<()> {
    let location = asset.location;
    conn.execute(
        &format!(
            "INSERT INTO photo_assets ({ASSET_COLUMNS}) VALUES \
             (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, \
              ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31, ?32, ?33, ?34, ?35)"
        ),
        vec![
            id(asset.work_id.into_uuid()),
            id(asset.library_id.into_uuid()),
            Value::Text(media_to_text(asset.media).to_string()),
            Value::Text(dt_to_text(asset.taken_at)?),
            asset
                .taken_offset_minutes
                .map_or(Value::Null, |m| Value::Integer(i64::from(m))),
            opt_real(location.map(|l| l.latitude)),
            opt_real(location.map(|l| l.longitude)),
            opt_real(location.and_then(|l| l.altitude)),
            opt_u32(asset.width),
            opt_u32(asset.height),
            Value::Integer(i64::from(asset.orientation)),
            opt_text(asset.camera_make.clone()),
            opt_text(asset.camera_model.clone()),
            opt_text(asset.lens.clone()),
            Value::Integer(i64::from(asset.has_motion)),
            Value::Integer(i64::from(asset.has_gain_map)),
            Value::Integer(i64::from(asset.is_panorama)),
            Value::Text(fidelity_to_text(asset.fidelity).to_string()),
            opt_time(asset.original_discard_at)?,
            checksum_blob(&asset.checksum)?,
            opt_text(asset.device_asset_id.clone()),
            Value::Integer(i64::from(asset.favorite)),
            Value::Integer(i64::from(asset.archived)),
            opt_time(asset.trashed_at)?,
            Value::Text(asset.taken_month.clone()),
            asset.thumbhash.clone().map_or(Value::Null, Value::Blob),
            Value::Integer(i64::from(asset.locked)),
            opt_text(
                asset
                    .fidelity_override
                    .map(|f| fidelity_to_text(f).to_string()),
            ),
            opt_text(asset.fidelity_hint.map(|f| fidelity_to_text(f).to_string())),
            opt_text(asset.content_id.clone()),
            opt_text(asset.burst_id.clone()),
            Value::Integer(i64::from(asset.burst_pick)),
            opt_text(asset.file_stem.clone()),
            Value::Integer(i64::from(asset.is_animated)),
            Value::Integer(i64::from(asset.parts_unread)),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

/// Must run in a serial transaction: it checks the library hasn't got the
/// content meanwhile before writing, and pairs it with what's there.
pub(crate) async fn commit_upload(
    conn: &Connection,
    upload: MediaFileId,
    new: &NewPhotoAsset,
) -> StorageResult<PhotoCommit> {
    let Some(pending) = get_upload(conn, upload).await? else {
        return Err(StorageError::NotFound);
    };
    if new.media_file.id != upload
        || new.asset.library_id != pending.library_id
        || new.work.library_id != pending.library_id
        || new.asset.work_id != new.work.id
        || new.asset.checksum != pending.checksum
    {
        return Err(StorageError::InvalidInput(
            "an asset must be the upload it's made from".into(),
        ));
    }
    if asset_with_checksum(
        conn,
        new.asset.library_id,
        &new.asset.checksum,
        pending.locked,
    )
    .await?
    .is_some()
    {
        return Err(StorageError::Conflict(
            "the library already has this photo".into(),
        ));
    }
    conn.execute(
        "DELETE FROM photo_uploads WHERE id = ?1",
        vec![id(upload.into_uuid())],
    )
    .await
    .map_err(map_turso)?;
    if let Some(commit) = crate::repo::photo_saver::attach_to_partner(conn, new).await? {
        return Ok(commit);
    }
    crate::repo::works::upsert(conn, &new.work).await?;
    crate::repo::editions::upsert(conn, &new.edition).await?;
    crate::repo::media_files::upsert(conn, &new.media_file).await?;
    insert_asset(conn, &new.asset).await?;
    crate::repo::photo_saver::insert_upload_file(conn, new).await?;
    crate::repo::photo_saver::refresh_fidelity(
        conn,
        new.asset.library_id,
        Some(&[new.asset.work_id]),
        new.asset.original_discard_at,
    )
    .await?;
    let absorbed = crate::repo::photo_saver::absorb_partners(conn, new).await?;
    crate::repo::photo_saver::regroup_burst(conn, &new.asset).await?;
    Ok(PhotoCommit::Landed {
        work: new.asset.work_id,
        absorbed,
    })
}

pub(crate) async fn get_asset(
    conn: &Connection,
    work: WorkId,
) -> StorageResult<Option<PhotoAsset>> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT {} FROM photo_assets WHERE work_id = ?1",
                asset_select()
            ),
            vec![id(work.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    let mut assets = vec![asset_from_row(&row)?];
    drop(rows);
    crate::repo::photo_edits::attach(conn, &mut assets).await?;
    Ok(assets.pop())
}

pub(crate) async fn checksums_present(
    conn: &Connection,
    library: LibraryId,
    checksums: &[String],
    locked: bool,
    restore: bool,
) -> StorageResult<Vec<String>> {
    // Restoring needs leave to keep originals, as beginning the upload does.
    let restoring = restore && {
        let owner = get_library(conn, library)
            .await?
            .ok_or(StorageError::NotFound)?
            .owner_id;
        get_policy(conn, owner)
            .await?
            .unwrap_or_else(|| PhotoPolicy::default_for(owner))
            .allow_original
    };
    let mut present = Vec::new();
    // One bounded query per chunk keeps the parameter count small.
    for chunk in checksums.chunks(200) {
        let placeholders = (4..chunk.len() + 4)
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let mut params = vec![
            id(library.into_uuid()),
            Value::Integer(i64::from(locked)),
            Value::Integer(i64::from(restoring)),
        ];
        for checksum in chunk {
            params.push(checksum_blob(checksum)?);
        }
        // A discarded upload is had through its copy, unless it's the
        // asset's own original, which sending again brings back: a discarded
        // Live Photo clip has nothing to come back as.
        let mut rows = conn
            .query(
                &format!(
                    "SELECT checksum FROM photo_assets WHERE library_id = ?1 AND locked = ?2 \
                         AND checksum IN ({placeholders}) \
                         AND (?3 = 0 OR EXISTS (SELECT 1 FROM photo_files o \
                             WHERE o.work_id = photo_assets.work_id AND o.role = 'primary' \
                                 AND o.origin = 'upload')) \
                     UNION SELECT f.checksum FROM photo_files f \
                         JOIN photo_assets a ON a.work_id = f.work_id \
                         WHERE a.library_id = ?1 AND a.locked = ?2 \
                             AND f.checksum IN ({placeholders}) \
                     UNION SELECT f.original_checksum FROM photo_files f \
                         JOIN photo_assets a ON a.work_id = f.work_id \
                         WHERE a.library_id = ?1 AND a.locked = ?2 \
                             AND f.original_checksum IN ({placeholders}) \
                             AND (?3 = 0 OR f.original_checksum <> a.checksum)"
                ),
                params,
            )
            .await
            .map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            present.push(checksum_text(&row.get_value(0).map_err(map_turso)?)?);
        }
    }
    Ok(present)
}

pub(crate) fn derivative_kind_to_text(kind: PhotoDerivativeKind) -> &'static str {
    match kind {
        PhotoDerivativeKind::Thumb => "thumb",
        PhotoDerivativeKind::Preview => "preview",
        PhotoDerivativeKind::EditedThumb => "edited-thumb",
        PhotoDerivativeKind::EditedPreview => "edited-preview",
    }
}

fn format_to_text(format: PhotoImageFormat) -> &'static str {
    match format {
        PhotoImageFormat::Avif => "avif",
        PhotoImageFormat::Jpeg => "jpeg",
    }
}

pub(crate) async fn original_file(
    conn: &Connection,
    work: WorkId,
) -> StorageResult<Option<MediaFile>> {
    let mut rows = conn
        .query(
            "SELECT media_file_id FROM photo_files \
             WHERE work_id = ?1 AND role = 'primary' AND origin = 'upload' LIMIT 1",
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

pub(crate) async fn assets_where(
    conn: &Connection,
    clause: &str,
    params: Vec<Value>,
) -> StorageResult<Vec<PhotoAsset>> {
    let mut rows = conn
        .query(
            &format!("SELECT {} FROM photo_assets WHERE {clause}", asset_select()),
            params,
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(asset_from_row(&row)?);
    }
    drop(rows);
    crate::repo::photo_edits::attach(conn, &mut out).await?;
    Ok(out)
}

pub(crate) async fn assets_to_derive(
    conn: &Connection,
    limit: u32,
) -> StorageResult<Vec<PhotoAsset>> {
    assets_where(
        conn,
        "derived = 0 AND locked = 0 ORDER BY work_id DESC LIMIT ?1",
        vec![Value::Integer(i64::from(limit.max(1)))],
    )
    .await
}

pub(crate) async fn record_derivation(
    conn: &Connection,
    work: WorkId,
    derivation: &Derivation,
) -> StorageResult<()> {
    let work_value = id(work.into_uuid());
    let (state, thumbhash) = match derivation {
        Derivation::Made { thumbhash, .. } => (1, Value::Blob(thumbhash.clone())),
        Derivation::Unreadable => (2, Value::Null),
    };
    let changed = conn
        .execute(
            "UPDATE photo_assets SET derived = ?2, thumbhash = ?3 WHERE work_id = ?1",
            vec![work_value.clone(), Value::Integer(state), thumbhash],
        )
        .await
        .map_err(map_turso)?;
    if changed == 0 {
        return Err(StorageError::NotFound);
    }
    if let Derivation::Made {
        derivatives,
        extracted,
        size,
        ..
    } = derivation
    {
        if let Some((width, height)) = size {
            conn.execute(
                "UPDATE photo_assets SET width = ?2, height = ?3 \
                 WHERE work_id = ?1 AND width IS NULL",
                vec![
                    work_value,
                    Value::Integer(i64::from(*width)),
                    Value::Integer(i64::from(*height)),
                ],
            )
            .await
            .map_err(map_turso)?;
        }
        for derivative in derivatives {
            upsert_derivative(conn, derivative).await?;
        }
        for file in extracted {
            crate::repo::photo_saver::add_file(conn, file).await?;
        }
        // A clip cut out after the asset's copies were made still needs one
        // a browser plays.
        if extracted.iter().any(|f| f.role == PhotoFileRole::Motion) {
            conn.execute(
                "UPDATE photo_assets SET optimized = 0 WHERE work_id = ?1",
                vec![id(work.into_uuid())],
            )
            .await
            .map_err(map_turso)?;
        }
    }
    Ok(())
}

pub(crate) async fn upsert_derivative(
    conn: &Connection,
    derivative: &PhotoDerivative,
) -> StorageResult<()> {
    // Every picture is sealed at a path of its own, so the one it replaces
    // goes, as any other file nothing refers to does.
    if let Some(old) =
        self::derivative(conn, derivative.work_id, derivative.kind, derivative.format).await?
        && old.path != derivative.path
    {
        super::photo_locked::queue_file_removals(conn, &[old.path]).await?;
    }
    conn.execute(
        "INSERT INTO photo_derivatives (work_id, kind, format, path, width, height, size_bytes) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
         ON CONFLICT(work_id, kind, format) DO UPDATE SET path = excluded.path, \
             width = excluded.width, height = excluded.height, size_bytes = excluded.size_bytes",
        vec![
            id(derivative.work_id.into_uuid()),
            Value::Text(derivative_kind_to_text(derivative.kind).to_string()),
            Value::Text(format_to_text(derivative.format).to_string()),
            Value::Text(derivative.path.clone()),
            Value::Integer(i64::from(derivative.width)),
            Value::Integer(i64::from(derivative.height)),
            Value::Integer(
                i64::try_from(derivative.size_bytes)
                    .map_err(|_| StorageError::InvalidInput("derivative too large".into()))?,
            ),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

/// Every picture made from `work`.
pub(crate) async fn derivatives_of(
    conn: &Connection,
    work: WorkId,
) -> StorageResult<Vec<PhotoDerivative>> {
    let mut rows = conn
        .query(
            "SELECT kind, format FROM photo_derivatives WHERE work_id = ?1 ORDER BY kind, format",
            vec![id(work.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let mut wanted = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let kind =
            super::photo_locked::text_to_kind(col_text(&row.get_value(0).map_err(map_turso)?)?)?;
        let format = text_to_format(col_text(&row.get_value(1).map_err(map_turso)?)?)?;
        wanted.push((kind, format));
    }
    drop(rows);
    let mut out = Vec::with_capacity(wanted.len());
    for (kind, format) in wanted {
        out.extend(derivative(conn, work, kind, format).await?);
    }
    Ok(out)
}

fn text_to_format(text: &str) -> StorageResult<PhotoImageFormat> {
    match text {
        "avif" => Ok(PhotoImageFormat::Avif),
        "jpeg" => Ok(PhotoImageFormat::Jpeg),
        other => Err(StorageError::Backend(
            format!("unknown picture format: {other}").into(),
        )),
    }
}

pub(crate) async fn derivative(
    conn: &Connection,
    work: WorkId,
    kind: PhotoDerivativeKind,
    format: PhotoImageFormat,
) -> StorageResult<Option<PhotoDerivative>> {
    let mut rows = conn
        .query(
            "SELECT path, width, height, size_bytes FROM photo_derivatives \
             WHERE work_id = ?1 AND kind = ?2 AND format = ?3",
            vec![
                id(work.into_uuid()),
                Value::Text(derivative_kind_to_text(kind).to_string()),
                Value::Text(format_to_text(format).to_string()),
            ],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    let get = |index| row.get_value(index).map_err(map_turso);
    let number = |value: Value| -> StorageResult<i64> { col_int(&value) };
    Ok(Some(PhotoDerivative {
        work_id: work,
        kind,
        format,
        path: col_text(&get(0)?)?.to_string(),
        width: u32::try_from(number(get(1)?)?).unwrap_or_default(),
        height: u32::try_from(number(get(2)?)?).unwrap_or_default(),
        size_bytes: u64::try_from(number(get(3)?)?).unwrap_or_default(),
    }))
}
