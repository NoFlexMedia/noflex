// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{LibraryId, MediaFileId, UserId, WorkId};
use noflex_storage::{
    domain::{Library, MediaFile},
    error::{StorageError, StorageResult},
    photos::{
        Derivation, NewPhotoAsset, PhotoAsset, PhotoDerivative, PhotoDerivativeKind, PhotoFidelity,
        PhotoLibrary, PhotoLocation, PhotoMedia, PhotoMonth, PhotoPolicy, PhotoUpload, PhotoUsage,
        UploadStart,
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

const LIBRARY_COLUMNS: &str =
    "library_id, owner_id, default_fidelity, original_grace_days, pregenerate_previews, created_at";

pub(crate) fn id(uuid: uuid::Uuid) -> Value {
    Value::Blob(uuid_to_blob(uuid))
}

fn fidelity_to_text(fidelity: PhotoFidelity) -> &'static str {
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
) -> StorageResult<Vec<u8>> {
    conn.execute(
        "UPDATE photo_libraries SET wrapped_key = ?2 \
         WHERE library_id = ?1 AND wrapped_key IS NULL",
        vec![id(library.into_uuid()), Value::Blob(wrapped.to_vec())],
    )
    .await
    .map_err(map_turso)?;
    library_key(conn, library)
        .await?
        .ok_or_else(|| StorageError::Backend("a set key read back empty".into()))
}

pub(crate) async fn any_library_key(conn: &Connection) -> StorageResult<bool> {
    let mut rows = conn
        .query(
            "SELECT EXISTS (SELECT 1 FROM photo_libraries WHERE wrapped_key IS NOT NULL)",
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

fn checksum_blob(hex_text: &str) -> StorageResult<Value> {
    let bytes = hex::decode(hex_text)
        .ok()
        .filter(|b| b.len() == 32)
        .ok_or_else(|| StorageError::InvalidInput("a checksum is 64 hex digits".into()))?;
    Ok(Value::Blob(bytes))
}

fn checksum_text(value: &Value) -> StorageResult<String> {
    Ok(hex::encode(col_blob(value)?))
}

fn opt_text(value: Option<String>) -> Value {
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
    let mut rows = conn
        .query(
            "SELECT \
                 (SELECT COALESCE(SUM(m.size_bytes), 0) FROM works w \
                     JOIN editions e ON e.work_id = w.id \
                     JOIN media_files m ON m.edition_id = e.id \
                     WHERE w.library_id = ?1), \
                 (SELECT COALESCE(SUM(size_bytes), 0) FROM photo_uploads WHERE library_id = ?1)",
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
    Ok(PhotoUsage {
        stored_bytes: bytes(0)?,
        reserved_bytes: bytes(1)?,
    })
}

const UPLOAD_COLUMNS: &str = "id, library_id, file_name, size_bytes, checksum, device_asset_id, \
     fidelity, taken_at_hint, created_at, locked";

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

async fn asset_with_checksum(
    conn: &Connection,
    library: LibraryId,
    checksum: &str,
) -> StorageResult<Option<WorkId>> {
    let mut rows = conn
        .query(
            "SELECT work_id FROM photo_assets WHERE library_id = ?1 AND checksum = ?2",
            vec![id(library.into_uuid()), checksum_blob(checksum)?],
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
    if let Some(work) = asset_with_checksum(conn, upload.library_id, &upload.checksum).await? {
        return Ok(UploadStart::Existing(work));
    }
    let same = uploads_where(
        conn,
        "library_id = ?1 AND checksum = ?2",
        vec![
            id(upload.library_id.into_uuid()),
            checksum_blob(&upload.checksum)?,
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
            "INSERT INTO photo_uploads ({UPLOAD_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"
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
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(UploadStart::New(upload.clone()))
}

const ASSET_COLUMNS: &str = "work_id, library_id, media, taken_at, taken_offset_min, latitude, \
     longitude, altitude, width, height, orientation, camera_make, camera_model, lens, has_motion, \
     has_gain_map, is_panorama, fidelity, original_discard_at, checksum, device_asset_id, \
     favorite, archived, trashed_at, taken_month, thumbhash, locked";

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

fn opt_u32(value: Option<u32>) -> Value {
    value.map_or(Value::Null, |v| Value::Integer(i64::from(v)))
}

fn opt_real(value: Option<f64>) -> Value {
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

fn u32_opt(value: &Value) -> StorageResult<Option<u32>> {
    col_int_opt(value)?
        .map(|v| u32::try_from(v).map_err(|_| StorageError::Backend("out of range".into())))
        .transpose()
}

fn asset_from_row(row: &Row) -> StorageResult<PhotoAsset> {
    let get = |index| row.get_value(index).map_err(map_turso);
    let latitude = real_opt(&get(5)?)?;
    let longitude = real_opt(&get(6)?)?;
    let altitude = real_opt(&get(7)?)?;
    Ok(PhotoAsset {
        work_id: WorkId::from_uuid(blob_to_uuid(col_blob(&get(0)?)?)?),
        library_id: LibraryId::from_uuid(blob_to_uuid(col_blob(&get(1)?)?)?),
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
    })
}

async fn insert_asset(conn: &Connection, asset: &PhotoAsset) -> StorageResult<()> {
    let location = asset.location;
    conn.execute(
        &format!(
            "INSERT INTO photo_assets ({ASSET_COLUMNS}) VALUES \
             (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, \
              ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27)"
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
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

/// Must run in a serial transaction: it checks the library hasn't got the
/// content meanwhile before writing.
pub(crate) async fn commit_upload(
    conn: &Connection,
    upload: MediaFileId,
    new: &NewPhotoAsset,
) -> StorageResult<()> {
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
    if asset_with_checksum(conn, new.asset.library_id, &new.asset.checksum)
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
    crate::repo::works::upsert(conn, &new.work).await?;
    crate::repo::editions::upsert(conn, &new.edition).await?;
    crate::repo::media_files::upsert(conn, &new.media_file).await?;
    insert_asset(conn, &new.asset).await
}

pub(crate) async fn get_asset(
    conn: &Connection,
    work: WorkId,
) -> StorageResult<Option<PhotoAsset>> {
    let mut rows = conn
        .query(
            &format!("SELECT {ASSET_COLUMNS} FROM photo_assets WHERE work_id = ?1"),
            vec![id(work.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    match rows.next().await.map_err(map_turso)? {
        Some(row) => Ok(Some(asset_from_row(&row)?)),
        None => Ok(None),
    }
}

pub(crate) async fn checksums_present(
    conn: &Connection,
    library: LibraryId,
    checksums: &[String],
) -> StorageResult<Vec<String>> {
    let mut present = Vec::new();
    // One bounded query per chunk keeps the parameter count small.
    for chunk in checksums.chunks(200) {
        let placeholders = (2..chunk.len() + 2)
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let mut params = vec![id(library.into_uuid())];
        for checksum in chunk {
            params.push(checksum_blob(checksum)?);
        }
        let mut rows = conn
            .query(
                &format!(
                    "SELECT checksum FROM photo_assets WHERE library_id = ?1 AND locked = 0 \
                     AND checksum IN ({placeholders})"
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
    }
}

pub(crate) async fn original_file(
    conn: &Connection,
    work: WorkId,
) -> StorageResult<Option<MediaFile>> {
    let mut rows = conn
        .query(
            "SELECT m.id FROM editions e JOIN media_files m ON m.edition_id = e.id \
             WHERE e.work_id = ?1 AND e.name = 'Original' ORDER BY m.part_index LIMIT 1",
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
            &format!("SELECT {ASSET_COLUMNS} FROM photo_assets WHERE {clause}"),
            params,
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(asset_from_row(&row)?);
    }
    Ok(out)
}

pub(crate) async fn assets_to_derive(
    conn: &Connection,
    limit: u32,
) -> StorageResult<Vec<PhotoAsset>> {
    assets_where(
        conn,
        "derived = 0 AND media = 'still' AND locked = 0 ORDER BY taken_at DESC LIMIT ?1",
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
            vec![work_value, Value::Integer(state), thumbhash],
        )
        .await
        .map_err(map_turso)?;
    if changed == 0 {
        return Err(StorageError::NotFound);
    }
    if let Derivation::Made { derivatives, .. } = derivation {
        for derivative in derivatives {
            conn.execute(
                "INSERT INTO photo_derivatives (media_file_id, kind, path, width, height, size_bytes) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
                 ON CONFLICT(media_file_id, kind) DO UPDATE SET path = excluded.path, \
                     width = excluded.width, height = excluded.height, size_bytes = excluded.size_bytes",
                vec![
                    id(derivative.media_file_id.into_uuid()),
                    Value::Text(derivative_kind_to_text(derivative.kind).to_string()),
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
        }
    }
    Ok(())
}

pub(crate) async fn derivative(
    conn: &Connection,
    media_file: MediaFileId,
    kind: PhotoDerivativeKind,
) -> StorageResult<Option<PhotoDerivative>> {
    let mut rows = conn
        .query(
            "SELECT path, width, height, size_bytes FROM photo_derivatives \
             WHERE media_file_id = ?1 AND kind = ?2",
            vec![
                id(media_file.into_uuid()),
                Value::Text(derivative_kind_to_text(kind).to_string()),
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
        media_file_id: media_file,
        kind,
        path: col_text(&get(0)?)?.to_string(),
        width: u32::try_from(number(get(1)?)?).unwrap_or_default(),
        height: u32::try_from(number(get(2)?)?).unwrap_or_default(),
        size_bytes: u64::try_from(number(get(3)?)?).unwrap_or_default(),
    }))
}

/// On the timeline: neither archived, trashed nor locked.
const ON_TIMELINE: &str = "library_id = ?1 AND archived = 0 AND trashed_at IS NULL AND locked = 0";

pub(crate) async fn months(
    conn: &Connection,
    library: LibraryId,
) -> StorageResult<Vec<PhotoMonth>> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT taken_month, COUNT(*) FROM photo_assets WHERE {ON_TIMELINE} \
                 GROUP BY taken_month ORDER BY taken_month DESC"
            ),
            vec![id(library.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(PhotoMonth {
            month: col_text(&row.get_value(0).map_err(map_turso)?)?.to_string(),
            count: u32::try_from(col_int(&row.get_value(1).map_err(map_turso)?)?)
                .unwrap_or(u32::MAX),
        });
    }
    Ok(out)
}

pub(crate) async fn month_assets(
    conn: &Connection,
    library: LibraryId,
    month: &str,
) -> StorageResult<Vec<PhotoAsset>> {
    assets_where(
        conn,
        &format!("{ON_TIMELINE} AND taken_month = ?2 ORDER BY taken_at DESC, work_id DESC"),
        vec![id(library.into_uuid()), Value::Text(month.to_string())],
    )
    .await
}
