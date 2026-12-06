// SPDX-License-Identifier: AGPL-3.0-only

//! The storage saver and multi-frame captures: the files each photo is kept
//! as, how it's kept, discarding originals, and putting together captures
//! that arrive as separate uploads.

use noflex_core::{EditionId, LibraryId, MediaFileId, WorkId};
use noflex_storage::{
    domain::MediaFile,
    error::{StorageError, StorageResult},
    photo_saver::{
        Optimization, PhotoCommit, PhotoFile, PhotoFileOrigin, PhotoFileRole, PhotoKeptReason,
    },
    photos::{NewPhotoAsset, PhotoAsset, PhotoFidelity, PhotoMedia, PhotoPolicy, PhotoUpload},
};
use time::OffsetDateTime;
use turso::{Connection, Row, Value};

use crate::{
    convert::{blob_to_uuid, col_blob, col_blob_opt, col_int, col_text, dt_to_text},
    error::map_turso,
    repo::photos::{
        assets_where, checksum_blob, checksum_text, fidelity_to_text, id, opt_text, opt_u32,
        u32_opt,
    },
};

/// How far apart a RAW and its JPEG can have been taken and still be one
/// shot, in seconds.
const RAW_PAIR_SECONDS: i64 = 2;

const RAW_MIMES: [&str; 2] = ["image/x-raw", "image/x-adobe-dng"];

fn role_to_text(role: PhotoFileRole) -> &'static str {
    match role {
        PhotoFileRole::Primary => "primary",
        PhotoFileRole::Motion => "motion",
        PhotoFileRole::Frame => "frame",
        PhotoFileRole::Raw => "raw",
    }
}

fn text_to_role(text: &str) -> StorageResult<PhotoFileRole> {
    Ok(match text {
        "primary" => PhotoFileRole::Primary,
        "motion" => PhotoFileRole::Motion,
        "frame" => PhotoFileRole::Frame,
        "raw" => PhotoFileRole::Raw,
        other => {
            return Err(StorageError::Backend(
                format!("unknown file role: {other}").into(),
            ));
        }
    })
}

fn origin_to_text(origin: PhotoFileOrigin) -> &'static str {
    match origin {
        PhotoFileOrigin::Upload => "upload",
        PhotoFileOrigin::Optimized => "optimized",
        PhotoFileOrigin::Extracted => "extracted",
    }
}

fn text_to_origin(text: &str) -> StorageResult<PhotoFileOrigin> {
    Ok(match text {
        "upload" => PhotoFileOrigin::Upload,
        "optimized" => PhotoFileOrigin::Optimized,
        "extracted" => PhotoFileOrigin::Extracted,
        other => {
            return Err(StorageError::Backend(
                format!("unknown file origin: {other}").into(),
            ));
        }
    })
}

fn work_from(value: &Value) -> StorageResult<WorkId> {
    Ok(WorkId::from_uuid(blob_to_uuid(col_blob(value)?)?))
}

fn media_from(value: &Value) -> StorageResult<MediaFileId> {
    Ok(MediaFileId::from_uuid(blob_to_uuid(col_blob(value)?)?))
}

const FILE_COLUMNS: &str = "f.media_file_id, f.work_id, f.role, f.origin, f.source_id, f.mime, \
     f.width, f.height, m.size_bytes, m.path, f.checksum, f.verified";

fn file_from_row(row: &Row) -> StorageResult<PhotoFile> {
    let get = |index| row.get_value(index).map_err(map_turso);
    let checksum = get(10)?;
    Ok(PhotoFile {
        media_file_id: media_from(&get(0)?)?,
        work_id: work_from(&get(1)?)?,
        role: text_to_role(col_text(&get(2)?)?)?,
        origin: text_to_origin(col_text(&get(3)?)?)?,
        source_id: col_blob_opt(&get(4)?)?
            .map(|b| blob_to_uuid(b.as_slice()).map(MediaFileId::from_uuid))
            .transpose()?,
        mime: col_text(&get(5)?)?.to_string(),
        width: u32_opt(&get(6)?)?,
        height: u32_opt(&get(7)?)?,
        size_bytes: u64::try_from(col_int(&get(8)?)?).unwrap_or_default(),
        path: col_text(&get(9)?)?.to_string(),
        checksum: match checksum {
            Value::Null => None,
            ref value => Some(checksum_text(value)?),
        },
        verified: col_int(&get(11)?)? != 0,
    })
}

