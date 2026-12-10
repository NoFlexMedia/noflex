// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{EditionId, LibraryId, PlayTarget, PlaylistId, UserId, WorkId};
use noflex_storage::{
    RequestUser,
    domain::{Playlist, PlaylistAccess, PlaylistShare},
    error::{StorageError, StorageResult},
    playlists::TrackFile,
    query::{ITEM_PAGE_MAX, ItemPage, PageCursor},
};
use turso::{Connection, Value};

use crate::{
    convert::{
        blob_to_uuid, col_blob, col_int, col_int_opt, col_text, col_text_opt, dt_to_text,
        text_to_dt, uuid_to_blob,
    },
    error::{backend_msg, map_turso},
};

const INSERT: &str = "INSERT INTO playlists (\
    id, owner_id, title, overview, created_at, updated_at, smart_json\
) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)";

const UPDATE: &str = "UPDATE playlists SET \
    owner_id = ?2, title = ?3, overview = ?4, created_at = ?5, updated_at = ?6, smart_json = ?7 \
    WHERE id = ?1";

const COLUMNS: &str = "id, owner_id, title, overview, created_at, updated_at, smart_json, version";

const LIST_FOR_OWNER: &str = "WHERE owner_id = ?1 AND (?2 IS NULL OR title > ?2 OR (title = ?2 AND id > ?3)) \
    ORDER BY title, id LIMIT ?4";

// A listener has a few playlists shared with them, so sorting them is cheap.
const LIST_SHARED: &str = "SELECT p.id, p.owner_id, p.title, p.overview, p.created_at, \
    p.updated_at, p.smart_json, p.version \
    FROM playlist_shares s INDEXED BY playlist_shares_user \
    CROSS JOIN playlists p ON p.id = s.playlist_id \
    WHERE s.user_id = ?1 AND (?2 IS NULL OR p.title > ?2 OR (p.title = ?2 AND p.id > ?3)) \
    ORDER BY p.title, p.id LIMIT ?4";

const WORK_EXISTS: &str = "SELECT 1 FROM works WHERE id = ?1";
const EDITION_EXISTS: &str = "SELECT 1 FROM editions WHERE id = ?1";

const DELETE: &str = "DELETE FROM playlists WHERE id = ?1";

const DELETE_ITEMS: &str = "DELETE FROM playlist_items WHERE playlist_id = ?1";

const INSERT_ITEM: &str = "INSERT INTO playlist_items (playlist_id, target_kind, target_id, position) \
    VALUES (?1, ?2, ?3, ?4)";

/// The principal's id is `?5`, which every item query binds: only the items
/// they can see. Who may read the playlist at all is checked before.
fn item_sql(select: &str, cursor_clause: &str, limit_clause: &str) -> String {
    let access = crate::repo::restrictions::accessible_work_predicate("w", 5);
    format!(
        "SELECT {select} FROM playlist_items pi \
         LEFT JOIN editions e ON pi.target_kind = 'edition' AND e.id = pi.target_id \
         JOIN works w ON w.id = CASE WHEN pi.target_kind = 'work' THEN pi.target_id ELSE e.work_id END \
         WHERE pi.playlist_id = ?1 {cursor_clause} AND {access} {limit_clause}"
    )
}

const APPEND_ITEM: &str = "INSERT OR IGNORE INTO playlist_items \
    (playlist_id, target_kind, target_id, position) \
    SELECT ?1, ?2, ?3, COALESCE(MAX(position), -1) + 1 \
    FROM playlist_items WHERE playlist_id = ?1";

fn encode_cursor(position: i64, target: PlayTarget) -> PageCursor {
    let kind = match target {
        PlayTarget::Work(_) => 'w',
        PlayTarget::Edition(_) => 'e',
    };
    PageCursor(format!(
        "{position:016x}{kind}{}",
        target.id_uuid().simple()
    ))
}

