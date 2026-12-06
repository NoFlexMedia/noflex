// SPDX-License-Identifier: AGPL-3.0-only

//! Where photos were taken, as their sharing allows: an album or a partner
//! share shows it only when its owner turned that on, and a full export
//! reads everything a library holds.

use noflex_core::{AlbumId, LibraryId, UserId, WorkId};
use noflex_storage::{
    error::{StorageError, StorageResult},
    photo_sharing::PartnerShare,
    photos::PhotoAsset,
};
use turso::{Connection, Value};

use super::{
    photo_sharing::partner_share_of,
    photos::{assets_where, id},
};
use crate::{
    convert::{blob_to_uuid, col_blob, col_int},
    error::map_turso,
};

async fn flag(conn: &Connection, sql: &str, params: Vec<Value>) -> StorageResult<bool> {
    let mut rows = conn.query(sql, params).await.map_err(map_turso)?;
    Ok(match rows.next().await.map_err(map_turso)? {
        Some(row) => col_int(&row.get_value(0).map_err(map_turso)?)? != 0,
        None => false,
    })
}

pub(crate) async fn album_shares_location(
    conn: &Connection,
    album: AlbumId,
) -> StorageResult<bool> {
    flag(
        conn,
        "SELECT share_location FROM albums WHERE id = ?1",
        vec![id(album.into_uuid())],
    )
    .await
}

pub(crate) async fn set_album_location(
    conn: &Connection,
    album: AlbumId,
    share: bool,
) -> StorageResult<()> {
    let changed = conn
        .execute(
            "UPDATE albums SET share_location = ?2 WHERE id = ?1",
            vec![id(album.into_uuid()), Value::Integer(i64::from(share))],
        )
        .await
        .map_err(map_turso)?;
    if changed == 0 {
        return Err(StorageError::NotFound);
    }
    Ok(())
}

pub(crate) async fn partner_shares_location(
    conn: &Connection,
    owner: UserId,
) -> StorageResult<bool> {
    flag(
        conn,
        "SELECT share_location FROM partner_shares WHERE owner_id = ?1",
        vec![id(owner.into_uuid())],
    )
    .await
}

pub(crate) async fn set_partner_location(
    conn: &Connection,
    owner: UserId,
    partner: UserId,
    share: bool,
) -> StorageResult<Option<PartnerShare>> {
    conn.execute(
        "UPDATE partner_shares SET share_location = ?3 WHERE owner_id = ?1 AND partner_id = ?2",
        vec![
            id(owner.into_uuid()),
            id(partner.into_uuid()),
            Value::Integer(i64::from(share)),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(partner_share_of(conn, owner)
        .await?
        .filter(|found| found.partner_id == partner))
}

/// Whether `?1` may see where `?2` was taken: its owner always, anyone
/// else only through a grant of `shared_photo_predicate` whose owner shares
/// location with it, so the same photo in an album that doesn't shows none.
const LOCATION_SHOWN: &str = "SELECT EXISTS (SELECT 1 FROM photo_assets pa \
     JOIN photo_libraries pl ON pl.library_id = pa.library_id WHERE pa.work_id = ?2 AND (\
     pl.owner_id = ?1 \
     OR (pa.trashed_at IS NULL AND pa.locked = 0 AND (\
         EXISTS (SELECT 1 FROM album_items ai JOIN albums a ON a.id = ai.album_id \
             WHERE ai.work_id = pa.work_id AND a.share_location = 1 AND (a.owner_id = ?1 \
                 OR EXISTS (SELECT 1 FROM album_members am WHERE am.album_id = a.id \
                     AND am.user_id = ?1))) \
         OR (pa.archived = 0 AND EXISTS (SELECT 1 FROM partner_shares ps \
             WHERE ps.owner_id = pl.owner_id AND ps.partner_id = ?1 AND ps.share_location = 1 \
             AND (ps.since IS NULL OR pa.taken_at >= ps.since) \
             AND (ps.people_only = 0 OR pa.work_id IN (SELECT d.work_id FROM photo_detections d \
                 JOIN partner_share_people p ON p.cluster_id = d.cluster_id \
                 WHERE p.owner_id = ps.owner_id))))))))";

pub(crate) async fn location_shown(
    conn: &Connection,
    viewer: UserId,
    work: WorkId,
) -> StorageResult<bool> {
    flag(
        conn,
        LOCATION_SHOWN,
        vec![id(viewer.into_uuid()), id(work.into_uuid())],
    )
    .await
}

/// Every photo and video of `library` but trashed and locked ones, burst
/// frames and archived ones included, oldest first.
pub(crate) async fn library_assets(
    conn: &Connection,
    library: LibraryId,
) -> StorageResult<Vec<PhotoAsset>> {
    assets_where(
        conn,
        "library_id = ?1 AND trashed_at IS NULL AND locked = 0 ORDER BY taken_at, work_id",
        vec![id(library.into_uuid())],
    )
    .await
}

/// The albums `owner` owns, oldest first, each with those of its photos
/// from `owner`'s own library, in the order they were added.
pub(crate) async fn own_album_items(
    conn: &Connection,
    owner: UserId,
) -> StorageResult<Vec<(AlbumId, Vec<WorkId>)>> {
    let mut rows = conn
        .query(
            "SELECT a.id, ai.work_id FROM albums a \
             LEFT JOIN album_items ai ON ai.album_id = a.id AND ai.added_by = a.owner_id \
             WHERE a.owner_id = ?1 ORDER BY a.created_at, a.id, ai.added_at, ai.work_id",
            vec![id(owner.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let mut out: Vec<(AlbumId, Vec<WorkId>)> = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let album = AlbumId::from_uuid(blob_to_uuid(col_blob(
            &row.get_value(0).map_err(map_turso)?,
        )?)?);
        if out.last().is_none_or(|(last, _)| *last != album) {
            out.push((album, Vec::new()));
        }
        let work = row.get_value(1).map_err(map_turso)?;
        if !matches!(work, Value::Null)
            && let Some((_, works)) = out.last_mut()
        {
            works.push(WorkId::from_uuid(blob_to_uuid(col_blob(&work)?)?));
        }
    }
    Ok(out)
}
