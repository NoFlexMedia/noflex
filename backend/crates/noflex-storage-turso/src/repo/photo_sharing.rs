// SPDX-License-Identifier: AGPL-3.0-only

//! Organizing and sharing photos: the views of a library, changes to an
//! owner's photos, the trash, albums, partner sharing and public links.

use noflex_core::{AlbumId, LibraryId, PhotoClusterId, ShareLinkId, UserId, WorkId};
use noflex_storage::{
    error::{StorageError, StorageResult},
    photo_sharing::{
        ACTIVITY_SAMPLE, AlbumAccess, AlbumActivity, AlbumActivityKind, AlbumMember, AlbumRole,
        PartnerShare, PhotoAlbum, PhotoChange, PhotoScope, ShareLink, TakenEdit, TrashPurge,
        month_of,
    },
    photos::{PhotoAsset, PhotoMonth},
};
use time::OffsetDateTime;
use turso::{Connection, Row, Value};

use super::photos::{
    assets_where, fidelity_to_text, id, opt_real, opt_text, opt_time, text_to_fidelity, time_opt,
};
use crate::{
    convert::{
        blob_to_uuid, col_blob, col_blob_opt, col_int, col_text, col_text_opt, dt_to_text,
        parse_json, text_to_dt, to_json,
    },
    error::map_turso,
};

/// Ids bound per statement, to keep the parameter count small.
const CHUNK: usize = 200;

/// `?{from}, ?{from + 1}, …`, `count` of them.
fn placeholders(from: usize, count: usize) -> String {
    (from..from + count)
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn work_id(value: &Value) -> StorageResult<WorkId> {
    Ok(WorkId::from_uuid(blob_to_uuid(col_blob(value)?)?))
}

fn user_id(value: &Value) -> StorageResult<UserId> {
    Ok(UserId::from_uuid(blob_to_uuid(col_blob(value)?)?))
}

fn count(value: &Value) -> StorageResult<u32> {
    Ok(u32::try_from(col_int(value)?).unwrap_or(u32::MAX))
}

async fn one_value(conn: &Connection, sql: &str, params: Vec<Value>) -> StorageResult<Value> {
    let mut rows = conn.query(sql, params).await.map_err(map_turso)?;
    match rows.next().await.map_err(map_turso)? {
        Some(row) => row.get_value(0).map_err(map_turso),
        None => Ok(Value::Null),
    }
}

pub(crate) async fn work_ids(
    conn: &Connection,
    sql: &str,
    params: Vec<Value>,
) -> StorageResult<Vec<WorkId>> {
    let mut rows = conn.query(sql, params).await.map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(work_id(&row.get_value(0).map_err(map_turso)?)?);
    }
    Ok(out)
}

/// `user`'s own Photos library.
async fn own_library(conn: &Connection, user: UserId) -> StorageResult<Option<LibraryId>> {
    match one_value(
        conn,
        "SELECT library_id FROM photo_libraries WHERE owner_id = ?1",
        vec![id(user.into_uuid())],
    )
    .await?
    {
        Value::Null => Ok(None),
        value => Ok(Some(LibraryId::from_uuid(blob_to_uuid(col_blob(&value)?)?))),
    }
}

/// Who besides a Photos library's owner may see one of its works, for
/// `accessible_work_predicate`: a user the album holding it is shared with
/// (its owner too, for what members added), and the owner's partner, from
/// the share's date on. Trashed and locked photos are nobody's but their
/// owner's, and a partner doesn't see archived ones. A share limited to people
/// grants only photos with one of them in. `work_alias` must name a `works`
/// row.
/// The photos with a person `partner_share_people` names for the share
/// aliased `sps`: a detection placed in one of its clusters.
const PEOPLE_SHARED_SQL: &str = "SELECT spd.work_id FROM photo_detections spd \
    JOIN partner_share_people spp ON spp.cluster_id = spd.cluster_id \
    WHERE spp.owner_id = sps.owner_id";

pub(crate) fn shared_photo_predicate(work_alias: &str, user_param: usize) -> String {
    let (w, u) = (work_alias, user_param);
    format!(
        "EXISTS (SELECT 1 FROM photo_assets spa WHERE spa.work_id = {w}.id AND spa.trashed_at IS NULL AND spa.locked = 0 AND (\
         EXISTS (SELECT 1 FROM album_items sai JOIN albums sa ON sa.id = sai.album_id \
             WHERE sai.work_id = {w}.id AND (sa.owner_id = ?{u} OR EXISTS (SELECT 1 FROM album_members sam \
                 WHERE sam.album_id = sa.id AND sam.user_id = ?{u}))) \
         OR (spa.archived = 0 AND EXISTS (SELECT 1 FROM photo_libraries spl \
             JOIN partner_shares sps ON sps.owner_id = spl.owner_id \
             WHERE spl.library_id = {w}.library_id AND sps.partner_id = ?{u} \
             AND (sps.people_only = 0 OR {w}.id IN ({PEOPLE_SHARED_SQL})) \
             AND (sps.since IS NULL OR spa.taken_at >= sps.since)))))"
    )
}

// ---- Views -------------------------------------------------------------

/// A partner share as the scope reads it: whose library, from when, and
/// the owner whose chosen people it's limited to, if it is.
struct SharedTo {
    library: LibraryId,
    since: Option<OffsetDateTime>,
    people_of: Option<UserId>,
}

impl SharedTo {
    /// The `photo_assets` filter for it, its parameters numbered after
    /// `params`'.
    fn filter(&self, params: &mut Vec<Value>) -> StorageResult<String> {
        params.push(id(self.library.into_uuid()));
        let mut term = format!("library_id = ?{}", params.len());
        if let Some(since) = self.since {
            params.push(Value::Text(dt_to_text(since)?));
            term.push_str(&format!(" AND taken_at >= ?{}", params.len()));
        }
        if let Some(owner) = self.people_of {
            params.push(id(owner.into_uuid()));
            term.push_str(&format!(
                " AND work_id IN (SELECT d.work_id FROM photo_detections d \
                 JOIN partner_share_people p ON p.cluster_id = d.cluster_id \
                 WHERE p.owner_id = ?{})",
                params.len()
            ));
        }
        Ok(term)
    }
}

async fn shares_to(
    conn: &Connection,
    partner: UserId,
    owner: Option<UserId>,
    timeline_only: bool,
) -> StorageResult<Vec<SharedTo>> {
    let mut sql = "SELECT pl.library_id, ps.since, ps.people_only, ps.owner_id \
         FROM partner_shares ps JOIN photo_libraries pl ON pl.owner_id = ps.owner_id \
         WHERE ps.partner_id = ?1"
        .to_string();
    let mut params = vec![id(partner.into_uuid())];
    if timeline_only {
        sql.push_str(" AND ps.in_timeline = 1");
    }
    if let Some(owner) = owner {
        sql.push_str(" AND ps.owner_id = ?2");
        params.push(id(owner.into_uuid()));
    }
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let get = |index| row.get_value(index).map_err(map_turso);
        out.push(SharedTo {
            library: LibraryId::from_uuid(blob_to_uuid(col_blob(&get(0)?)?)?),
            since: time_opt(&get(1)?)?,
            people_of: (col_int(&get(2)?)? != 0)
                .then(|| user_id(&get(3)?))
                .transpose()?,
        });
    }
    Ok(out)
}