fn decode_cursor(cursor: &PageCursor) -> StorageResult<(i64, &'static str, uuid::Uuid)> {
    if cursor.0.len() != 49 || !cursor.0.is_ascii() {
        return Err(StorageError::InvalidInput(
            "invalid playlist item cursor".to_string(),
        ));
    }
    let position = i64::from_str_radix(&cursor.0[..16], 16)
        .map_err(|_| StorageError::InvalidInput("invalid playlist item cursor".to_string()))?;
    if position < 0 {
        return Err(StorageError::InvalidInput(
            "invalid playlist item cursor".to_string(),
        ));
    }
    let id = uuid::Uuid::parse_str(&cursor.0[17..])
        .map_err(|_| StorageError::InvalidInput("invalid playlist item cursor".to_string()))?;
    let (kind, target) = match &cursor.0[16..17] {
        "w" => ("work", PlayTarget::Work(WorkId::from_uuid(id))),
        "e" => ("edition", PlayTarget::Edition(EditionId::from_uuid(id))),
        _ => {
            return Err(StorageError::InvalidInput(
                "invalid playlist item cursor".to_string(),
            ));
        }
    };
    if encode_cursor(position, target) != *cursor {
        return Err(StorageError::InvalidInput(
            "invalid playlist item cursor".to_string(),
        ));
    }
    Ok((position, kind, id))
}

fn playlist_params(playlist: &Playlist) -> StorageResult<Vec<Value>> {
    Ok(vec![
        Value::Blob(uuid_to_blob(playlist.id.into_uuid())),
        Value::Blob(uuid_to_blob(playlist.owner_id.into_uuid())),
        Value::Text(playlist.title.clone()),
        playlist
            .overview
            .as_ref()
            .map(|s| Value::Text(s.clone()))
            .unwrap_or(Value::Null),
        Value::Text(dt_to_text(playlist.created_at)?),
        Value::Text(dt_to_text(playlist.updated_at)?),
        match &playlist.smart {
            Some(smart) => Value::Text(crate::convert::to_json(smart)?),
            None => Value::Null,
        },
    ])
}

fn row_to_playlist(row: &turso::Row) -> StorageResult<Playlist> {
    let id = row.get_value(0).map_err(map_turso)?;
    let owner_id = row.get_value(1).map_err(map_turso)?;
    let title = row.get_value(2).map_err(map_turso)?;
    let overview = row.get_value(3).map_err(map_turso)?;
    let created_at = row.get_value(4).map_err(map_turso)?;
    let updated_at = row.get_value(5).map_err(map_turso)?;
    let smart = row.get_value(6).map_err(map_turso)?;
    let version = row.get_value(7).map_err(map_turso)?;
    Ok(Playlist {
        id: PlaylistId::from_uuid(blob_to_uuid(col_blob(&id)?)?),
        owner_id: UserId::from_uuid(blob_to_uuid(col_blob(&owner_id)?)?),
        title: col_text(&title)?.to_string(),
        overview: col_text_opt(&overview)?,
        created_at: text_to_dt(col_text(&created_at)?)?,
        updated_at: text_to_dt(col_text(&updated_at)?)?,
        // Rules this build can't read count as none rather than failing the list.
        smart: col_text_opt(&smart)?.and_then(|json| serde_json::from_str(&json).ok()),
        version: col_int(&version)?,
    })
}

