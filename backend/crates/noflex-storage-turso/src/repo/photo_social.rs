// SPDX-License-Identifier: AGPL-3.0-only

//! Likes and comments in shared albums, the album's activity feed they join,
//! and what's new for each of its people.

use std::collections::HashMap;

use noflex_core::{AlbumCommentId, AlbumId, ShareLinkId, UserId, WorkId};
use noflex_storage::{
    error::{StorageError, StorageResult},
    photo_sharing::{ACTIVITY_SAMPLE, AlbumActivity, AlbumActivityKind},
    photo_social::{AlbumComment, AlbumLike, AlbumUnread, MAX_COMMENT_CHARS},
};
use time::OffsetDateTime;
use turso::{Connection, Row, Value};

use super::{
    photo_sharing::{album_access, album_activity},
    photos::id,
};
use crate::{
    convert::{blob_to_uuid, col_blob, col_blob_opt, col_int, col_text, dt_to_text, text_to_dt},
    error::map_turso,
};

/// Whether row `x`'s photo, if it's about one, is one album `x.album_id`
/// shows now: still in it, and neither trashed nor locked.
const SHOWN: &str = "(x.work_id IS NULL OR EXISTS (SELECT 1 FROM album_items si \
     JOIN photo_assets sp ON sp.work_id = si.work_id \
     WHERE si.album_id = x.album_id AND si.work_id = x.work_id \
     AND sp.trashed_at IS NULL AND sp.locked = 0))";

/// Whether the user in column `who` is album `x.album_id`'s owner or member.
fn in_album(who: &str) -> String {
    format!(
        "(EXISTS (SELECT 1 FROM albums ia WHERE ia.id = x.album_id AND ia.owner_id = {who}) \
         OR EXISTS (SELECT 1 FROM album_members im WHERE im.album_id = x.album_id \
             AND im.user_id = {who}))"
    )
}

fn uuid_of(value: &Value) -> StorageResult<uuid::Uuid> {
    blob_to_uuid(col_blob(value)?)
}

fn work_of(value: &Value) -> StorageResult<Option<WorkId>> {
    col_blob_opt(value)?
        .map(|b| blob_to_uuid(&b).map(WorkId::from_uuid))
        .transpose()
}

fn opt_work(work: Option<WorkId>) -> Value {
    work.map_or(Value::Null, |w| id(w.into_uuid()))
}

/// `c.work_id` is `work`'s, bound at `?{param}`, or null for the album.
fn about(work: Option<WorkId>, alias: &str, param: usize) -> String {
    match work {
        Some(_) => format!("{alias}.work_id = ?{param}"),
        None => format!("{alias}.work_id IS NULL AND ?{param} IS NULL"),
    }
}

async fn one_value(conn: &Connection, sql: &str, params: Vec<Value>) -> StorageResult<Value> {
    let mut rows = conn.query(sql, params).await.map_err(map_turso)?;
    match rows.next().await.map_err(map_turso)? {
        Some(row) => row.get_value(0).map_err(map_turso),
        None => Ok(Value::Null),
    }
}

/// Whether `album` shows `work` now.
async fn shows(conn: &Connection, album: AlbumId, work: WorkId) -> StorageResult<bool> {
    Ok(col_int(
        &one_value(
            conn,
            "SELECT EXISTS (SELECT 1 FROM album_items si \
                 JOIN photo_assets sp ON sp.work_id = si.work_id \
                 WHERE si.album_id = ?1 AND si.work_id = ?2 \
                 AND sp.trashed_at IS NULL AND sp.locked = 0)",
            vec![id(album.into_uuid()), id(work.into_uuid())],
        )
        .await?,
    )? != 0)
}

/// Checks `user` may like or comment on `album`, or `work` in it.
async fn check_reach(
    conn: &Connection,
    album: AlbumId,
    work: Option<WorkId>,
    user: UserId,
) -> StorageResult<()> {
    if album_access(conn, album, user).await?.is_none() {
        return Err(StorageError::NotFound);
    }
    if let Some(work) = work
        && !shows(conn, album, work).await?
    {
        return Err(StorageError::NotFound);
    }
    Ok(())
}

// ---- Likes -------------------------------------------------------------