/// The `photo_assets` filter `scope` is for `viewer`, with its parameters,
/// which start at `?1`; `None` when there's nothing for them to see.
async fn scope_filter(
    conn: &Connection,
    viewer: UserId,
    scope: PhotoScope,
) -> StorageResult<Option<(String, Vec<Value>)>> {
    let own = own_library(conn, viewer).await?;
    let own_with = |clause: &str| own.map(|lib| (clause.to_string(), vec![id(lib.into_uuid())]));
    Ok(match scope {
        PhotoScope::Favorites => {
            own_with("library_id = ?1 AND favorite = 1 AND trashed_at IS NULL AND locked = 0")
        }
        PhotoScope::Archive => {
            own_with("library_id = ?1 AND archived = 1 AND trashed_at IS NULL AND locked = 0")
        }
        PhotoScope::Trash => own_with("library_id = ?1 AND trashed_at IS NOT NULL AND locked = 0"),
        PhotoScope::Timeline => {
            let mut sources: Vec<SharedTo> = own
                .map(|library| SharedTo {
                    library,
                    since: None,
                    people_of: None,
                })
                .into_iter()
                .collect();
            sources.extend(shares_to(conn, viewer, None, true).await?);
            if sources.is_empty() {
                return Ok(None);
            }
            let mut params = Vec::new();
            let mut terms = Vec::new();
            for source in sources {
                terms.push(format!("({})", source.filter(&mut params)?));
            }
            Some((
                format!(
                    "archived = 0 AND trashed_at IS NULL AND locked = 0 AND {NOT_BURST_FRAME} \
                     AND ({})",
                    terms.join(" OR ")
                ),
                params,
            ))
        }
        PhotoScope::Album(album) => {
            if album_access(conn, album, viewer).await?.is_none() {
                return Ok(None);
            }
            Some((
                "work_id IN (SELECT work_id FROM album_items WHERE album_id = ?1) \
                 AND trashed_at IS NULL AND locked = 0"
                    .to_string(),
                vec![id(album.into_uuid())],
            ))
        }
        PhotoScope::Partner(owner) => {
            let Some(share) = shares_to(conn, viewer, Some(owner), false)
                .await?
                .into_iter()
                .next()
            else {
                return Ok(None);
            };
            let mut params = Vec::new();
            let term = share.filter(&mut params)?;
            Some((
                format!(
                    "{term} AND archived = 0 AND trashed_at IS NULL AND locked = 0 \
                     AND {NOT_BURST_FRAME}"
                ),
                params,
            ))
        }
    })
}

/// Not a burst's frame behind its cover: a timeline shows the cover alone.
pub(crate) const NOT_BURST_FRAME: &str = "NOT EXISTS (SELECT 1 FROM works w \
     WHERE w.id = photo_assets.work_id AND w.parent_id IS NOT NULL)";

pub(crate) async fn months(
    conn: &Connection,
    viewer: UserId,
    scope: PhotoScope,
) -> StorageResult<Vec<PhotoMonth>> {
    let Some((clause, params)) = scope_filter(conn, viewer, scope).await? else {
        return Ok(Vec::new());
    };
    let mut rows = conn
        .query(
            &format!(
                "SELECT taken_month, COUNT(*) FROM photo_assets WHERE {clause} \
                 GROUP BY taken_month ORDER BY taken_month DESC"
            ),
            params,
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(PhotoMonth {
            month: col_text(&row.get_value(0).map_err(map_turso)?)?.to_string(),
            count: count(&row.get_value(1).map_err(map_turso)?)?,
        });
    }
    Ok(out)
}

pub(crate) async fn month_assets(
    conn: &Connection,
    viewer: UserId,
    scope: PhotoScope,
    month: &str,
) -> StorageResult<Vec<PhotoAsset>> {
    let Some((clause, mut params)) = scope_filter(conn, viewer, scope).await? else {
        return Ok(Vec::new());
    };
    params.push(Value::Text(month.to_string()));
    let month_param = params.len();
    assets_where(
        conn,
        &format!("{clause} AND taken_month = ?{month_param} ORDER BY taken_at DESC, work_id DESC"),
        params,
    )
    .await
}

// ---- Changing an owner's photos ----------------------------------------

/// Those of `works` in `library`, as they are, leaving out the Locked
/// Folder's: nothing an owner does outside it reaches in.
async fn assets_in(
    conn: &Connection,
    library: LibraryId,
    works: &[WorkId],
) -> StorageResult<Vec<PhotoAsset>> {
    let mut out = Vec::new();
    for chunk in works.chunks(CHUNK) {
        let mut params = vec![id(library.into_uuid())];
        params.extend(chunk.iter().map(|w| id(w.into_uuid())));
        out.extend(
            assets_where(
                conn,
                &format!(
                    "library_id = ?1 AND locked = 0 AND work_id IN ({})",
                    placeholders(2, chunk.len())
                ),
                params,
            )
            .await?,
        );
    }
    Ok(out)
}

pub(crate) async fn change_assets(
    conn: &Connection,
    owner: UserId,
    works: &[WorkId],
    change: &PhotoChange,
) -> StorageResult<Vec<PhotoAsset>> {
    let Some(library) = own_library(conn, owner).await? else {
        return Ok(Vec::new());
    };
    let simple = match change {
        PhotoChange::Favorite(on) => Some((
            "favorite = ?2",
            "trashed_at IS NULL",
            Value::Integer(i64::from(*on)),
        )),
        PhotoChange::Archived(on) => Some((
            "archived = ?2",
            "trashed_at IS NULL",
            Value::Integer(i64::from(*on)),
        )),
        PhotoChange::Trash(at) => Some((
            "trashed_at = ?2",
            "trashed_at IS NULL",
            Value::Text(dt_to_text(*at)?),
        )),
        // `?2` is bound either way; restoring has nothing to put there.
        PhotoChange::Restore => Some((
            "trashed_at = NULL",
            "trashed_at IS NOT NULL AND ?2 IS NULL",
            Value::Null,
        )),
        PhotoChange::Edit { .. } => None,
    };
    // A burst goes to the trash and comes back whole, as its cover stands
    // for it: frames left behind a purged cover would come out again.
    let mut whole = works.to_vec();
    if matches!(change, PhotoChange::Trash(_) | PhotoChange::Restore) {
        whole.extend(frames_behind(conn, works).await?);
    }
    match (simple, change) {
        (Some((set, only, value)), _) => {
            for chunk in whole.chunks(CHUNK) {
                let mut params = vec![id(library.into_uuid()), value.clone()];
                params.extend(chunk.iter().map(|w| id(w.into_uuid())));
                conn.execute(
                    &format!(
                        "UPDATE photo_assets SET {set} WHERE library_id = ?1 AND {only} \
                         AND locked = 0 AND work_id IN ({})",
                        placeholders(3, chunk.len())
                    ),
                    params,
                )
                .await
                .map_err(map_turso)?;
            }
        }
        (None, PhotoChange::Edit { taken, location }) => {
            for asset in assets_in(conn, library, works).await? {
                if asset.trashed_at.is_some() {
                    continue;
                }
                edit_asset(conn, &asset, *taken, *location).await?;
            }
        }
        (None, _) => {}
    }
    assets_in(conn, library, works).await
}