pub(crate) async fn create(conn: &Connection, playlist: &Playlist) -> StorageResult<()> {
    conn.execute(INSERT, playlist_params(playlist)?)
        .await
        .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn update(conn: &Connection, playlist: &Playlist) -> StorageResult<()> {
    let changed = conn
        .execute(UPDATE, playlist_params(playlist)?)
        .await
        .map_err(map_turso)?;
    if changed == 0 {
        return Err(StorageError::NotFound);
    }
    Ok(())
}

pub(crate) async fn get(conn: &Connection, id: PlaylistId) -> StorageResult<Option<Playlist>> {
    let mut rows = conn
        .query(
            &format!("SELECT {COLUMNS} FROM playlists WHERE id = ?1"),
            vec![Value::Blob(uuid_to_blob(id.into_uuid()))],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    Ok(Some(row_to_playlist(&row)?))
}

pub(crate) async fn list_for_owner(
    conn: &Connection,
    owner: UserId,
    limit: u32,
    cursor: Option<PageCursor>,
) -> StorageResult<ItemPage<Playlist>> {
    let sql = format!("SELECT {COLUMNS} FROM playlists {LIST_FOR_OWNER}");
    list(conn, &sql, owner, limit, cursor).await
}

pub(crate) async fn list_shared(
    conn: &Connection,
    user: UserId,
    limit: u32,
    cursor: Option<PageCursor>,
) -> StorageResult<ItemPage<Playlist>> {
    list(conn, LIST_SHARED, user, limit, cursor).await
}

/// A title-ordered page from `sql`, which binds the user as `?1`, the
/// cursor's title and id as `?2` and `?3`, and the limit as `?4`.
async fn list(
    conn: &Connection,
    sql: &str,
    user: UserId,
    limit: u32,
    cursor: Option<PageCursor>,
) -> StorageResult<ItemPage<Playlist>> {
    let limit = limit.clamp(1, ITEM_PAGE_MAX);
    let decoded = cursor.as_ref().map(decode_text_cursor).transpose()?;
    let (title, id) = decoded.unzip();
    let mut rows = conn
        .query(
            sql,
            vec![
                Value::Blob(uuid_to_blob(user.into_uuid())),
                title.map(Value::Text).unwrap_or(Value::Null),
                id.map(|id| Value::Blob(uuid_to_blob(id)))
                    .unwrap_or(Value::Null),
                Value::Integer(i64::from(limit) + 1),
            ],
        )
        .await
        .map_err(map_turso)?;
    let mut items = Vec::with_capacity(limit as usize + 1);
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        items.push(row_to_playlist(&row)?);
    }
    Ok(ItemPage::from_lookahead(items, limit, |row| {
        encode_text_cursor(&row.title, row.id.into_uuid())
    }))
}

fn encode_text_cursor(value: &str, id: uuid::Uuid) -> PageCursor {
    let value = value
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    PageCursor(format!("{value}:{}", id.simple()))
}

fn decode_text_cursor(cursor: &PageCursor) -> StorageResult<(String, uuid::Uuid)> {
    let (encoded, id) = cursor
        .0
        .rsplit_once(':')
        .ok_or_else(|| StorageError::InvalidInput("invalid playlist cursor".to_string()))?;
    if !encoded.is_ascii() || encoded.len() % 2 != 0 || id.len() != 32 {
        return Err(StorageError::InvalidInput(
            "invalid playlist cursor".to_string(),
        ));
    }
    let bytes = (0..encoded.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&encoded[index..index + 2], 16))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| StorageError::InvalidInput("invalid playlist cursor".to_string()))?;
    let value = String::from_utf8(bytes)
        .map_err(|_| StorageError::InvalidInput("invalid playlist cursor".to_string()))?;
    let id = uuid::Uuid::parse_str(id)
        .map_err(|_| StorageError::InvalidInput("invalid playlist cursor".to_string()))?;
    Ok((value, id))
}

async fn row_exists(conn: &Connection, sql: &str, params: Vec<Value>) -> StorageResult<bool> {
    let mut rows = conn.query(sql, params).await.map_err(map_turso)?;
    Ok(rows.next().await.map_err(map_turso)?.is_some())
}

async fn target_exists(conn: &Connection, target: PlayTarget) -> StorageResult<bool> {
    let sql = match target {
        PlayTarget::Work(_) => WORK_EXISTS,
        PlayTarget::Edition(_) => EDITION_EXISTS,
    };
    row_exists(conn, sql, vec![Value::Blob(uuid_to_blob(target.id_uuid()))]).await
}