async fn files_where(
    conn: &Connection,
    clause: &str,
    params: Vec<Value>,
) -> StorageResult<Vec<PhotoFile>> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT {FILE_COLUMNS} FROM photo_files f \
                 JOIN media_files m ON m.id = f.media_file_id WHERE {clause}"
            ),
            params,
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(file_from_row(&row)?);
    }
    Ok(out)
}

pub(crate) async fn files(conn: &Connection, work: WorkId) -> StorageResult<Vec<PhotoFile>> {
    files_where(
        conn,
        "f.work_id = ?1 ORDER BY CASE f.role WHEN 'primary' THEN 0 WHEN 'motion' THEN 1 \
             WHEN 'raw' THEN 2 ELSE 3 END, \
             CASE f.origin WHEN 'upload' THEN 0 WHEN 'optimized' THEN 1 ELSE 2 END, \
             f.media_file_id",
        vec![id(work.into_uuid())],
    )
    .await
}

/// The edition a photo's files go under: its original's.
async fn edition_of(conn: &Connection, work: WorkId) -> StorageResult<EditionId> {
    let mut rows = conn
        .query(
            "SELECT id FROM editions WHERE work_id = ?1 \
             ORDER BY name = 'Original' DESC, id LIMIT 1",
            vec![id(work.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let row = rows
        .next()
        .await
        .map_err(map_turso)?
        .ok_or(StorageError::NotFound)?;
    Ok(EditionId::from_uuid(blob_to_uuid(col_blob(
        &row.get_value(0).map_err(map_turso)?,
    )?)?))
}

async fn insert_file_row(conn: &Connection, file: &PhotoFile) -> StorageResult<()> {
    conn.execute(
        "INSERT INTO photo_files (media_file_id, work_id, role, origin, source_id, mime, width, \
             height, checksum, verified) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        vec![
            id(file.media_file_id.into_uuid()),
            id(file.work_id.into_uuid()),
            Value::Text(role_to_text(file.role).to_string()),
            Value::Text(origin_to_text(file.origin).to_string()),
            file.source_id.map_or(Value::Null, |s| id(s.into_uuid())),
            Value::Text(file.mime.clone()),
            opt_u32(file.width),
            opt_u32(file.height),
            match &file.checksum {
                Some(checksum) => checksum_blob(checksum)?,
                None => Value::Null,
            },
            Value::Integer(i64::from(file.verified)),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

/// The extension a file of type `mime` is saved under.
fn extension_of(mime: &str) -> &str {
    match mime {
        "image/jpeg" => "jpg",
        "image/x-adobe-dng" => "dng",
        "video/quicktime" => "mov",
        _ => mime.rsplit('/').next().unwrap_or("bin"),
    }
}

/// Add `file` as a new media file of its work's original edition.
pub(crate) async fn add_file(conn: &Connection, file: &PhotoFile) -> StorageResult<()> {
    let edition = edition_of(conn, file.work_id).await?;
    crate::repo::media_files::upsert(
        conn,
        &MediaFile {
            id: file.media_file_id,
            edition_id: edition,
            path: file.path.clone(),
            part_index: 0,
            size_bytes: file.size_bytes,
            mtime: OffsetDateTime::now_utc(),
            container: Some(extension_of(&file.mime).to_string()),
            probe: serde_json::json!({}).into(),
            subtitle_tracks: Vec::new(),
        },
    )
    .await?;
    insert_file_row(conn, file).await
}

/// The `photo_files` row of a newly landed asset's upload.
pub(crate) async fn insert_upload_file(
    conn: &Connection,
    new: &NewPhotoAsset,
) -> StorageResult<()> {
    insert_file_row(
        conn,
        &upload_file(new, new.asset.work_id, PhotoFileRole::Primary),
    )
    .await
}

fn upload_file(new: &NewPhotoAsset, work: WorkId, role: PhotoFileRole) -> PhotoFile {
    PhotoFile {
        media_file_id: new.media_file.id,
        work_id: work,
        role,
        origin: PhotoFileOrigin::Upload,
        source_id: None,
        mime: new.mime.clone(),
        width: new.asset.width,
        height: new.asset.height,
        size_bytes: new.media_file.size_bytes,
        path: new.media_file.path.clone(),
        checksum: Some(new.asset.checksum.clone()),
        verified: false,
    }
}

async fn policy_of_library(
    conn: &Connection,
    library: LibraryId,
) -> StorageResult<(PhotoFidelity, PhotoPolicy)> {
    let photos = crate::repo::photos::get_library(conn, library)
        .await?
        .ok_or(StorageError::NotFound)?;
    let policy = crate::repo::photos::get_policy(conn, photos.owner_id)
        .await?
        .unwrap_or_else(|| PhotoPolicy::default_for(photos.owner_id));
    Ok((photos.default_fidelity, policy))
}

fn work_list(first: u32, works: &[WorkId]) -> (String, Vec<Value>) {
    let placeholders = (0..works.len())
        .map(|i| format!("?{}", first as usize + i))
        .collect::<Vec<_>>()
        .join(",");
    (
        placeholders,
        works.iter().map(|w| id(w.into_uuid())).collect(),
    )
}

/// Resolve again how `works` (every asset in `library` when `None`) are
/// kept: their own fidelity, then the rule of the owner's albums holding
/// them (original when any says so), then their device folder's, then the
/// library's, and optimized whatever they say when the owner may not keep
/// originals. One that comes to be optimized with no discard date gets
/// `discard_at`; one kept as original keeps its original.
pub(crate) async fn refresh_fidelity(
    conn: &Connection,
    library: LibraryId,
    works: Option<&[WorkId]>,
    discard_at: Option<OffsetDateTime>,
) -> StorageResult<()> {
    let (default, policy) = policy_of_library(conn, library).await?;
    // Given works, they're looked up by id: beside a plain `library_id`,
    // Turso reads the whole library for more than one.
    let only = |first: u32| match works {
        Some(works) => {
            let (placeholders, values) = work_list(first, works);
            (
                format!("+library_id = ?1 AND work_id IN ({placeholders})"),
                values,
            )
        }
        None => ("library_id = ?1".to_string(), Vec::new()),
    };
    if works.is_some_and(<[WorkId]>::is_empty) {
        return Ok(());
    }
    let (clause, mut values) = only(5);
    let mut params = vec![
        id(library.into_uuid()),
        Value::Integer(i64::from(policy.allow_original)),
        Value::Text(fidelity_to_text(default).to_string()),
        id(policy.user_id.into_uuid()),
    ];
    params.append(&mut values);
    // 'original' sorts after 'optimized', so an album asking for originals
    // wins over one that doesn't.
    conn.execute(
        &format!(
            "UPDATE photo_assets SET fidelity = CASE WHEN ?2 = 0 THEN 'optimized' \
                 ELSE COALESCE(fidelity_override, \
                     (SELECT MAX(al.fidelity) FROM album_items ai \
                         JOIN albums al ON al.id = ai.album_id \
                         WHERE ai.work_id = photo_assets.work_id \
                             AND al.owner_id = ?4 AND al.fidelity IS NOT NULL), \
                     fidelity_hint, ?3) END \
             WHERE {clause}"
        ),
        params,
    )
    .await
    .map_err(map_turso)?;
    let (clause, mut values) = only(3);
    let mut params = vec![
        id(library.into_uuid()),
        match discard_at {
            Some(at) => Value::Text(dt_to_text(at)?),
            None => Value::Null,
        },
    ];
    params.append(&mut values);
    conn.execute(
        &format!(
            "UPDATE photo_assets SET original_discard_at = CASE WHEN fidelity = 'original' \
                 THEN NULL ELSE COALESCE(original_discard_at, ?2) END \
             WHERE {clause}"
        ),
        params,
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn set_fidelity(
    conn: &Connection,
    library: LibraryId,
    works: &[WorkId],
    fidelity: Option<PhotoFidelity>,
    discard_at: OffsetDateTime,
) -> StorageResult<Vec<PhotoAsset>> {
    if works.is_empty() {
        return Ok(Vec::new());
    }
    let (placeholders, mut values) = work_list(3, works);
    let mut params = vec![
        id(library.into_uuid()),
        opt_text(fidelity.map(|f| fidelity_to_text(f).to_string())),
    ];
    params.append(&mut values.clone());
    conn.execute(
        &format!(
            "UPDATE photo_assets SET fidelity_override = ?2 \
             WHERE +library_id = ?1 AND work_id IN ({placeholders})"
        ),
        params,
    )
    .await
    .map_err(map_turso)?;
    refresh_fidelity(conn, library, Some(works), Some(discard_at)).await?;
    let (placeholders, _) = work_list(2, works);
    let mut params = vec![id(library.into_uuid())];
    params.append(&mut values);
    assets_where(
        conn,
        &format!("library_id = ?1 AND work_id IN ({placeholders}) ORDER BY taken_at DESC"),
        params,
    )
    .await
}

/// The asset whose discarded original `upload` would bring back: one with
/// its checksum that keeps no original, when its owner may keep originals.
/// Never by the device's id for it alone: phones reuse those, and a photo
/// edited in place keeps its id, so the bytes may be another photo's.
pub(crate) async fn restorable(
    conn: &Connection,
    upload: &PhotoUpload,
) -> StorageResult<Option<WorkId>> {
    let (_, policy) = policy_of_library(conn, upload.library_id).await?;
    if !policy.allow_original {
        return Ok(None);
    }
    // The original goes back sealed as it was sent, which must be how the
    // asset's files are: in the Locked Folder or out.
    let found = assets_where(
        conn,
        "library_id = ?1 AND checksum = ?2 AND locked = ?3 \
         AND NOT EXISTS (SELECT 1 FROM photo_files f WHERE f.work_id = photo_assets.work_id \
             AND f.role = 'primary' AND f.origin = 'upload') \
         ORDER BY work_id LIMIT 1",
        vec![
            id(upload.library_id.into_uuid()),
            checksum_blob(&upload.checksum)?,
            Value::Integer(i64::from(upload.locked)),
        ],
    )
    .await?;
    Ok(found.first().map(|asset| asset.work_id))
}

/// Must run in a serial transaction.
pub(crate) async fn restore_original(
    conn: &Connection,
    upload: MediaFileId,
    file: &PhotoFile,
) -> StorageResult<WorkId> {
    let pending = crate::repo::photos::get_upload(conn, upload)
        .await?
        .ok_or(StorageError::NotFound)?;
    let Some(work) = pending.restores else {
        return Err(StorageError::NotFound);
    };
    if file.media_file_id != upload
        || file.work_id != work
        || file.role != PhotoFileRole::Primary
        || file.origin != PhotoFileOrigin::Upload
    {
        return Err(StorageError::InvalidInput(
            "a restored original must be the upload, as the asset's primary file".into(),
        ));
    }
    // Sealed for the side of the Locked Folder the asset was on when the
    // upload began; on the other it's under a key the asset no longer has.
    match super::photos::get_asset(conn, work).await? {
        Some(asset) if asset.checksum != pending.checksum => {
            return Err(StorageError::InvalidInput(
                "a restored original must be the bytes the asset was uploaded as".into(),
            ));
        }
        Some(asset) if asset.locked == pending.locked => {}
        Some(_) => {
            return Err(StorageError::Conflict(
                "it moved into or out of the Locked Folder".into(),
            ));
        }
        None => return Err(StorageError::NotFound),
    }
    conn.execute(
        "DELETE FROM photo_uploads WHERE id = ?1",
        vec![id(upload.into_uuid())],
    )
    .await
    .map_err(map_turso)?;
    add_file(conn, file).await?;
    conn.execute(
        "UPDATE photo_files SET source_id = ?2 \
         WHERE work_id = ?1 AND role = 'primary' AND origin = 'optimized' AND source_id IS NULL",
        vec![id(work.into_uuid()), id(upload.into_uuid())],
    )
    .await
    .map_err(map_turso)?;
    let (_, policy) = policy_of_library(conn, pending.library_id).await?;
    if policy.allow_original {
        conn.execute(
            "UPDATE photo_assets SET fidelity_override = 'original' WHERE work_id = ?1",
            vec![id(work.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    }
    refresh_fidelity(conn, pending.library_id, Some(&[work]), None).await?;
    Ok(work)
}

fn is_raw(mime: &str) -> bool {
    RAW_MIMES.contains(&mime)
}

/// The other assets of `asset`'s library with `column = value`, in the
/// Locked Folder as it is or out of it as it is, each with its primary
/// upload's type.
async fn candidates(
    conn: &Connection,
    asset: &PhotoAsset,
    column: &str,
    value: &str,
) -> StorageResult<Vec<(PhotoAsset, String)>> {
    let (library, exclude, locked) = (asset.library_id, asset.work_id, asset.locked);
    let assets = assets_where(
        conn,
        &format!(
            "library_id = ?1 AND {column} = ?2 AND work_id <> ?3 AND locked = ?4 \
             ORDER BY work_id"
        ),
        vec![
            id(library.into_uuid()),
            Value::Text(value.to_string()),
            id(exclude.into_uuid()),
            Value::Integer(i64::from(locked)),
        ],
    )
    .await?;
    let mut out = Vec::with_capacity(assets.len());
    for asset in assets {
        let mime = files_where(
            conn,
            "f.work_id = ?1 AND f.role = 'primary' AND f.origin = 'upload'",
            vec![id(asset.work_id.into_uuid())],
        )
        .await?
        .into_iter()
        .next()
        .map(|f| f.mime)
        .unwrap_or_default();
        out.push((asset, mime));
    }
    Ok(out)
}

async fn has_upload_role(
    conn: &Connection,
    work: WorkId,
    role: PhotoFileRole,
) -> StorageResult<bool> {
    Ok(!files_where(
        conn,
        "f.work_id = ?1 AND f.role = ?2 AND f.origin = 'upload'",
        vec![
            id(work.into_uuid()),
            Value::Text(role_to_text(role).to_string()),
        ],
    )
    .await?
    .is_empty())
}

fn same_shot(a: &PhotoAsset, b: &PhotoAsset) -> bool {
    (a.taken_at - b.taken_at).whole_seconds().abs() <= RAW_PAIR_SECONDS
}

/// The asset an upload belongs to as a part, if one is there already: the
/// still of a Live Photo clip, or the JPEG of a RAW.
async fn partner_for_part(
    conn: &Connection,
    new: &NewPhotoAsset,
) -> StorageResult<Option<(WorkId, PhotoFileRole)>> {
    let asset = &new.asset;
    if asset.media == PhotoMedia::Video
        && let Some(content) = &asset.content_id
    {
        for (still, _) in candidates(conn, asset, "content_id", content).await? {
            if still.media == PhotoMedia::Still
                && !has_upload_role(conn, still.work_id, PhotoFileRole::Motion).await?
            {
                return Ok(Some((still.work_id, PhotoFileRole::Motion)));
            }
        }
    }
    if is_raw(&new.mime)
        && let Some(stem) = &asset.file_stem
    {
        for (jpeg, mime) in candidates(conn, asset, "file_stem", stem).await? {
            if !is_raw(&mime)
                && jpeg.media == PhotoMedia::Still
                && same_shot(&jpeg, asset)
                && !has_upload_role(conn, jpeg.work_id, PhotoFileRole::Raw).await?
            {
                return Ok(Some((jpeg.work_id, PhotoFileRole::Raw)));
            }
        }
    }
    Ok(None)
}

/// Settle `work` again after a part joined it: a clip shows it moves, and
/// its copies are looked at again.
async fn part_joined(conn: &Connection, work: WorkId, role: PhotoFileRole) -> StorageResult<()> {
    conn.execute(
        "UPDATE photo_assets SET optimized = 0, \
             has_motion = CASE WHEN ?2 = 'motion' THEN 1 ELSE has_motion END \
         WHERE work_id = ?1",
        vec![
            id(work.into_uuid()),
            Value::Text(role_to_text(role).to_string()),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

/// Commit `new` as a part of the asset it belongs to, if one is there.
/// Runs inside [`commit_upload`](crate::repo::photos::commit_upload)'s
/// serial transaction.
pub(crate) async fn attach_to_partner(
    conn: &Connection,
    new: &NewPhotoAsset,
) -> StorageResult<Option<PhotoCommit>> {
    let Some((work, role)) = partner_for_part(conn, new).await? else {
        return Ok(None);
    };
    add_file(conn, &upload_file(new, work, role)).await?;
    part_joined(conn, work, role).await?;
    Ok(Some(PhotoCommit::Attached { work, role }))
}

/// Take in the assets that are parts of `new` and landed first, returning
/// them, now gone.
pub(crate) async fn absorb_partners(
    conn: &Connection,
    new: &NewPhotoAsset,
) -> StorageResult<Vec<WorkId>> {
    let asset = &new.asset;
    if asset.media != PhotoMedia::Still {
        return Ok(Vec::new());
    }
    let mut parts = Vec::new();
    if let Some(content) = &asset.content_id {
        let clip = candidates(conn, asset, "content_id", content)
            .await?
            .into_iter()
            .find(|(clip, _)| clip.media == PhotoMedia::Video);
        if let Some((clip, _)) = clip {
            parts.push((clip.work_id, PhotoFileRole::Motion));
        }
    }
    if !is_raw(&new.mime)
        && let Some(stem) = &asset.file_stem
    {
        let raw = candidates(conn, asset, "file_stem", stem)
            .await?
            .into_iter()
            .find(|(raw, mime)| is_raw(mime) && same_shot(raw, asset));
        if let Some((raw, _)) = raw {
            parts.push((raw.work_id, PhotoFileRole::Raw));
        }
    }
    let edition = new.edition.id;
    for (part, role) in &parts {
        // Its optimized copy comes too: once the storage saver has
        // discarded the part's upload, the copy is all there is of it.
        let files = files_where(
            conn,
            "f.work_id = ?1 AND f.origin IN ('upload', 'optimized') AND f.role = 'primary'",
            vec![id(part.into_uuid())],
        )
        .await?;
        for file in files {
            conn.execute(
                "UPDATE media_files SET edition_id = ?2 WHERE id = ?1",
                vec![id(file.media_file_id.into_uuid()), id(edition.into_uuid())],
            )
            .await
            .map_err(map_turso)?;
            conn.execute(
                "UPDATE photo_files SET work_id = ?2, role = ?3 WHERE media_file_id = ?1",
                vec![
                    id(file.media_file_id.into_uuid()),
                    id(asset.work_id.into_uuid()),
                    Value::Text(role_to_text(*role).to_string()),
                ],
            )
            .await
            .map_err(map_turso)?;
        }
        crate::repo::works::delete(conn, *part).await?;
        part_joined(conn, asset.work_id, *role).await?;
    }
    Ok(parts.into_iter().map(|(work, _)| work).collect())
}

/// Put `asset`'s burst under its cover: the frame the camera picked, else
/// the earliest.
pub(crate) async fn regroup_burst(conn: &Connection, asset: &PhotoAsset) -> StorageResult<()> {
    let Some(burst) = &asset.burst_id else {
        return Ok(());
    };
    let frames = assets_where(
        conn,
        "library_id = ?1 AND burst_id = ?2 AND locked = ?3 ORDER BY taken_at, work_id",
        vec![
            id(asset.library_id.into_uuid()),
            Value::Text(burst.clone()),
            Value::Integer(i64::from(asset.locked)),
        ],
    )
    .await?;
    if frames.len() < 2 {
        return Ok(());
    }
    let cover = frames
        .iter()
        .find(|f| f.burst_pick)
        .unwrap_or(&frames[0])
        .work_id;
    for frame in &frames {
        let parent = (frame.work_id != cover).then_some(cover);
        conn.execute(
            "UPDATE works SET parent_id = ?2, root_id = ?3 WHERE id = ?1",
            vec![
                id(frame.work_id.into_uuid()),
                parent.map_or(Value::Null, |p| id(p.into_uuid())),
                id(parent.unwrap_or(frame.work_id).into_uuid()),
            ],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(())
}

pub(crate) async fn burst(conn: &Connection, cover: WorkId) -> StorageResult<Vec<PhotoAsset>> {
    assets_where(
        conn,
        "(work_id = ?1 OR work_id IN (SELECT id FROM works WHERE parent_id = ?1)) \
         AND locked = (SELECT locked FROM photo_assets WHERE work_id = ?1) \
         ORDER BY work_id = ?1 DESC, taken_at, work_id",
        vec![id(cover.into_uuid())],
    )
    .await
}

/// `locked = 0`, or locked in one of `open`, with its parameters numbered
/// from `first`.
fn reachable(first: usize, open: &[LibraryId]) -> (String, Vec<Value>) {
    if open.is_empty() {
        return ("locked = 0".into(), Vec::new());
    }
    let placeholders = (first..first + open.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(",");
    (
        format!("(locked = 0 OR library_id IN ({placeholders}))"),
        open.iter().map(|l| id(l.into_uuid())).collect(),
    )
}

pub(crate) async fn assets_to_optimize(
    conn: &Connection,
    limit: u32,
    open_locked: &[LibraryId],
) -> StorageResult<Vec<PhotoAsset>> {
    let (reachable, mut extra) = reachable(2, open_locked);
    let mut params = vec![Value::Integer(i64::from(limit.max(1)))];
    params.append(&mut extra);
    assets_where(
        conn,
        &format!(
            "optimized = 0 AND {reachable} \
             AND EXISTS (SELECT 1 FROM photo_files f WHERE f.work_id = photo_assets.work_id \
                 AND ((f.role = 'primary' AND f.origin = 'upload' \
                         AND (fidelity = 'optimized' OR media = 'video')) \
                     OR (f.role = 'motion' AND f.origin IN ('upload', 'extracted')))) \
             ORDER BY work_id DESC LIMIT ?1"
        ),
        params,
    )
    .await
}

pub(crate) async fn record_optimization(
    conn: &Connection,
    work: WorkId,
    optimization: &Optimization,
) -> StorageResult<()> {
    let (state, files, kept) = match optimization {
        Optimization::Made(files) => (1, files.as_slice(), Value::Null),
        Optimization::Kept { made, why } => (1, made.as_slice(), Value::Text(why.as_str().into())),
        Optimization::Failed => (2, &[][..], Value::Null),
    };
    for file in files {
        if file.work_id != work || file.origin != PhotoFileOrigin::Optimized {
            return Err(StorageError::InvalidInput(
                "an optimized copy must be of the asset it's recorded for".into(),
            ));
        }
        add_file(conn, file).await?;
    }
    let changed = conn
        .execute(
            "UPDATE photo_assets SET optimized = ?2, kept_original = ?3 WHERE work_id = ?1",
            vec![id(work.into_uuid()), Value::Integer(state), kept],
        )
        .await
        .map_err(map_turso)?;
    if changed == 0 {
        return Err(StorageError::NotFound);
    }
    Ok(())
}

pub(crate) async fn kept_original(
    conn: &Connection,
    work: WorkId,
) -> StorageResult<Option<PhotoKeptReason>> {
    let mut rows = conn
        .query(
            "SELECT kept_original FROM photo_assets WHERE work_id = ?1",
            vec![id(work.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    Ok(match row.get_value(0).map_err(map_turso)? {
        Value::Text(text) => PhotoKeptReason::parse(&text),
        _ => None,
    })
}

pub(crate) async fn mark_verified(conn: &Connection, file: MediaFileId) -> StorageResult<()> {
    conn.execute(
        "UPDATE photo_files SET verified = 1 WHERE media_file_id = ?1",
        vec![id(file.into_uuid())],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

/// Whether the optimized copy `o` stands in for the upload whose media file
/// is `u_id`: a still's always, a video's only when it's at most two thirds
/// of its size. A video copy made for browsers that can't play the original
/// (a phone's HEVC) isn't otherwise worth what re-encoding loses
/// (`docs/IMAGE_ENCODING.md#optimized-videos`).
macro_rules! replaces {
    ($o:literal, $u_id:literal) => {
        concat!(
            "(",
            $o,
            ".mime NOT LIKE 'video/%' OR (SELECT size_bytes FROM media_files \
             WHERE id = ",
            $o,
            ".media_file_id) * 3 <= (SELECT size_bytes FROM media_files \
             WHERE id = ",
            $u_id,
            ") * 2)"
        )
    };
}

/// Optimized, past its discard date, and still keeping an upload with a
/// copy that stands in for it, with nothing of the capture only in its
/// original: not an animation, whose copy is one frame, and with its parts
/// cut out, so a motion photo's clip and Top Shot's frames outlive it.
const DUE: &str = concat!(
    "fidelity = 'optimized' AND original_discard_at IS NOT NULL \
     AND original_discard_at <= ?1 AND is_animated = 0 AND parts_unread = 0 AND derived = 1 \
     AND (has_motion = 0 OR EXISTS (SELECT 1 FROM photo_files m \
         WHERE m.work_id = photo_assets.work_id AND m.role = 'motion')) \
     AND EXISTS (SELECT 1 FROM photo_files u JOIN photo_files o ON o.source_id = u.media_file_id \
         WHERE u.work_id = photo_assets.work_id AND u.origin = 'upload' \
             AND o.origin = 'optimized' AND ",
    replaces!("o", "u.media_file_id"),
    ")"
);

pub(crate) async fn originals_due(
    conn: &Connection,
    now: OffsetDateTime,
    limit: u32,
    open_locked: &[LibraryId],
) -> StorageResult<Vec<PhotoAsset>> {
    let (reachable, mut extra) = reachable(3, open_locked);
    let mut params = vec![
        Value::Text(dt_to_text(now)?),
        Value::Integer(i64::from(limit.max(1))),
    ];
    params.append(&mut extra);
    assets_where(
        conn,
        &format!("{DUE} AND {reachable} ORDER BY original_discard_at, work_id LIMIT ?2"),
        params,
    )
    .await
}

/// Must run in a serial transaction: whether the asset is still due is read
/// before its files go.
pub(crate) async fn discard_originals(
    conn: &Connection,
    work: WorkId,
    now: OffsetDateTime,
) -> StorageResult<Vec<PhotoFile>> {
    let due = assets_where(
        conn,
        &format!("work_id = ?2 AND {DUE}"),
        vec![Value::Text(dt_to_text(now)?), id(work.into_uuid())],
    )
    .await?;
    if due.is_empty() {
        return Ok(Vec::new());
    }
    // A RAW goes for nothing, whatever says it has a copy: its sensor data
    // is what no copy keeps.
    let gone = files_where(
        conn,
        concat!(
            "f.work_id = ?1 AND f.origin = 'upload' AND f.role != 'raw' \
             AND f.mime NOT IN (?2, ?3) AND EXISTS (SELECT 1 FROM photo_files o \
             WHERE o.source_id = f.media_file_id AND o.origin = 'optimized' AND o.verified = 1 \
                 AND ",
            replaces!("o", "f.media_file_id"),
            ")"
        ),
        vec![
            id(work.into_uuid()),
            Value::Text(RAW_MIMES[0].into()),
            Value::Text(RAW_MIMES[1].into()),
        ],
    )
    .await?;
    let paths: Vec<String> = gone.iter().map(|f| f.path.clone()).collect();
    crate::repo::photo_locked::queue_file_removals(conn, &paths).await?;
    for file in &gone {
        let file_id = id(file.media_file_id.into_uuid());
        // The copy keeps the upload's checksum, so a device backing up
        // what's gone (a Live Photo's clip) doesn't send it again.
        let checksum = match &file.checksum {
            Some(checksum) => checksum_blob(checksum)?,
            None => Value::Null,
        };
        conn.execute(
            "UPDATE photo_files SET source_id = NULL, original_checksum = ?2 WHERE source_id = ?1",
            vec![file_id.clone(), checksum],
        )
        .await
        .map_err(map_turso)?;
        crate::repo::media_files::delete(conn, file.media_file_id).await?;
    }
    Ok(gone)
}