async fn edit_asset(
    conn: &Connection,
    asset: &PhotoAsset,
    taken: Option<TakenEdit>,
    location: Option<Option<noflex_storage::photos::PhotoLocation>>,
) -> StorageResult<()> {
    let (taken_at, offset) = match taken {
        None => (asset.taken_at, asset.taken_offset_minutes),
        Some(TakenEdit::At {
            taken_at,
            offset_minutes,
        }) => (taken_at, offset_minutes),
        Some(TakenEdit::Shift(by)) => (
            asset.taken_at.checked_add(by).ok_or_else(|| {
                StorageError::InvalidInput("that moves a photo out of time".into())
            })?,
            asset.taken_offset_minutes,
        ),
    };
    let location = location.unwrap_or(asset.location);
    if location.map(|l| (l.latitude, l.longitude))
        != asset.location.map(|l| (l.latitude, l.longitude))
    {
        super::photo_intelligence::forget_places(conn, asset.work_id).await?;
    }
    let month = month_of(taken_at, offset);
    let local = taken_at.to_offset(
        offset
            .and_then(|m| time::UtcOffset::from_whole_seconds(m.saturating_mul(60)).ok())
            .unwrap_or(time::UtcOffset::UTC),
    );
    if !(1..=9999).contains(&local.year()) {
        return Err(StorageError::InvalidInput(
            "a photo is taken between the years 1 and 9999".into(),
        ));
    }
    let work = id(asset.work_id.into_uuid());
    conn.execute(
        "UPDATE photo_assets SET taken_at = ?2, taken_offset_min = ?3, taken_month = ?4, \
             latitude = ?5, longitude = ?6, altitude = ?7 WHERE work_id = ?1",
        vec![
            work.clone(),
            Value::Text(dt_to_text(taken_at)?),
            offset.map_or(Value::Null, |m| Value::Integer(i64::from(m))),
            Value::Text(month),
            opt_real(location.map(|l| l.latitude)),
            opt_real(location.map(|l| l.longitude)),
            opt_real(location.and_then(|l| l.altitude)),
        ],
    )
    .await
    .map_err(map_turso)?;
    conn.execute(
        "UPDATE works SET year = ?2, release_date = ?3 WHERE id = ?1",
        vec![
            work,
            Value::Integer(i64::from(local.year())),
            Value::Text(local.date().to_string()),
        ],
    )
    .await
    .map_err(map_turso)?;
    if taken_at != asset.taken_at {
        // Shots of one moment are paired by when they were taken.
        super::photo_duplicates::pair_by_moment(conn, asset.work_id).await?;
    }
    Ok(())
}

/// Must run in a serial transaction: it deletes works other rows reference.
pub(crate) async fn purge_trashed(
    conn: &Connection,
    purge: &TrashPurge,
) -> StorageResult<Vec<WorkId>> {
    let doomed =
        match purge {
            TrashPurge::Expired(before) => work_ids(
                conn,
                "SELECT work_id FROM photo_assets WHERE trashed_at IS NOT NULL AND trashed_at < ?1",
                vec![Value::Text(dt_to_text(*before)?)],
            )
            .await?,
            TrashPurge::Owner { owner, works } => {
                let Some(library) = own_library(conn, *owner).await? else {
                    return Ok(Vec::new());
                };
                match works {
                    None => {
                        work_ids(
                            conn,
                            "SELECT work_id FROM photo_assets \
                         WHERE library_id = ?1 AND trashed_at IS NOT NULL AND locked = 0",
                            vec![id(library.into_uuid())],
                        )
                        .await?
                    }
                    Some(works) => assets_in(conn, library, works)
                        .await?
                        .into_iter()
                        .filter(|asset| asset.trashed_at.is_some())
                        .map(|asset| asset.work_id)
                        .collect(),
                }
            }
        };
    let queued = Value::Text(dt_to_text(OffsetDateTime::now_utc())?);
    let mut behind = frames_behind(conn, &doomed).await?;
    for chunk in doomed.chunks(CHUNK) {
        let mut params: Vec<Value> = chunk.iter().map(|w| id(w.into_uuid())).collect();
        let ids = placeholders(1, chunk.len());
        params.push(queued.clone());
        let at = chunk.len() + 1;
        conn.execute(
            &format!(
                "INSERT INTO photo_file_removals (path, queued_at) \
                 SELECT m.path, ?{at} FROM editions e JOIN media_files m ON m.edition_id = e.id \
                     WHERE e.work_id IN ({ids}) \
                                  UNION SELECT d.path, ?{at} FROM photo_derivatives d WHERE d.work_id IN ({ids}) \
                 ON CONFLICT(path) DO NOTHING"
            ),
            params,
        )
        .await
        .map_err(map_turso)?;
        conn.execute(
            &format!("DELETE FROM works WHERE id IN ({ids})"),
            chunk.iter().map(|w| id(w.into_uuid())).collect::<Vec<_>>(),
        )
        .await
        .map_err(map_turso)?;
    }
    behind.retain(|frame| !doomed.contains(frame));
    elect_new_covers(conn, &behind).await?;
    Ok(doomed)
}

/// The burst frames standing behind any of `covers`.
pub(crate) async fn frames_behind(
    conn: &Connection,
    covers: &[WorkId],
) -> StorageResult<Vec<WorkId>> {
    let mut out = Vec::new();
    for chunk in covers.chunks(CHUNK) {
        out.extend(
            work_ids(
                conn,
                &format!(
                    "SELECT id FROM works WHERE parent_id IN ({})",
                    placeholders(1, chunk.len())
                ),
                chunk.iter().map(|w| id(w.into_uuid())).collect(),
            )
            .await?,
        );
    }
    Ok(out)
}