pub(crate) async fn delete(conn: &Connection, id: PlaylistId) -> StorageResult<()> {
    let changed = conn
        .execute(DELETE, vec![Value::Blob(uuid_to_blob(id.into_uuid()))])
        .await
        .map_err(map_turso)?;
    if changed == 0 {
        return Err(StorageError::NotFound);
    }
    Ok(())
}

pub(crate) async fn set_items(
    conn: &Connection,
    id: PlaylistId,
    items: &[PlayTarget],
    expected_version: Option<i64>,
    editor: Option<RequestUser>,
) -> StorageResult<i64> {
    let Some(playlist) = get(conn, id).await? else {
        return Err(StorageError::NotFound);
    };
    if expected_version.is_some_and(|v| v != playlist.version) {
        return Err(StorageError::Conflict(
            "the playlist changed since it was read".to_string(),
        ));
    }
    let unique = match editor.filter(|e| !e.is_admin) {
        Some(editor) => {
            let original = all_targets(conn, id).await?;
            let seen: std::collections::HashSet<PlayTarget> = visible_targets(conn, id, editor)
                .await?
                .into_iter()
                .collect();
            noflex_storage::playlists::keep_unseen(&original, &seen, items)
        }
        None => {
            let mut seen = std::collections::HashSet::with_capacity(items.len());
            items
                .iter()
                .copied()
                .filter(|item| seen.insert(*item))
                .collect::<Vec<_>>()
        }
    };
    for item in &unique {
        if !target_exists(conn, *item).await? {
            return Err(StorageError::InvalidInput(
                "playlist item target does not exist".to_string(),
            ));
        }
    }
    let blob = Value::Blob(uuid_to_blob(id.into_uuid()));
    conn.execute(DELETE_ITEMS, vec![blob.clone()])
        .await
        .map_err(map_turso)?;
    // Dedupe preserving first occurrence; positions rewrite to 0..n.
    for (position, item) in unique.into_iter().enumerate() {
        conn.execute(
            INSERT_ITEM,
            vec![
                blob.clone(),
                Value::Text(item.as_str_kind().to_string()),
                Value::Blob(uuid_to_blob(item.id_uuid())),
                Value::Integer(position as i64),
            ],
        )
        .await
        .map_err(map_turso)?;
    }
    bump(conn, id).await
}

/// Move playlist `id` to its next version; the new one.
async fn bump(conn: &Connection, id: PlaylistId) -> StorageResult<i64> {
    let mut rows = conn
        .query(
            "UPDATE playlists SET version = version + 1 WHERE id = ?1 RETURNING version",
            vec![Value::Blob(uuid_to_blob(id.into_uuid()))],
        )
        .await
        .map_err(map_turso)?;
    let row = rows
        .next()
        .await
        .map_err(map_turso)?
        .ok_or(StorageError::NotFound)?;
    col_int(&row.get_value(0).map_err(map_turso)?)
}

fn target_of(kind: &Value, id: &Value) -> StorageResult<PlayTarget> {
    let uuid = blob_to_uuid(col_blob(id)?)?;
    match col_text(kind)? {
        "work" => Ok(PlayTarget::Work(WorkId::from_uuid(uuid))),
        "edition" => Ok(PlayTarget::Edition(EditionId::from_uuid(uuid))),
        other => Err(backend_msg(format!("unknown playlist item kind {other}"))),
    }
}

/// Every entry of playlist `id` in order, whoever can see it: the server's
/// own read, for keeping what an editor can't see.
async fn all_targets(conn: &Connection, id: PlaylistId) -> StorageResult<Vec<PlayTarget>> {
    let mut rows = conn
        .query(
            "SELECT target_kind, target_id FROM playlist_items WHERE playlist_id = ?1 \
             ORDER BY position",
            vec![Value::Blob(uuid_to_blob(id.into_uuid()))],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(target_of(
            &row.get_value(0).map_err(map_turso)?,
            &row.get_value(1).map_err(map_turso)?,
        )?);
    }
    Ok(out)
}