/// Must run in a serial transaction: it checks membership and the photo
/// before writing.
pub(crate) async fn set_like(
    conn: &Connection,
    album: AlbumId,
    work: Option<WorkId>,
    user: UserId,
    liked: bool,
    at: OffsetDateTime,
) -> StorageResult<()> {
    let target = id(work.map_or(album.into_uuid(), WorkId::into_uuid));
    if !liked {
        if album_access(conn, album, user).await?.is_none() {
            return Err(StorageError::NotFound);
        }
        conn.execute(
            "DELETE FROM album_likes WHERE album_id = ?1 AND target = ?2 AND user_id = ?3",
            vec![id(album.into_uuid()), target, id(user.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
        return Ok(());
    }
    check_reach(conn, album, work, user).await?;
    conn.execute(
        "INSERT INTO album_likes (album_id, target, work_id, user_id, id, at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT(album_id, target, user_id) DO NOTHING",
        vec![
            id(album.into_uuid()),
            target,
            opt_work(work),
            id(user.into_uuid()),
            id(uuid::Uuid::now_v7()),
            Value::Text(dt_to_text(at)?),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

fn like_from_row(row: &Row) -> StorageResult<AlbumLike> {
    let get = |index| row.get_value(index).map_err(map_turso);
    Ok(AlbumLike {
        id: uuid_of(&get(0)?)?,
        album_id: AlbumId::from_uuid(uuid_of(&get(1)?)?),
        work_id: work_of(&get(2)?)?,
        user_id: UserId::from_uuid(uuid_of(&get(3)?)?),
        at: text_to_dt(col_text(&get(4)?)?)?,
    })
}

/// Likes in `album` that count now, matching `clause` (aliased `x`).
async fn likes_where(
    conn: &Connection,
    clause: &str,
    params: Vec<Value>,
) -> StorageResult<Vec<AlbumLike>> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT x.id, x.album_id, x.work_id, x.user_id, x.at FROM album_likes x \
                 WHERE {SHOWN} AND {} AND {clause}",
                in_album("x.user_id")
            ),
            params,
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(like_from_row(&row)?);
    }
    Ok(out)
}

pub(crate) async fn likes(
    conn: &Connection,
    album: AlbumId,
    work: Option<WorkId>,
    viewer: UserId,
) -> StorageResult<Vec<AlbumLike>> {
    if album_access(conn, album, viewer).await?.is_none() {
        return Ok(Vec::new());
    }
    likes_where(
        conn,
        &format!(
            "x.album_id = ?1 AND {} ORDER BY x.at, x.id",
            about(work, "x", 2)
        ),
        vec![id(album.into_uuid()), opt_work(work)],
    )
    .await
}

// ---- Comments ----------------------------------------------------------

fn comment_columns() -> String {
    format!(
        "x.id, x.album_id, x.work_id, x.author_id, x.body, x.at, NOT {}, a.owner_id",
        in_album("x.author_id")
    )
}

fn comment_from_row(row: &Row) -> StorageResult<AlbumComment> {
    let get = |index| row.get_value(index).map_err(map_turso);
    Ok(AlbumComment {
        id: AlbumCommentId::from_uuid(uuid_of(&get(0)?)?),
        album_id: AlbumId::from_uuid(uuid_of(&get(1)?)?),
        work_id: work_of(&get(2)?)?,
        author_id: UserId::from_uuid(uuid_of(&get(3)?)?),
        body: col_text(&get(4)?)?.to_string(),
        at: text_to_dt(col_text(&get(5)?)?)?,
        former_member: col_int(&get(6)?)? != 0,
        album_owner_id: UserId::from_uuid(uuid_of(&get(7)?)?),
    })
}

/// Comments matching `clause` (aliased `x`, its album `a`).
async fn comments_where(
    conn: &Connection,
    clause: &str,
    params: Vec<Value>,
) -> StorageResult<Vec<AlbumComment>> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT {} FROM album_comments x JOIN albums a ON a.id = x.album_id WHERE {clause}",
                comment_columns()
            ),
            params,
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(comment_from_row(&row)?);
    }
    Ok(out)
}

async fn get_comment(
    conn: &Connection,
    comment: AlbumCommentId,
) -> StorageResult<Option<AlbumComment>> {
    Ok(comments_where(
        conn,
        &format!("x.id = ?1 AND {SHOWN}"),
        vec![id(comment.into_uuid())],
    )
    .await?
    .pop())
}

/// Must run in a serial transaction: it checks membership and the photo
/// before writing.
pub(crate) async fn add_comment(
    conn: &Connection,
    comment: &AlbumComment,
) -> StorageResult<AlbumComment> {
    let body = comment.body.trim();
    if body.is_empty() || body.chars().count() > MAX_COMMENT_CHARS {
        return Err(StorageError::InvalidInput(format!(
            "a comment is 1 to {MAX_COMMENT_CHARS} characters"
        )));
    }
    check_reach(conn, comment.album_id, comment.work_id, comment.author_id).await?;
    conn.execute(
        "INSERT INTO album_comments (id, album_id, work_id, author_id, body, at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        vec![
            id(comment.id.into_uuid()),
            id(comment.album_id.into_uuid()),
            opt_work(comment.work_id),
            id(comment.author_id.into_uuid()),
            Value::Text(body.to_string()),
            Value::Text(dt_to_text(comment.at)?),
        ],
    )
    .await
    .map_err(map_turso)?;
    get_comment(conn, comment.id)
        .await?
        .ok_or(StorageError::NotFound)
}