/// Bring `frames`, whose burst's cover is gone, out from behind it: each
/// burst is grouped again under a cover of what's left of it, or a lone frame
/// stands on its own.
pub(crate) async fn elect_new_covers(conn: &Connection, frames: &[WorkId]) -> StorageResult<()> {
    let mut regrouped = std::collections::HashSet::new();
    for frame in frames {
        conn.execute(
            "UPDATE works SET parent_id = NULL, root_id = id WHERE id = ?1",
            vec![id(frame.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    }
    for frame in frames {
        let Some(asset) = super::photos::get_asset(conn, *frame).await? else {
            continue;
        };
        if regrouped.insert((asset.library_id, asset.burst_id.clone(), asset.locked)) {
            super::photo_saver::regroup_burst(conn, &asset).await?;
        }
    }
    Ok(())
}

// ---- Albums ------------------------------------------------------------

const ALBUM_COLUMNS: &str = "a.id, a.owner_id, a.title, a.description, a.cover_work_id, \
     a.fidelity, a.created_at, a.updated_at, \
     (SELECT COUNT(*) FROM album_items ai JOIN photo_assets pa ON pa.work_id = ai.work_id \
         WHERE ai.album_id = a.id AND pa.trashed_at IS NULL AND pa.locked = 0), \
     (SELECT COUNT(*) FROM album_members am WHERE am.album_id = a.id)";

fn album_from_row(row: &Row) -> StorageResult<PhotoAlbum> {
    let get = |index| row.get_value(index).map_err(map_turso);
    Ok(PhotoAlbum {
        id: AlbumId::from_uuid(blob_to_uuid(col_blob(&get(0)?)?)?),
        owner_id: user_id(&get(1)?)?,
        title: col_text(&get(2)?)?.to_string(),
        description: col_text_opt(&get(3)?)?,
        cover_work_id: col_blob_opt(&get(4)?)?
            .map(|b| blob_to_uuid(&b).map(WorkId::from_uuid))
            .transpose()?,
        fidelity: col_text_opt(&get(5)?)?
            .map(|f| text_to_fidelity(&f))
            .transpose()?,
        created_at: text_to_dt(col_text(&get(6)?)?)?,
        updated_at: text_to_dt(col_text(&get(7)?)?)?,
        item_count: count(&get(8)?)?,
        member_count: count(&get(9)?)?,
    })
}

async fn albums_where(
    conn: &Connection,
    clause: &str,
    params: Vec<Value>,
) -> StorageResult<Vec<PhotoAlbum>> {
    let mut rows = conn
        .query(
            &format!("SELECT {ALBUM_COLUMNS} FROM albums a WHERE {clause}"),
            params,
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(album_from_row(&row)?);
    }
    Ok(out)
}

fn album_params(album: &PhotoAlbum) -> StorageResult<Vec<Value>> {
    Ok(vec![
        id(album.id.into_uuid()),
        id(album.owner_id.into_uuid()),
        Value::Text(album.title.clone()),
        opt_text(album.description.clone()),
        album
            .cover_work_id
            .map_or(Value::Null, |w| id(w.into_uuid())),
        opt_text(album.fidelity.map(|f| fidelity_to_text(f).to_string())),
        Value::Text(dt_to_text(album.created_at)?),
        Value::Text(dt_to_text(album.updated_at)?),
    ])
}

pub(crate) async fn create_album(conn: &Connection, album: &PhotoAlbum) -> StorageResult<()> {
    let changed = conn
        .execute(
            "INSERT INTO albums (id, owner_id, title, description, cover_work_id, fidelity, \
                 created_at, updated_at) \
             SELECT ?1, id, ?3, ?4, NULL, ?6, ?7, ?8 FROM users WHERE id = ?2",
            album_params(album)?,
        )
        .await
        .map_err(map_turso)?;
    if changed == 0 {
        return Err(StorageError::NotFound);
    }
    Ok(())
}

pub(crate) async fn get_album(
    conn: &Connection,
    album: AlbumId,
) -> StorageResult<Option<PhotoAlbum>> {
    Ok(albums_where(conn, "a.id = ?1", vec![id(album.into_uuid())])
        .await?
        .pop())
}

pub(crate) async fn albums_for(conn: &Connection, user: UserId) -> StorageResult<Vec<PhotoAlbum>> {
    albums_where(
        conn,
        "a.owner_id = ?1 OR EXISTS (SELECT 1 FROM album_members m \
             WHERE m.album_id = a.id AND m.user_id = ?1) \
         ORDER BY a.updated_at DESC, a.id DESC",
        vec![id(user.into_uuid())],
    )
    .await
}

/// Must run in a serial transaction: a cover must be one of the album's
/// items, which another writer could be taking out.
pub(crate) async fn update_album(
    conn: &Connection,
    album: &PhotoAlbum,
) -> StorageResult<PhotoAlbum> {
    if let Some(cover) = album.cover_work_id {
        let held = one_value(
            conn,
            "SELECT EXISTS (SELECT 1 FROM album_items WHERE album_id = ?1 AND work_id = ?2)",
            vec![id(album.id.into_uuid()), id(cover.into_uuid())],
        )
        .await?;
        if col_int(&held)? == 0 {
            return Err(StorageError::InvalidInput(
                "a cover is one of the album's photos".into(),
            ));
        }
    }
    let changed = conn
        .execute(
            "UPDATE albums SET title = ?3, description = ?4, cover_work_id = ?5, fidelity = ?6, \
                 updated_at = ?8 WHERE id = ?1 AND ?2 IS NOT NULL AND ?7 IS NOT NULL",
            album_params(album)?,
        )
        .await
        .map_err(map_turso)?;
    if changed == 0 {
        return Err(StorageError::NotFound);
    }
    get_album(conn, album.id)
        .await?
        .ok_or(StorageError::NotFound)
}

/// Must run in a serial transaction: rows reference the album.
pub(crate) async fn delete_album(
    conn: &Connection,
    album: AlbumId,
) -> StorageResult<Option<PhotoAlbum>> {
    let found = get_album(conn, album).await?;
    if found.is_some() {
        conn.execute(
            "DELETE FROM albums WHERE id = ?1",
            vec![id(album.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(found)
}

/// Put `work` in each of its owner's albums named in `names`, the oldest of
/// a title when there are several, making those they have none of. Must run
/// in a serial transaction: an album is found before it's made.
pub(crate) async fn file_in_named_albums(
    conn: &Connection,
    work: WorkId,
    names: &[String],
) -> StorageResult<()> {
    let names: Vec<&str> = names
        .iter()
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
        .collect();
    if names.is_empty() {
        return Ok(());
    }
    let owner = match one_value(
        conn,
        "SELECT pl.owner_id FROM photo_assets pa \
         JOIN photo_libraries pl ON pl.library_id = pa.library_id WHERE pa.work_id = ?1",
        vec![id(work.into_uuid())],
    )
    .await?
    {
        Value::Null => return Err(StorageError::NotFound),
        value => user_id(&value)?,
    };
    let now = OffsetDateTime::now_utc();
    for name in names {
        let title: String = name.chars().take(MAX_IMPORTED_TITLE_CHARS).collect();
        let found = one_value(
            conn,
            "SELECT id FROM albums WHERE owner_id = ?1 AND title = ?2 \
             ORDER BY created_at, id LIMIT 1",
            vec![id(owner.into_uuid()), Value::Text(title.clone())],
        )
        .await?;
        let album = match found {
            Value::Null => {
                let album = PhotoAlbum {
                    id: AlbumId::new(),
                    owner_id: owner,
                    title,
                    description: None,
                    cover_work_id: None,
                    fidelity: None,
                    created_at: now,
                    updated_at: now,
                    item_count: 0,
                    member_count: 0,
                };
                create_album(conn, &album).await?;
                album.id
            }
            value => AlbumId::from_uuid(blob_to_uuid(col_blob(&value)?)?),
        };
        conn.execute(
            "INSERT INTO album_items (album_id, work_id, added_by, added_at) \
             VALUES (?1, ?2, ?3, ?4) ON CONFLICT(album_id, work_id) DO NOTHING",
            vec![
                id(album.into_uuid()),
                id(work.into_uuid()),
                id(owner.into_uuid()),
                Value::Text(dt_to_text(now)?),
            ],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(())
}

/// The longest album title an import makes, as the API allows.
const MAX_IMPORTED_TITLE_CHARS: usize = 200;

fn role_to_text(role: AlbumRole) -> &'static str {
    match role {
        AlbumRole::Viewer => "viewer",
        AlbumRole::Contributor => "contributor",
    }
}

fn text_to_role(text: &str) -> StorageResult<AlbumRole> {
    match text {
        "viewer" => Ok(AlbumRole::Viewer),
        "contributor" => Ok(AlbumRole::Contributor),
        other => Err(StorageError::Backend(
            format!("unknown album role: {other}").into(),
        )),
    }
}

pub(crate) async fn album_access(
    conn: &Connection,
    album: AlbumId,
    user: UserId,
) -> StorageResult<Option<AlbumAccess>> {
    let value = one_value(
        conn,
        "SELECT CASE WHEN a.owner_id = ?2 THEN 'owner' ELSE \
             (SELECT m.role FROM album_members m WHERE m.album_id = a.id AND m.user_id = ?2) END \
         FROM albums a WHERE a.id = ?1",
        vec![id(album.into_uuid()), id(user.into_uuid())],
    )
    .await?;
    Ok(match col_text_opt(&value)?.as_deref() {
        None => None,
        Some("owner") => Some(AlbumAccess::Owner),
        Some(role) => Some(text_to_role(role)?.into()),
    })
}

pub(crate) async fn album_cover(
    conn: &Connection,
    album: AlbumId,
    viewer: UserId,
) -> StorageResult<Option<PhotoAsset>> {
    if album_access(conn, album, viewer).await?.is_none() {
        return Ok(None);
    }
    Ok(assets_where(
        conn,
        "work_id = COALESCE(\
             (SELECT ai.work_id FROM album_items ai JOIN albums a ON a.id = ai.album_id \
                 JOIN photo_assets p ON p.work_id = ai.work_id \
                 WHERE ai.album_id = ?1 AND ai.work_id = a.cover_work_id AND p.trashed_at IS NULL \
                 AND p.locked = 0), \
             (SELECT ai.work_id FROM album_items ai JOIN photo_assets p ON p.work_id = ai.work_id \
                 WHERE ai.album_id = ?1 AND p.trashed_at IS NULL AND p.locked = 0 \
                 ORDER BY p.taken_at DESC, p.work_id DESC LIMIT 1))",
        vec![id(album.into_uuid())],
    )
    .await?
    .pop())
}

async fn record_activity(
    conn: &Connection,
    album: AlbumId,
    actor: UserId,
    kind: AlbumActivityKind,
    works: &[WorkId],
    at: OffsetDateTime,
) -> StorageResult<()> {
    let kind = match kind {
        AlbumActivityKind::Added => "added",
        AlbumActivityKind::Joined => "joined",
        AlbumActivityKind::Left => "left",
        // Read from the likes and comments themselves.
        AlbumActivityKind::Liked | AlbumActivityKind::Commented => {
            return Err(StorageError::InvalidInput(
                "likes and comments aren't recorded as activity".into(),
            ));
        }
    };
    let sample: Vec<String> = works
        .iter()
        .take(ACTIVITY_SAMPLE)
        .map(ToString::to_string)
        .collect();
    conn.execute(
        "INSERT INTO album_activity (id, album_id, actor_id, kind, work_ids, item_count, at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        vec![
            id(uuid::Uuid::now_v7()),
            id(album.into_uuid()),
            id(actor.into_uuid()),
            Value::Text(kind.to_string()),
            Value::Text(to_json(&sample)?),
            Value::Integer(i64::try_from(works.len()).unwrap_or(i64::MAX)),
            Value::Text(dt_to_text(at)?),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

async fn touch_album(conn: &Connection, album: AlbumId, at: OffsetDateTime) -> StorageResult<()> {
    conn.execute(
        "UPDATE albums SET updated_at = ?2 WHERE id = ?1",
        vec![id(album.into_uuid()), Value::Text(dt_to_text(at)?)],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

/// Whether `user` may change `album`'s items as it stands now, and whose
/// they may take out: `None` for any, as its owner.
async fn album_editor(
    conn: &Connection,
    album: AlbumId,
    user: UserId,
) -> StorageResult<Option<UserId>> {
    match album_access(conn, album, user).await? {
        Some(AlbumAccess::Owner) => Ok(None),
        Some(AlbumAccess::Contributor) => Ok(Some(user)),
        Some(AlbumAccess::Viewer) => Err(StorageError::Conflict(
            "you can see this album but not change it".into(),
        )),
        None => Err(StorageError::NotFound),
    }
}

/// Must run in a serial transaction: items reference works a purge could be
/// deleting, and `by`'s role is checked against a concurrent removal or
/// downgrade.
pub(crate) async fn add_album_items(
    conn: &Connection,
    album: AlbumId,
    by: UserId,
    works: &[WorkId],
    at: OffsetDateTime,
) -> StorageResult<Vec<WorkId>> {
    album_editor(conn, album, by).await?;
    let mut added = Vec::new();
    for chunk in works.chunks(CHUNK) {
        let mut params = vec![id(album.into_uuid()), id(by.into_uuid())];
        params.extend(chunk.iter().map(|w| id(w.into_uuid())));
        let fresh = work_ids(
            conn,
            &format!(
                "SELECT pa.work_id FROM photo_assets pa \
                 JOIN photo_libraries pl ON pl.library_id = pa.library_id \
                 WHERE pl.owner_id = ?2 AND pa.trashed_at IS NULL AND pa.locked = 0 AND pa.work_id IN ({}) \
                 AND NOT EXISTS (SELECT 1 FROM album_items ai \
                     WHERE ai.album_id = ?1 AND ai.work_id = pa.work_id)",
                placeholders(3, chunk.len())
            ),
            params,
        )
        .await?;
        for work in fresh {
            if added.contains(&work) {
                continue;
            }
            conn.execute(
                "INSERT INTO album_items (album_id, work_id, added_by, added_at) \
                 VALUES (?1, ?2, ?3, ?4)",
                vec![
                    id(album.into_uuid()),
                    id(work.into_uuid()),
                    id(by.into_uuid()),
                    Value::Text(dt_to_text(at)?),
                ],
            )
            .await
            .map_err(map_turso)?;
            added.push(work);
        }
    }
    if !added.is_empty() {
        record_activity(conn, album, by, AlbumActivityKind::Added, &added, at).await?;
        touch_album(conn, album, at).await?;
    }
    Ok(added)
}

/// Must run in a serial transaction: `by`'s role is checked against a
/// concurrent removal or downgrade.
pub(crate) async fn remove_album_items(
    conn: &Connection,
    album: AlbumId,
    by: UserId,
    works: &[WorkId],
) -> StorageResult<Vec<WorkId>> {
    let added_by = album_editor(conn, album, by).await?;
    let mut removed = Vec::new();
    for chunk in works.chunks(CHUNK) {
        let mut params = vec![
            id(album.into_uuid()),
            added_by.map_or(Value::Null, |u| id(u.into_uuid())),
        ];
        params.extend(chunk.iter().map(|w| id(w.into_uuid())));
        let filter = format!(
            "album_id = ?1 AND (?2 IS NULL OR added_by = ?2) AND work_id IN ({})",
            placeholders(3, chunk.len())
        );
        let found = work_ids(
            conn,
            &format!("SELECT work_id FROM album_items WHERE {filter}"),
            params.clone(),
        )
        .await?;
        conn.execute(&format!("DELETE FROM album_items WHERE {filter}"), params)
            .await
            .map_err(map_turso)?;
        removed.extend(found);
    }
    if !removed.is_empty() {
        touch_album(conn, album, OffsetDateTime::now_utc()).await?;
    }
    Ok(removed)
}

fn member_from_row(row: &Row) -> StorageResult<AlbumMember> {
    let get = |index| row.get_value(index).map_err(map_turso);
    Ok(AlbumMember {
        album_id: AlbumId::from_uuid(blob_to_uuid(col_blob(&get(0)?)?)?),
        user_id: user_id(&get(1)?)?,
        role: text_to_role(col_text(&get(2)?)?)?,
        added_at: text_to_dt(col_text(&get(3)?)?)?,
    })
}

async fn members_where(
    conn: &Connection,
    clause: &str,
    params: Vec<Value>,
) -> StorageResult<Vec<AlbumMember>> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT album_id, user_id, role, added_at FROM album_members WHERE {clause} \
                 ORDER BY added_at, user_id"
            ),
            params,
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(member_from_row(&row)?);
    }
    Ok(out)
}

pub(crate) async fn album_members(
    conn: &Connection,
    album: AlbumId,
) -> StorageResult<Vec<AlbumMember>> {
    members_where(conn, "album_id = ?1", vec![id(album.into_uuid())]).await
}

async fn member(
    conn: &Connection,
    album: AlbumId,
    user: UserId,
) -> StorageResult<Option<AlbumMember>> {
    Ok(members_where(
        conn,
        "album_id = ?1 AND user_id = ?2",
        vec![id(album.into_uuid()), id(user.into_uuid())],
    )
    .await?
    .pop())
}

/// Must run in a serial transaction: it checks the album's owner and the
/// member's account before writing.
pub(crate) async fn set_album_member(
    conn: &Connection,
    new: &AlbumMember,
) -> StorageResult<AlbumMember> {
    let album = get_album(conn, new.album_id)
        .await?
        .ok_or(StorageError::NotFound)?;
    if album.owner_id == new.user_id {
        return Err(StorageError::Conflict("the owner isn't a member".into()));
    }
    let known = one_value(
        conn,
        "SELECT EXISTS (SELECT 1 FROM users WHERE id = ?1)",
        vec![id(new.user_id.into_uuid())],
    )
    .await?;
    if col_int(&known)? == 0 {
        return Err(StorageError::NotFound);
    }
    if member(conn, new.album_id, new.user_id).await?.is_some() {
        conn.execute(
            "UPDATE album_members SET role = ?3 WHERE album_id = ?1 AND user_id = ?2",
            vec![
                id(new.album_id.into_uuid()),
                id(new.user_id.into_uuid()),
                Value::Text(role_to_text(new.role).to_string()),
            ],
        )
        .await
        .map_err(map_turso)?;
    } else {
        conn.execute(
            "INSERT INTO album_members (album_id, user_id, role, added_at) VALUES (?1, ?2, ?3, ?4)",
            vec![
                id(new.album_id.into_uuid()),
                id(new.user_id.into_uuid()),
                Value::Text(role_to_text(new.role).to_string()),
                Value::Text(dt_to_text(new.added_at)?),
            ],
        )
        .await
        .map_err(map_turso)?;
        record_activity(
            conn,
            new.album_id,
            new.user_id,
            AlbumActivityKind::Joined,
            &[],
            new.added_at,
        )
        .await?;
    }
    member(conn, new.album_id, new.user_id)
        .await?
        .ok_or(StorageError::NotFound)
}

/// Must run in a serial transaction: it deletes rows others reference.
pub(crate) async fn remove_album_member(
    conn: &Connection,
    album: AlbumId,
    user: UserId,
    at: OffsetDateTime,
) -> StorageResult<Option<AlbumMember>> {
    let Some(found) = member(conn, album, user).await? else {
        return Ok(None);
    };
    let params = vec![id(album.into_uuid()), id(user.into_uuid())];
    conn.execute(
        "DELETE FROM album_members WHERE album_id = ?1 AND user_id = ?2",
        params.clone(),
    )
    .await
    .map_err(map_turso)?;
    // What they added was shared with the album's people through them.
    conn.execute(
        "DELETE FROM album_items WHERE album_id = ?1 AND added_by = ?2",
        params,
    )
    .await
    .map_err(map_turso)?;
    record_activity(conn, album, user, AlbumActivityKind::Left, &[], at).await?;
    Ok(Some(found))
}

pub(crate) async fn album_activity(
    conn: &Connection,
    album: AlbumId,
    limit: u32,
) -> StorageResult<Vec<AlbumActivity>> {
    let mut rows = conn
        .query(
            "SELECT id, album_id, actor_id, kind, work_ids, item_count, at FROM album_activity \
             WHERE album_id = ?1 ORDER BY at DESC, id DESC LIMIT ?2",
            vec![
                id(album.into_uuid()),
                Value::Integer(i64::from(limit.max(1))),
            ],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let get = |index| row.get_value(index).map_err(map_turso);
        let sample: Vec<uuid::Uuid> = parse_json(col_text(&get(4)?)?)?;
        out.push(AlbumActivity {
            id: blob_to_uuid(col_blob(&get(0)?)?)?,
            album_id: AlbumId::from_uuid(blob_to_uuid(col_blob(&get(1)?)?)?),
            actor_id: user_id(&get(2)?)?,
            kind: match col_text(&get(3)?)? {
                "added" => AlbumActivityKind::Added,
                "joined" => AlbumActivityKind::Joined,
                "left" => AlbumActivityKind::Left,
                other => {
                    return Err(StorageError::Backend(
                        format!("unknown album activity: {other}").into(),
                    ));
                }
            },
            work_ids: sample.into_iter().map(WorkId::from_uuid).collect(),
            item_count: count(&get(5)?)?,
            at: text_to_dt(col_text(&get(6)?)?)?,
            comment: None,
        });
    }
    Ok(out)
}

// ---- Partner sharing ---------------------------------------------------

const PARTNER_COLUMNS: &str = "owner_id, partner_id, since, in_timeline, created_at";

async fn partner_shares_where(
    conn: &Connection,
    clause: &str,
    params: Vec<Value>,
) -> StorageResult<Vec<PartnerShare>> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT {PARTNER_COLUMNS} FROM partner_shares WHERE {clause} \
                 ORDER BY created_at, owner_id"
            ),
            params,
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let get = |index| row.get_value(index).map_err(map_turso);
        out.push(PartnerShare {
            owner_id: user_id(&get(0)?)?,
            partner_id: user_id(&get(1)?)?,
            since: time_opt(&get(2)?)?,
            in_timeline: col_int(&get(3)?)? != 0,
            created_at: text_to_dt(col_text(&get(4)?)?)?,
            people: Vec::new(),
        });
    }
    drop(rows);
    for share in &mut out {
        let mut rows = conn
            .query(
                "SELECT spp.cluster_id FROM partner_shares sps \
                 JOIN partner_share_people spp ON spp.owner_id = sps.owner_id \
                 WHERE sps.owner_id = ?1 AND sps.people_only = 1 ORDER BY spp.cluster_id",
                vec![id(share.owner_id.into_uuid())],
            )
            .await
            .map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            share
                .people
                .push(PhotoClusterId::from_uuid(blob_to_uuid(col_blob(
                    &row.get_value(0).map_err(map_turso)?,
                )?)?));
        }
    }
    Ok(out)
}

pub(crate) async fn partner_share_of(
    conn: &Connection,
    owner: UserId,
) -> StorageResult<Option<PartnerShare>> {
    Ok(
        partner_shares_where(conn, "owner_id = ?1", vec![id(owner.into_uuid())])
            .await?
            .pop(),
    )
}

pub(crate) async fn partner_shares_to(
    conn: &Connection,
    partner: UserId,
) -> StorageResult<Vec<PartnerShare>> {
    partner_shares_where(conn, "partner_id = ?1", vec![id(partner.into_uuid())]).await
}

/// Must run in a serial transaction: it checks both accounts and what the
/// owner shared before writing.
pub(crate) async fn set_partner_share(
    conn: &Connection,
    share: &PartnerShare,
) -> StorageResult<PartnerShare> {
    if share.owner_id == share.partner_id {
        return Err(StorageError::InvalidInput(
            "a library is shared with someone else".into(),
        ));
    }
    let known = one_value(
        conn,
        "SELECT (SELECT COUNT(*) FROM users WHERE id IN (?1, ?2))",
        vec![
            id(share.owner_id.into_uuid()),
            id(share.partner_id.into_uuid()),
        ],
    )
    .await?;
    if col_int(&known)? != 2 {
        return Err(StorageError::NotFound);
    }
    let before = partner_share_of(conn, share.owner_id).await?;
    let same_partner = before
        .as_ref()
        .is_some_and(|b| b.partner_id == share.partner_id);
    let (in_timeline, created_at) = match &before {
        Some(before) if same_partner => (before.in_timeline, before.created_at),
        _ => (false, share.created_at),
    };
    // A new partner starts without where photos were taken, whatever the
    // last one was shown.
    let share_location =
        same_partner && super::photo_privacy::partner_shares_location(conn, share.owner_id).await?;
    conn.execute(
        "DELETE FROM partner_shares WHERE owner_id = ?1",
        vec![id(share.owner_id.into_uuid())],
    )
    .await
    .map_err(map_turso)?;
    conn.execute(
        &format!(
            "INSERT INTO partner_shares ({PARTNER_COLUMNS}, people_only, share_location) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)"
        ),
        vec![
            id(share.owner_id.into_uuid()),
            id(share.partner_id.into_uuid()),
            opt_time(share.since)?,
            Value::Integer(i64::from(in_timeline)),
            Value::Text(dt_to_text(created_at)?),
            Value::Integer(i64::from(!share.people.is_empty())),
            Value::Integer(i64::from(share_location)),
        ],
    )
    .await
    .map_err(map_turso)?;
    let mut people = share.people.clone();
    people.sort_by_key(|cluster| cluster.into_uuid());
    people.dedup();
    for cluster in &people {
        // Only the owner's own people: a cluster of anyone else's library is
        // as good as missing.
        let added = conn
            .execute(
                "INSERT OR IGNORE INTO partner_share_people (owner_id, cluster_id) \
                 SELECT ?1, c.id FROM photo_clusters c \
                 JOIN photo_libraries pl ON pl.library_id = c.library_id \
                 WHERE c.id = ?2 AND pl.owner_id = ?1",
                vec![id(share.owner_id.into_uuid()), id(cluster.into_uuid())],
            )
            .await
            .map_err(map_turso)?;
        if added == 0 {
            return Err(StorageError::NotFound);
        }
    }
    partner_share_of(conn, share.owner_id)
        .await?
        .ok_or(StorageError::NotFound)
}

/// Must run in a serial transaction: it rewrites the share it reads.
pub(crate) async fn set_partner_share_people(
    conn: &Connection,
    owner: UserId,
    partner: UserId,
    people: &[PhotoClusterId],
) -> StorageResult<Option<PartnerShare>> {
    let Some(share) = partner_share_of(conn, owner)
        .await?
        .filter(|share| share.partner_id == partner)
    else {
        return Ok(None);
    };
    set_partner_share(
        conn,
        &PartnerShare {
            people: people.to_vec(),
            ..share
        },
    )
    .await
    .map(Some)
}

pub(crate) async fn delete_partner_share(
    conn: &Connection,
    owner: UserId,
    partner: UserId,
) -> StorageResult<Option<PartnerShare>> {
    let found = partner_share_of(conn, owner)
        .await?
        .filter(|share| share.partner_id == partner);
    if found.is_some() {
        conn.execute(
            "DELETE FROM partner_shares WHERE owner_id = ?1 AND partner_id = ?2",
            vec![id(owner.into_uuid()), id(partner.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(found)
}

pub(crate) async fn set_partner_in_timeline(
    conn: &Connection,
    owner: UserId,
    partner: UserId,
    in_timeline: bool,
) -> StorageResult<Option<PartnerShare>> {
    conn.execute(
        "UPDATE partner_shares SET in_timeline = ?3 WHERE owner_id = ?1 AND partner_id = ?2",
        vec![
            id(owner.into_uuid()),
            id(partner.into_uuid()),
            Value::Integer(i64::from(in_timeline)),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(partner_share_of(conn, owner)
        .await?
        .filter(|share| share.partner_id == partner))
}

// ---- Public links ------------------------------------------------------

/// What a link shows: its album's items, or its own photos still in its
/// owner's library, trashed and locked ones aside. Binds the link at `?1`.
const LINK_ITEMS: &str = "trashed_at IS NULL AND locked = 0 AND (\
     work_id IN (SELECT ai.work_id FROM share_links l JOIN album_items ai ON ai.album_id = l.album_id \
         WHERE l.id = ?1) \
     OR work_id IN (SELECT sla.work_id FROM share_links l \
         JOIN share_link_assets sla ON sla.link_id = l.id \
         JOIN photo_libraries pl ON pl.owner_id = l.owner_id \
         WHERE l.id = ?1 AND l.album_id IS NULL AND pl.library_id = photo_assets.library_id))";

const LINK_COLUMNS: &str = "l.id, l.owner_id, l.album_id, l.title, l.created_at, l.expires_at, \
     l.password_hash, l.allow_download";

fn link_from_row(row: &Row) -> StorageResult<ShareLink> {
    let get = |index| row.get_value(index).map_err(map_turso);
    Ok(ShareLink {
        id: ShareLinkId::from_uuid(blob_to_uuid(col_blob(&get(0)?)?)?),
        owner_id: user_id(&get(1)?)?,
        album_id: col_blob_opt(&get(2)?)?
            .map(|b| blob_to_uuid(&b).map(AlbumId::from_uuid))
            .transpose()?,
        title: col_text_opt(&get(3)?)?,
        created_at: text_to_dt(col_text(&get(4)?)?)?,
        expires_at: time_opt(&get(5)?)?,
        password_hash: col_text_opt(&get(6)?)?,
        allow_download: col_int(&get(7)?)? != 0,
        item_count: 0,
    })
}

async fn link_item_count(conn: &Connection, link: ShareLinkId) -> StorageResult<u32> {
    count(
        &one_value(
            conn,
            &format!("SELECT COUNT(*) FROM photo_assets WHERE {LINK_ITEMS}"),
            vec![id(link.into_uuid())],
        )
        .await?,
    )
}

async fn links_where(
    conn: &Connection,
    clause: &str,
    params: Vec<Value>,
) -> StorageResult<Vec<ShareLink>> {
    let mut rows = conn
        .query(
            &format!("SELECT {LINK_COLUMNS} FROM share_links l WHERE {clause}"),
            params,
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(link_from_row(&row)?);
    }
    drop(rows);
    for link in &mut out {
        link.item_count = link_item_count(conn, link.id).await?;
    }
    Ok(out)
}

/// Must run in a serial transaction: its photos reference works a purge could
/// be deleting.
pub(crate) async fn create_link(
    conn: &Connection,
    link: &ShareLink,
    works: &[WorkId],
) -> StorageResult<()> {
    if let Some(album) = link.album_id {
        let owned = get_album(conn, album)
            .await?
            .is_some_and(|a| a.owner_id == link.owner_id);
        if !owned {
            return Err(StorageError::InvalidInput(
                "a link shows an album of its owner's".into(),
            ));
        }
    }
    let changed = conn
        .execute(
            "INSERT INTO share_links (id, owner_id, album_id, title, created_at, expires_at, \
                 password_hash, allow_download) \
             SELECT ?1, id, ?3, ?4, ?5, ?6, ?7, ?8 FROM users WHERE id = ?2",
            vec![
                id(link.id.into_uuid()),
                id(link.owner_id.into_uuid()),
                link.album_id.map_or(Value::Null, |a| id(a.into_uuid())),
                opt_text(link.title.clone()),
                Value::Text(dt_to_text(link.created_at)?),
                opt_time(link.expires_at)?,
                opt_text(link.password_hash.clone()),
                Value::Integer(i64::from(link.allow_download)),
            ],
        )
        .await
        .map_err(map_turso)?;
    if changed == 0 {
        return Err(StorageError::NotFound);
    }
    if link.album_id.is_none() {
        for chunk in works.chunks(CHUNK) {
            let mut params = vec![id(link.id.into_uuid()), id(link.owner_id.into_uuid())];
            params.extend(chunk.iter().map(|w| id(w.into_uuid())));
            conn.execute(
                &format!(
                    "INSERT INTO share_link_assets (link_id, work_id) \
                     SELECT ?1, pa.work_id FROM photo_assets pa \
                     JOIN photo_libraries pl ON pl.library_id = pa.library_id \
                     WHERE pl.owner_id = ?2 AND pa.locked = 0 AND pa.work_id IN ({}) \
                     ON CONFLICT(link_id, work_id) DO NOTHING",
                    placeholders(3, chunk.len())
                ),
                params,
            )
            .await
            .map_err(map_turso)?;
        }
    }
    Ok(())
}

pub(crate) async fn get_link(
    conn: &Connection,
    link: ShareLinkId,
) -> StorageResult<Option<ShareLink>> {
    Ok(links_where(conn, "l.id = ?1", vec![id(link.into_uuid())])
        .await?
        .pop())
}

pub(crate) async fn links_of(conn: &Connection, owner: UserId) -> StorageResult<Vec<ShareLink>> {
    links_where(
        conn,
        "l.owner_id = ?1 ORDER BY l.created_at DESC, l.id DESC",
        vec![id(owner.into_uuid())],
    )
    .await
}

pub(crate) async fn update_link(conn: &Connection, link: &ShareLink) -> StorageResult<ShareLink> {
    let changed = conn
        .execute(
            "UPDATE share_links SET expires_at = ?2, allow_download = ?3 WHERE id = ?1",
            vec![
                id(link.id.into_uuid()),
                opt_time(link.expires_at)?,
                Value::Integer(i64::from(link.allow_download)),
            ],
        )
        .await
        .map_err(map_turso)?;
    if changed == 0 {
        return Err(StorageError::NotFound);
    }
    get_link(conn, link.id).await?.ok_or(StorageError::NotFound)
}

/// Must run in a serial transaction: rows reference the link.
pub(crate) async fn delete_link(
    conn: &Connection,
    link: ShareLinkId,
) -> StorageResult<Option<ShareLink>> {
    let found = get_link(conn, link).await?;
    if found.is_some() {
        conn.execute(
            "DELETE FROM share_links WHERE id = ?1",
            vec![id(link.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(found)
}

pub(crate) async fn link_assets(
    conn: &Connection,
    link: ShareLinkId,
) -> StorageResult<Vec<PhotoAsset>> {
    assets_where(
        conn,
        &format!("{LINK_ITEMS} ORDER BY taken_at DESC, work_id DESC"),
        vec![id(link.into_uuid())],
    )
    .await
}

pub(crate) async fn link_asset(
    conn: &Connection,
    link: ShareLinkId,
    work: WorkId,
) -> StorageResult<Option<PhotoAsset>> {
    Ok(assets_where(
        conn,
        &format!("work_id = ?2 AND {LINK_ITEMS}"),
        vec![id(link.into_uuid()), id(work.into_uuid())],
    )
    .await?
    .pop())
}