/// The entries of playlist `id` `user` can see.
async fn visible_targets(
    conn: &Connection,
    id: PlaylistId,
    user: RequestUser,
) -> StorageResult<Vec<PlayTarget>> {
    let sql = item_sql(
        "pi.target_kind, pi.target_id",
        "AND ?2 IS NULL AND ?3 IS NULL AND ?4 IS NULL",
        "",
    );
    let mut rows = conn
        .query(
            &sql,
            vec![
                Value::Blob(uuid_to_blob(id.into_uuid())),
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Blob(uuid_to_blob(user.user_id.into_uuid())),
            ],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(target_of(
            &row.get_value(0).map_err(map_turso)?,
            &row.get_value(1).map_err(map_turso)?,
        )?);
    }
    Ok(out)
}

pub(crate) async fn access(
    conn: &Connection,
    id: PlaylistId,
    user: UserId,
) -> StorageResult<Option<PlaylistAccess>> {
    let mut rows = conn
        .query(
            "SELECT p.owner_id = ?2, s.can_edit FROM playlists p \
             LEFT JOIN playlist_shares s ON s.playlist_id = p.id AND s.user_id = ?2 \
             WHERE p.id = ?1",
            vec![
                Value::Blob(uuid_to_blob(id.into_uuid())),
                Value::Blob(uuid_to_blob(user.into_uuid())),
            ],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    if col_int(&row.get_value(0).map_err(map_turso)?)? != 0 {
        return Ok(Some(PlaylistAccess::Owner));
    }
    Ok(match col_int_opt(&row.get_value(1).map_err(map_turso)?)? {
        Some(0) => Some(PlaylistAccess::Listen),
        Some(_) => Some(PlaylistAccess::Edit),
        None => None,
    })
}

pub(crate) async fn shares(conn: &Connection, id: PlaylistId) -> StorageResult<Vec<PlaylistShare>> {
    let mut rows = conn
        .query(
            "SELECT user_id, can_edit, shared_at FROM playlist_shares WHERE playlist_id = ?1",
            vec![Value::Blob(uuid_to_blob(id.into_uuid()))],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(PlaylistShare {
            user_id: UserId::from_uuid(blob_to_uuid(col_blob(
                &row.get_value(0).map_err(map_turso)?,
            )?)?),
            can_edit: col_int(&row.get_value(1).map_err(map_turso)?)? != 0,
            shared_at: text_to_dt(col_text(&row.get_value(2).map_err(map_turso)?)?)?,
        });
    }
    out.sort_by_key(|share| (share.shared_at, share.user_id.into_uuid()));
    Ok(out)
}

pub(crate) async fn share(
    conn: &Connection,
    id: PlaylistId,
    user: UserId,
    can_edit: bool,
) -> StorageResult<()> {
    let Some(playlist) = get(conn, id).await? else {
        return Err(StorageError::NotFound);
    };
    if playlist.owner_id == user {
        return Err(StorageError::InvalidInput(
            "a playlist isn't shared with its owner".to_string(),
        ));
    }
    if !row_exists(
        conn,
        "SELECT 1 FROM users WHERE id = ?1",
        vec![Value::Blob(uuid_to_blob(user.into_uuid()))],
    )
    .await?
    {
        return Err(StorageError::NotFound);
    }
    conn.execute(
        "INSERT INTO playlist_shares (playlist_id, user_id, can_edit, shared_at) \
         VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT(playlist_id, user_id) DO UPDATE SET can_edit = excluded.can_edit",
        vec![
            Value::Blob(uuid_to_blob(id.into_uuid())),
            Value::Blob(uuid_to_blob(user.into_uuid())),
            Value::Integer(can_edit.into()),
            Value::Text(dt_to_text(time::OffsetDateTime::now_utc())?),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn unshare(
    conn: &Connection,
    id: PlaylistId,
    user: UserId,
) -> StorageResult<Option<PlaylistShare>> {
    let Some(removed) = shares(conn, id)
        .await?
        .into_iter()
        .find(|share| share.user_id == user)
    else {
        return Ok(None);
    };
    conn.execute(
        "DELETE FROM playlist_shares WHERE playlist_id = ?1 AND user_id = ?2",
        vec![
            Value::Blob(uuid_to_blob(id.into_uuid())),
            Value::Blob(uuid_to_blob(user.into_uuid())),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(Some(removed))
}

pub(crate) async fn share_contacts(conn: &Connection, user: UserId) -> StorageResult<Vec<UserId>> {
    let me = Value::Blob(uuid_to_blob(user.into_uuid()));
    let mut rows = conn
        .query(
            "SELECT s.user_id, s.shared_at FROM playlists p INDEXED BY playlists_owner_title \
             CROSS JOIN playlist_shares s ON s.playlist_id = p.id WHERE p.owner_id = ?1 \
             UNION ALL \
             SELECT p.owner_id, s.shared_at FROM playlist_shares s INDEXED BY playlist_shares_user \
             CROSS JOIN playlists p ON p.id = s.playlist_id WHERE s.user_id = ?1",
            vec![me],
        )
        .await
        .map_err(map_turso)?;
    let mut found: Vec<(UserId, time::OffsetDateTime)> = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let who = UserId::from_uuid(blob_to_uuid(col_blob(
            &row.get_value(0).map_err(map_turso)?,
        )?)?);
        let at = text_to_dt(col_text(&row.get_value(1).map_err(map_turso)?)?)?;
        match found.iter_mut().find(|(id, _)| *id == who) {
            Some(entry) => entry.1 = entry.1.max(at),
            None => found.push((who, at)),
        }
    }
    found.sort_by_key(|(id, at)| (std::cmp::Reverse(*at), id.into_uuid()));
    Ok(found.into_iter().map(|(id, _)| id).collect())
}

pub(crate) async fn items(
    conn: &Connection,
    id: PlaylistId,
    principal: RequestUser,
    limit: u32,
    cursor: Option<PageCursor>,
) -> StorageResult<ItemPage<PlayTarget>> {
    let limit = limit.clamp(1, ITEM_PAGE_MAX);
    let decoded = cursor.as_ref().map(decode_cursor).transpose()?;
    let (position, target_kind, target_id) = match decoded {
        Some((position, target_kind, target_id)) => {
            (Some(position), Some(target_kind), Some(target_id))
        }
        None => (None, None, None),
    };
    if !principal.is_admin && access(conn, id, principal.user_id).await?.is_none() {
        return Ok(ItemPage::empty());
    }
    let sql = item_sql(
        "pi.target_kind, pi.target_id, pi.position",
        "AND (?2 IS NULL OR pi.position > ?2 OR (pi.position = ?2 AND (pi.target_kind > ?3 OR (pi.target_kind = ?3 AND pi.target_id > ?4))))",
        "ORDER BY pi.position, pi.target_kind, pi.target_id LIMIT ?6",
    );
    let mut params = vec![
        Value::Blob(uuid_to_blob(id.into_uuid())),
        position.map(Value::Integer).unwrap_or(Value::Null),
        target_kind
            .map(|kind| Value::Text(kind.to_string()))
            .unwrap_or(Value::Null),
        target_id
            .map(|id| Value::Blob(uuid_to_blob(id)))
            .unwrap_or(Value::Null),
    ];
    params.push(Value::Blob(uuid_to_blob(principal.user_id.into_uuid())));
    params.push(Value::Integer(i64::from(limit) + 1));
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut out = Vec::with_capacity(limit as usize + 1);
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let kind = row.get_value(0).map_err(map_turso)?;
        let target_id = row.get_value(1).map_err(map_turso)?;
        let position = row.get_value(2).map_err(map_turso)?;
        let uuid = blob_to_uuid(col_blob(&target_id)?)?;
        let target = match col_text(&kind)? {
            "work" => PlayTarget::Work(WorkId::from_uuid(uuid)),
            "edition" => PlayTarget::Edition(EditionId::from_uuid(uuid)),
            other => return Err(backend_msg(format!("unknown playlist item kind {other}"))),
        };
        out.push((target, col_int(&position)?));
    }
    let has_next = out.len() > limit as usize;
    out.truncate(limit as usize);
    let item_cursors = out
        .iter()
        .map(|(target, position)| encode_cursor(*position, *target))
        .collect::<Vec<_>>();
    let end_cursor = item_cursors.last().cloned();
    Ok(ItemPage {
        items: out.into_iter().map(|(target, _)| target).collect(),
        item_cursors,
        end_cursor,
        has_next,
    })
}

/// Every file of the tracks `user` can see, or of those of `tracks` they
/// can, as [`noflex_storage::Storage::track_files`] says.
pub(crate) async fn track_files(
    conn: &Connection,
    user: UserId,
    tracks: Option<&[WorkId]>,
) -> StorageResult<Vec<TrackFile>> {
    let mut out = Vec::new();
    let chunks: Vec<Option<&[WorkId]>> = match tracks {
        None => vec![None],
        Some([]) => return Ok(out),
        // Bounded so one statement's parameters stay well inside the engine's limit.
        Some(ids) => ids.chunks(500).map(Some).collect(),
    };
    for chunk in chunks {
        let mut params = vec![Value::Blob(uuid_to_blob(user.into_uuid()))];
        let mut sql = format!(
            "SELECT works.id, works.library_id, mf.path, mf.part_index, works.title, \
             mt.artist_credit, e.runtime_ms \
             FROM works JOIN editions e ON e.work_id = works.id \
             JOIN media_files mf ON mf.edition_id = e.id \
             LEFT JOIN music_tracks mt ON mt.work_id = works.id \
             WHERE works.kind = 'track' AND {}",
            crate::repo::restrictions::accessible_work_predicate("works", 1)
        );
        if let Some(ids) = chunk {
            let placeholders: Vec<String> = (0..ids.len()).map(|i| format!("?{}", i + 2)).collect();
            sql.push_str(&format!(" AND works.id IN ({})", placeholders.join(",")));
            params.extend(
                ids.iter()
                    .map(|id| Value::Blob(uuid_to_blob(id.into_uuid()))),
            );
        }
        let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            let get = |i| row.get_value(i).map_err(map_turso);
            out.push(TrackFile {
                track: WorkId::from_uuid(blob_to_uuid(col_blob(&get(0)?)?)?),
                library: LibraryId::from_uuid(blob_to_uuid(col_blob(&get(1)?)?)?),
                path: col_text(&get(2)?)?.to_string(),
                part: u32::try_from(col_int(&get(3)?)?).unwrap_or(0),
                title: col_text(&get(4)?)?.to_string(),
                artist_credit: col_text_opt(&get(5)?)?,
                runtime_ms: col_int_opt(&get(6)?)?,
            });
        }
    }
    Ok(out)
}

pub(crate) async fn append_items(
    conn: &Connection,
    id: PlaylistId,
    items: &[PlayTarget],
) -> StorageResult<()> {
    if get(conn, id).await?.is_none() {
        return Err(StorageError::NotFound);
    }
    let mut seen = std::collections::HashSet::with_capacity(items.len());
    let unique = items
        .iter()
        .copied()
        .filter(|item| seen.insert(*item))
        .collect::<Vec<_>>();
    for item in &unique {
        if !target_exists(conn, *item).await? {
            return Err(StorageError::InvalidInput(
                "playlist item target does not exist".to_string(),
            ));
        }
    }
    let playlist = Value::Blob(uuid_to_blob(id.into_uuid()));
    for item in unique {
        conn.execute(
            APPEND_ITEM,
            vec![
                playlist.clone(),
                Value::Text(item.as_str_kind().to_string()),
                Value::Blob(uuid_to_blob(item.id_uuid())),
            ],
        )
        .await
        .map_err(map_turso)?;
    }
    bump(conn, id).await.map(|_| ())
}