pub(crate) async fn comments(
    conn: &Connection,
    album: AlbumId,
    work: Option<WorkId>,
    viewer: UserId,
    limit: u32,
) -> StorageResult<Vec<AlbumComment>> {
    if album_access(conn, album, viewer).await?.is_none() {
        return Ok(Vec::new());
    }
    let mut out = comments_where(
        conn,
        &format!(
            "x.album_id = ?1 AND {} AND {SHOWN} ORDER BY x.at DESC, x.id DESC LIMIT ?3",
            about(work, "x", 2)
        ),
        vec![
            id(album.into_uuid()),
            opt_work(work),
            Value::Integer(i64::from(limit.max(1))),
        ],
    )
    .await?;
    out.reverse();
    Ok(out)
}

/// Must run in a serial transaction: who may delete depends on the album.
pub(crate) async fn delete_comment(
    conn: &Connection,
    comment: AlbumCommentId,
    by: UserId,
) -> StorageResult<Option<AlbumComment>> {
    let Some(found) = get_comment(conn, comment).await? else {
        return Ok(None);
    };
    if album_access(conn, found.album_id, by).await?.is_none() {
        return Ok(None);
    }
    if by != found.author_id && by != found.album_owner_id {
        return Err(StorageError::Conflict(
            "only its author or the album's owner deletes a comment".into(),
        ));
    }
    conn.execute(
        "DELETE FROM album_comments WHERE id = ?1",
        vec![id(comment.into_uuid())],
    )
    .await
    .map_err(map_turso)?;
    Ok(Some(found))
}

// ---- The feed, and what's new ------------------------------------------

pub(crate) async fn feed(
    conn: &Connection,
    album: AlbumId,
    limit: u32,
) -> StorageResult<Vec<AlbumActivity>> {
    let limit = limit.max(1);
    let mut out = album_activity(conn, album, limit).await?;
    let newest = |clause: &str| format!("x.album_id = ?1 AND {clause} ORDER BY x.at DESC LIMIT ?2");
    let params = vec![id(album.into_uuid()), Value::Integer(i64::from(limit))];
    for comment in comments_where(conn, &newest(SHOWN), params.clone()).await? {
        out.push(AlbumActivity {
            id: comment.id.into_uuid(),
            album_id: album,
            actor_id: comment.author_id,
            kind: AlbumActivityKind::Commented,
            work_ids: comment.work_id.into_iter().collect(),
            item_count: u32::from(comment.work_id.is_some()),
            at: comment.at,
            comment: Some(comment),
        });
    }
    for like in likes_where(conn, &newest("1 = 1"), params).await? {
        out.push(AlbumActivity {
            id: like.id,
            album_id: album,
            actor_id: like.user_id,
            kind: AlbumActivityKind::Liked,
            work_ids: like.work_id.into_iter().take(ACTIVITY_SAMPLE).collect(),
            item_count: u32::from(like.work_id.is_some()),
            at: like.at,
            comment: None,
        });
    }
    out.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.id.cmp(&a.id)));
    out.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
    Ok(out)
}

pub(crate) async fn mark_seen(
    conn: &Connection,
    album: AlbumId,
    user: UserId,
    at: OffsetDateTime,
) -> StorageResult<()> {
    if album_access(conn, album, user).await?.is_none() {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO album_reads (album_id, user_id, seen_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT(album_id, user_id) DO UPDATE SET seen_at = excluded.seen_at \
         WHERE excluded.seen_at > album_reads.seen_at",
        vec![
            id(album.into_uuid()),
            id(user.into_uuid()),
            Value::Text(dt_to_text(at)?),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

/// What's new for `user` in the requested albums they own or have joined.
pub(crate) async fn unread_many(
    conn: &Connection,
    user: UserId,
    albums: &[AlbumId],
) -> StorageResult<HashMap<AlbumId, AlbumUnread>> {
    let mut out = HashMap::new();
    let user = id(user.into_uuid());
    for chunk in albums.chunks(200) {
        let ids = (2..2 + chunk.len())
            .map(|i| format!("(?{i})"))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "WITH requested(id) AS (VALUES {ids}), \
             visible(id, seen_at, since) AS (\
                 SELECT a.id, r.seen_at, COALESCE(r.seen_at, m.added_at, a.created_at) \
                 FROM requested q CROSS JOIN albums a ON a.id = q.id \
                 LEFT JOIN album_members m INDEXED BY sqlite_autoindex_album_members_1 \
                     ON m.album_id = a.id AND m.user_id = ?1 \
                 LEFT JOIN album_reads r ON r.album_id = a.id AND r.user_id = ?1 \
                 WHERE a.owner_id = ?1 OR m.user_id IS NOT NULL\
             ) \
             SELECT v.id, v.seen_at, v.since, \
                 (SELECT COUNT(*) FROM album_activity x INDEXED BY album_activity_album \
                  WHERE x.album_id = v.id AND x.at > v.since AND x.actor_id != ?1), \
                 (SELECT COUNT(*) FROM album_comments x INDEXED BY album_comments_album \
                  WHERE x.album_id = v.id AND x.at > v.since AND x.author_id != ?1 AND {SHOWN}), \
                 (SELECT COUNT(*) FROM album_likes x INDEXED BY sqlite_autoindex_album_likes_2 \
                  WHERE x.album_id = v.id AND x.at > v.since AND x.user_id != ?1 AND {SHOWN} AND {}) \
             FROM visible v",
            in_album("x.user_id")
        );
        let mut params = vec![user.clone()];
        params.extend(chunk.iter().map(|album| id(album.into_uuid())));
        let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            let get = |index| row.get_value(index).map_err(map_turso);
            let album = AlbumId::from_uuid(uuid_of(&get(0)?)?);
            let last_seen_at = match get(1)? {
                Value::Null => None,
                value => Some(text_to_dt(col_text(&value)?)?),
            };
            let since = text_to_dt(col_text(&get(2)?)?)?;
            let count = |index| {
                Ok::<_, StorageError>(u32::try_from(col_int(&get(index)?)?).unwrap_or(u32::MAX))
            };
            out.insert(
                album,
                AlbumUnread {
                    last_seen_at,
                    since,
                    count: count(3)?
                        .saturating_add(count(4)?)
                        .saturating_add(count(5)?),
                },
            );
        }
    }
    Ok(out)
}

// ---- Public links ------------------------------------------------------

/// Must run in a serial transaction: it checks the link is an album's.
pub(crate) async fn set_link_comments(
    conn: &Connection,
    link: ShareLinkId,
    show: bool,
) -> StorageResult<()> {
    let link_param = id(link.into_uuid());
    if !show {
        conn.execute(
            "DELETE FROM share_link_comments WHERE link_id = ?1",
            vec![link_param],
        )
        .await
        .map_err(map_turso)?;
        return Ok(());
    }
    let album = one_value(
        conn,
        "SELECT album_id FROM share_links WHERE id = ?1",
        vec![link_param.clone()],
    )
    .await?;
    match album {
        Value::Null if !link_exists(conn, link).await? => return Err(StorageError::NotFound),
        Value::Null => {
            return Err(StorageError::InvalidInput(
                "only an album's link shows comments".into(),
            ));
        }
        _ => {}
    }
    conn.execute(
        "INSERT INTO share_link_comments (link_id) VALUES (?1) ON CONFLICT(link_id) DO NOTHING",
        vec![link_param],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

async fn link_exists(conn: &Connection, link: ShareLinkId) -> StorageResult<bool> {
    Ok(col_int(
        &one_value(
            conn,
            "SELECT EXISTS (SELECT 1 FROM share_links WHERE id = ?1)",
            vec![id(link.into_uuid())],
        )
        .await?,
    )? != 0)
}

pub(crate) async fn link_shows_comments(
    conn: &Connection,
    link: ShareLinkId,
) -> StorageResult<bool> {
    Ok(col_int(
        &one_value(
            conn,
            "SELECT EXISTS (SELECT 1 FROM share_link_comments WHERE link_id = ?1)",
            vec![id(link.into_uuid())],
        )
        .await?,
    )? != 0)
}

pub(crate) async fn link_comments(
    conn: &Connection,
    link: ShareLinkId,
    limit: u32,
) -> StorageResult<Vec<AlbumComment>> {
    let mut out = comments_where(
        conn,
        &format!(
            "x.album_id = (SELECT l.album_id FROM share_links l \
                 JOIN share_link_comments slc ON slc.link_id = l.id WHERE l.id = ?1) \
             AND {SHOWN} ORDER BY x.at DESC, x.id DESC LIMIT ?2"
        ),
        vec![
            id(link.into_uuid()),
            Value::Integer(i64::from(limit.max(1))),
        ],
    )
    .await?;
    out.reverse();
    Ok(out)
}
