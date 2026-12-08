// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{
    ExternalId, LibraryId, MediaRequestId, NotificationId, ProblemReportId, UserId, WorkId,
    WorkKind,
};
use noflex_storage::{
    RequestUser,
    error::StorageResult,
    query::{Page, PageCursor},
    requests::{
        MediaRequest, Notification, RequestEvent, RequestFilter, RequestPolicyOverride, TitleMatch,
        WatchlistItem,
    },
};
use time::OffsetDateTime;
use turso::{Connection, Row, Value};
use uuid::Uuid;

use super::title_matches;
use crate::{
    convert::{
        blob_to_uuid, col_blob, col_blob_opt, col_int, col_int_opt, col_real_opt, col_text,
        col_text_opt, dt_to_text, parse_external_ids, parse_json, text_to_dt, text_to_work_kind,
        to_json, uuid_to_blob, work_kind_to_text,
    },
    error::{backend_msg, map_turso},
};

fn blob(id: Uuid) -> Value {
    Value::Blob(uuid_to_blob(id))
}

fn opt_blob(id: Option<Uuid>) -> Value {
    id.map_or(Value::Null, blob)
}

fn opt_text(s: Option<&str>) -> Value {
    s.map_or(Value::Null, |s| Value::Text(s.to_string()))
}

fn opt_dt(dt: Option<OffsetDateTime>) -> StorageResult<Value> {
    Ok(match dt {
        Some(dt) => Value::Text(dt_to_text(dt)?),
        None => Value::Null,
    })
}

fn opt_uuid(v: &Value) -> StorageResult<Option<Uuid>> {
    col_blob_opt(v)?.map(|b| blob_to_uuid(&b)).transpose()
}

fn opt_dt_col(v: &Value) -> StorageResult<Option<OffsetDateTime>> {
    col_text_opt(v)?.map(|s| text_to_dt(&s)).transpose()
}

/// A cursor names the last item's id; the next page starts below it.
fn cursor_id(cursor: Option<&PageCursor>) -> StorageResult<Option<Uuid>> {
    cursor
        .map(|c| Uuid::parse_str(&c.0).map_err(|_| backend_msg("malformed cursor")))
        .transpose()
}

const REQUEST_COLUMNS: &str = "id, kind, title, year, external_ids_json, quality, \
    seasons_json, episodes_json, monitor_future, status, origin, requested_by, requested_by_name, \
    created_at, updated_at, decided_by, decided_at, decision_note, comment, poster, anime, \
    language, library_id, plugin_id, connection_id, options_json, upstream_ref, upstream_url, \
    upstream_state, monitored, progress, downloads_json, message, attempts, next_sync_at, \
    last_synced_at, work_id, made_by, aired_json, aired_checked_at";

fn row_to_request(row: &Row, offset: usize) -> StorageResult<MediaRequest> {
    let v = |i: usize| row.get_value(i + offset).map_err(map_turso);
    Ok(MediaRequest {
        id: MediaRequestId::from_uuid(blob_to_uuid(col_blob(&v(0)?)?)?),
        kind: text_to_work_kind(col_text(&v(1)?)?)?,
        title: col_text(&v(2)?)?.to_string(),
        year: col_int_opt(&v(3)?)?.and_then(|y| i32::try_from(y).ok()),
        external_ids: parse_external_ids(col_text(&v(4)?)?),
        quality: col_text(&v(5)?)?.parse().map_err(backend_msg)?,
        seasons: parse_json(col_text(&v(6)?)?)?,
        episodes: parse_json(col_text(&v(7)?)?)?,
        monitor_future: col_int(&v(8)?)? != 0,
        status: col_text(&v(9)?)?.parse().map_err(backend_msg)?,
        origin: parse_json(&format!("\"{}\"", col_text(&v(10)?)?))?,
        requested_by: opt_uuid(&v(11)?)?.map(UserId::from_uuid),
        requested_by_name: col_text_opt(&v(12)?)?,
        created_at: text_to_dt(col_text(&v(13)?)?)?,
        updated_at: text_to_dt(col_text(&v(14)?)?)?,
        decided_by: opt_uuid(&v(15)?)?.map(UserId::from_uuid),
        decided_at: opt_dt_col(&v(16)?)?,
        decision_note: col_text_opt(&v(17)?)?,
        comment: col_text_opt(&v(18)?)?,
        poster: col_text_opt(&v(19)?)?,
        anime: col_int(&v(20)?)? != 0,
        language: col_text_opt(&v(21)?)?,
        library_id: opt_uuid(&v(22)?)?.map(LibraryId::from_uuid),
        plugin_id: col_text_opt(&v(23)?)?,
        connection_id: col_text_opt(&v(24)?)?,
        // A service's options are its own; ones that no longer read are
        // its defaults rather than a request that can't load.
        options: serde_json::from_str(col_text(&v(25)?)?).unwrap_or_default(),
        upstream_ref: col_text_opt(&v(26)?)?,
        upstream_url: col_text_opt(&v(27)?)?,
        upstream_state: col_text_opt(&v(28)?)?,
        monitored: col_int(&v(29)?)? != 0,
        progress: col_real_opt(&v(30)?)?,
        downloads: parse_json(col_text(&v(31)?)?)?,
        message: col_text_opt(&v(32)?)?,
        attempts: u32::try_from(col_int(&v(33)?)?).unwrap_or(u32::MAX),
        next_sync_at: opt_dt_col(&v(34)?)?,
        last_synced_at: opt_dt_col(&v(35)?)?,
        work_id: opt_uuid(&v(36)?)?.map(WorkId::from_uuid),
        made_by: opt_uuid(&v(37)?)?.map(UserId::from_uuid),
        aired: serde_json::from_str(col_text(&v(38)?)?).unwrap_or_default(),
        aired_checked_at: opt_dt_col(&v(39)?)?,
    })
}

/// `col = excluded.col` for every column but the id: an update in place,
/// as `INSERT OR REPLACE` would delete the row first and take its watchers
/// and audit trail with it.
fn update_all() -> String {
    REQUEST_COLUMNS
        .split(',')
        .map(str::trim)
        .filter(|c| *c != "id")
        .map(|c| format!("{c} = excluded.{c}"))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) async fn upsert(conn: &Connection, r: &MediaRequest) -> StorageResult<()> {
    let origin = to_json(&r.origin)?;
    let origin = origin.trim_matches('"').to_string();
    let marks = (1..=40)
        .map(|n| format!("?{n}"))
        .collect::<Vec<_>>()
        .join(", ");
    conn.execute(
        &format!(
            "INSERT INTO media_requests ({REQUEST_COLUMNS}) VALUES ({marks}) \
             ON CONFLICT(id) DO UPDATE SET {}",
            update_all()
        ),
        vec![
            blob(r.id.into_uuid()),
            Value::Text(work_kind_to_text(r.kind).into()),
            Value::Text(r.title.clone()),
            r.year.map_or(Value::Null, |y| Value::Integer(i64::from(y))),
            Value::Text(to_json(&r.external_ids)?),
            Value::Text(r.quality.as_str().into()),
            Value::Text(to_json(&r.seasons)?),
            Value::Text(to_json(&r.episodes)?),
            Value::Integer(i64::from(r.monitor_future)),
            Value::Text(r.status.as_str().into()),
            Value::Text(origin),
            opt_blob(r.requested_by.map(UserId::into_uuid)),
            opt_text(r.requested_by_name.as_deref()),
            Value::Text(dt_to_text(r.created_at)?),
            Value::Text(dt_to_text(r.updated_at)?),
            opt_blob(r.decided_by.map(UserId::into_uuid)),
            opt_dt(r.decided_at)?,
            opt_text(r.decision_note.as_deref()),
            opt_text(r.comment.as_deref()),
            opt_text(r.poster.as_deref()),
            Value::Integer(i64::from(r.anime)),
            opt_text(r.language.as_deref()),
            opt_blob(r.library_id.map(LibraryId::into_uuid)),
            opt_text(r.plugin_id.as_deref()),
            opt_text(r.connection_id.as_deref()),
            Value::Text(to_json(&r.options)?),
            opt_text(r.upstream_ref.as_deref()),
            opt_text(r.upstream_url.as_deref()),
            opt_text(r.upstream_state.as_deref()),
            Value::Integer(i64::from(r.monitored)),
            r.progress
                .map_or(Value::Null, |p| Value::Real(f64::from(p))),
            Value::Text(to_json(&r.downloads)?),
            opt_text(r.message.as_deref()),
            Value::Integer(i64::from(r.attempts)),
            opt_dt(r.next_sync_at)?,
            opt_dt(r.last_synced_at)?,
            opt_blob(r.work_id.map(WorkId::into_uuid)),
            opt_blob(r.made_by.map(UserId::into_uuid)),
            Value::Text(to_json(&r.aired)?),
            opt_dt(r.aired_checked_at)?,
        ],
    )
    .await
    .map_err(map_turso)?;
    conn.execute(
        "DELETE FROM media_request_ids WHERE request_id = ?1",
        vec![blob(r.id.into_uuid())],
    )
    .await
    .map_err(map_turso)?;
    for id in &r.external_ids {
        conn.execute(
            "INSERT OR IGNORE INTO media_request_ids (request_id, namespace, value) \
             VALUES (?1, ?2, ?3)",
            vec![
                blob(r.id.into_uuid()),
                Value::Text(id.namespace.clone()),
                Value::Text(id.value.clone()),
            ],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(())
}

async fn query_requests(
    conn: &Connection,
    sql: &str,
    params: Vec<Value>,
) -> StorageResult<Vec<MediaRequest>> {
    let mut rows = conn.query(sql, params).await.map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(row_to_request(&row, 0)?);
    }
    Ok(out)
}

pub(crate) async fn get(
    conn: &Connection,
    id: MediaRequestId,
) -> StorageResult<Option<MediaRequest>> {
    Ok(query_requests(
        conn,
        &format!("SELECT {REQUEST_COLUMNS} FROM media_requests WHERE id = ?1"),
        vec![blob(id.into_uuid())],
    )
    .await?
    .into_iter()
    .next())
}

pub(crate) async fn list(
    conn: &Connection,
    f: &RequestFilter,
) -> StorageResult<Page<MediaRequest>> {
    let mut clauses: Vec<String> = Vec::new();
    let mut params: Vec<Value> = Vec::new();
    if let Some(user) = f.user {
        params.push(blob(user.into_uuid()));
        let n = params.len();
        clauses.push(format!(
            "(requested_by = ?{n} OR id IN (SELECT request_id FROM media_request_watchers \
             WHERE user_id = ?{n}))"
        ));
    }
    if !f.statuses.is_empty() {
        let mut marks = Vec::new();
        for status in &f.statuses {
            params.push(Value::Text(status.as_str().into()));
            marks.push(format!("?{}", params.len()));
        }
        clauses.push(format!("status IN ({})", marks.join(", ")));
    }
    if let Some(kind) = f.kind {
        params.push(Value::Text(work_kind_to_text(kind).into()));
        clauses.push(format!("kind = ?{}", params.len()));
    }
    if let Some(after) = cursor_id(f.cursor.as_ref())? {
        params.push(blob(after));
        clauses.push(format!("id < ?{}", params.len()));
    }
    let limit = f.limit.clamp(1, 200);
    params.push(Value::Integer(i64::from(limit) + 1));
    let filter = if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", clauses.join(" AND "))
    };
    let mut items = query_requests(
        conn,
        &format!(
            "SELECT {REQUEST_COLUMNS} FROM media_requests {filter} ORDER BY id DESC LIMIT ?{}",
            params.len()
        ),
        params,
    )
    .await?;
    let next_cursor = if items.len() > limit as usize {
        items.truncate(limit as usize);
        items.last().map(|r| PageCursor(r.id.to_string()))
    } else {
        None
    };
    Ok(Page { items, next_cursor })
}

/// Sample recent requests before looking at their histories, so the work of
/// finding a fulfillment doesn't grow with the viewer's lifetime requests.
pub(crate) async fn recently_fulfilled_movies(
    conn: &Connection,
    user: UserId,
    since: OffsetDateTime,
    now: OffsetDateTime,
    limit: u32,
) -> StorageResult<Vec<WorkId>> {
    let mut rows = conn
        .query(
            "SELECT r.work_id FROM ( \
                 SELECT id FROM media_requests INDEXED BY media_requests_user \
                 WHERE requested_by = ?1 ORDER BY id DESC LIMIT 64 \
             ) recent \
             CROSS JOIN media_requests r ON r.id = recent.id \
             CROSS JOIN media_request_events created ON created.request_id = r.id AND created.seq = 1 \
             CROSS JOIN media_request_events fulfilled ON fulfilled.request_id = r.id \
                 AND fulfilled.seq = (SELECT e.seq FROM media_request_events e \
                     WHERE e.request_id = r.id AND e.action = 'available' AND e.actor IS NULL \
                         AND e.from_status <> 'available' AND e.to_status = 'available' \
                     ORDER BY e.seq LIMIT 1) \
             WHERE r.made_by IS NULL AND r.origin = 'noflex' \
                 AND r.kind = 'movie' AND r.status = 'available' AND r.work_id IS NOT NULL \
                 AND created.action = 'created' AND created.actor = ?1 \
                 AND fulfilled.at BETWEEN ?2 AND ?3 \
                 AND NOT EXISTS (SELECT 1 FROM media_request_watchers w WHERE w.request_id = r.id) \
             ORDER BY fulfilled.at DESC, r.id DESC LIMIT ?4",
            vec![
                blob(user.into_uuid()),
                Value::Text(dt_to_text(since)?),
                Value::Text(dt_to_text(now)?),
                Value::Integer(i64::from(limit)),
            ],
        )
        .await
        .map_err(map_turso)?;
    let mut works = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let id = row.get_value(0).map_err(map_turso)?;
        works.push(WorkId::from_uuid(blob_to_uuid(col_blob(&id)?)?));
    }
    Ok(works)
}

/// Every row id carrying `id` in `table`'s `(namespace, value)` index,
/// selecting `column`. Each id is looked up alone, as an `OR` of pairs reads
/// the whole index.
async fn carrying(
    conn: &Connection,
    sql: &str,
    lead: &[Value],
    ids: &[ExternalId],
) -> StorageResult<Vec<Value>> {
    let mut out = Vec::new();
    for id in ids {
        let mut params = lead.to_vec();
        params.push(Value::Text(id.namespace.clone()));
        params.push(Value::Text(id.value.clone()));
        let mut rows = conn.query(sql, params).await.map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            let value = row.get_value(0).map_err(map_turso)?;
            if !out.contains(&value) {
                out.push(value);
            }
        }
    }
    Ok(out)
}

pub(crate) async fn open_for(
    conn: &Connection,
    kind: WorkKind,
    ids: &[ExternalId],
) -> StorageResult<Vec<MediaRequest>> {
    let found = carrying(
        conn,
        "SELECT request_id FROM media_request_ids WHERE namespace = ?1 AND value = ?2",
        &[],
        ids,
    )
    .await?;
    let mut out = Vec::new();
    for request in found {
        out.extend(
            query_requests(
                conn,
                &format!(
                    "SELECT {REQUEST_COLUMNS} FROM media_requests WHERE id = ?1 AND kind = ?2 \
                     AND status NOT IN ('rejected', 'available', 'cancelled')"
                ),
                vec![request, Value::Text(work_kind_to_text(kind).into())],
            )
            .await?,
        );
    }
    out.sort_by_key(|r| r.id.into_uuid());
    Ok(out)
}

/// The oldest open request each title names that the viewer may see.
pub(crate) async fn first_visible_open_requests_for_titles(
    conn: &Connection,
    user: RequestUser,
    titles: &[TitleMatch],
) -> StorageResult<Vec<Option<MediaRequest>>> {
    let mut out: Vec<Option<MediaRequest>> = vec![None; titles.len()];
    let lead = [
        blob(user.user_id.into_uuid()),
        Value::Integer(i64::from(user.is_admin)),
    ];
    for (cte, params) in title_matches::batches(titles, &lead) {
        let sql = format!(
            "{cte}, winners(slot, request_id) AS (\
             SELECT t.slot, MIN(r.id) FROM wanted t \
             CROSS JOIN media_request_ids x INDEXED BY media_request_ids_id \
                 ON x.namespace = t.namespace AND x.value = t.value \
             CROSS JOIN media_requests r ON r.id = x.request_id AND r.kind = t.kind \
             WHERE r.status NOT IN ('rejected', 'available', 'cancelled') \
                 AND (?2 = 1 OR r.requested_by = ?1 OR EXISTS (\
                     SELECT 1 FROM media_request_watchers w \
                     WHERE w.request_id = r.id AND w.user_id = ?1)) \
             GROUP BY t.slot) \
             SELECT winner.slot, {REQUEST_COLUMNS} FROM winners winner \
             CROSS JOIN media_requests ON media_requests.id = winner.request_id"
        );
        let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            let slot = title_matches::position(col_int(&row.get_value(0).map_err(map_turso)?)?)?;
            let request = row_to_request(&row, 1)?;
            if out[slot]
                .as_ref()
                .is_none_or(|current| request.id.into_uuid() < current.id.into_uuid())
            {
                out[slot] = Some(request);
            }
        }
    }
    Ok(out)
}

pub(crate) async fn due(
    conn: &Connection,
    now: OffsetDateTime,
    limit: u32,
) -> StorageResult<Vec<MediaRequest>> {
    query_requests(
        conn,
        &format!(
            "SELECT {REQUEST_COLUMNS} FROM media_requests WHERE next_sync_at IS NOT NULL \
             AND next_sync_at <= ?1 ORDER BY next_sync_at, id LIMIT ?2"
        ),
        vec![
            Value::Text(dt_to_text(now)?),
            Value::Integer(i64::from(limit)),
        ],
    )
    .await
}

pub(crate) async fn by_upstream(
    conn: &Connection,
    plugin: &str,
    connection: &str,
    upstream_ref: &str,
) -> StorageResult<Option<MediaRequest>> {
    Ok(query_requests(
        conn,
        &format!(
            "SELECT {REQUEST_COLUMNS} FROM media_requests WHERE plugin_id = ?1 \
             AND connection_id = ?2 AND upstream_ref = ?3 ORDER BY id LIMIT 1"
        ),
        vec![
            Value::Text(plugin.into()),
            Value::Text(connection.into()),
            Value::Text(upstream_ref.into()),
        ],
    )
    .await?
    .into_iter()
    .next())
}

pub(crate) async fn count_user(
    conn: &Connection,
    user: UserId,
    kind: WorkKind,
    since: OffsetDateTime,
) -> StorageResult<u32> {
    let mut rows = conn
        .query(
            "SELECT COUNT(*) FROM media_requests WHERE requested_by = ?1 AND kind = ?2 \
             AND created_at >= ?3 AND made_by IS NULL \
             AND status NOT IN ('rejected', 'cancelled')",
            vec![
                blob(user.into_uuid()),
                Value::Text(work_kind_to_text(kind).into()),
                Value::Text(dt_to_text(since)?),
            ],
        )
        .await
        .map_err(map_turso)?;
    let count = match rows.next().await.map_err(map_turso)? {
        Some(row) => col_int(&row.get_value(0).map_err(map_turso)?)?,
        None => 0,
    };
    Ok(u32::try_from(count).unwrap_or(u32::MAX))
}

pub(crate) async fn add_watcher(
    conn: &Connection,
    request: MediaRequestId,
    user: UserId,
) -> StorageResult<bool> {
    let added = conn
        .execute(
            "INSERT OR IGNORE INTO media_request_watchers (request_id, user_id, added_at) \
             VALUES (?1, ?2, ?3)",
            vec![
                blob(request.into_uuid()),
                blob(user.into_uuid()),
                Value::Text(dt_to_text(OffsetDateTime::now_utc())?),
            ],
        )
        .await
        .map_err(map_turso)?;
    Ok(added > 0)
}

pub(crate) async fn watchers(
    conn: &Connection,
    request: MediaRequestId,
) -> StorageResult<Vec<UserId>> {
    let mut rows = conn
        .query(
            "SELECT user_id FROM media_request_watchers WHERE request_id = ?1 ORDER BY added_at",
            vec![blob(request.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(UserId::from_uuid(blob_to_uuid(col_blob(
            &row.get_value(0).map_err(map_turso)?,
        )?)?));
    }
    Ok(out)
}

pub(crate) async fn append_event(conn: &Connection, e: &RequestEvent) -> StorageResult<()> {
    conn.execute(
        "INSERT INTO media_request_events \
         (request_id, seq, at, actor, action, from_status, to_status, detail, changes_json) \
         VALUES (?1, (SELECT COALESCE(MAX(seq), 0) + 1 FROM media_request_events \
         WHERE request_id = ?1), ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        vec![
            blob(e.request_id.into_uuid()),
            Value::Text(dt_to_text(e.at)?),
            opt_blob(e.actor.map(UserId::into_uuid)),
            Value::Text(e.action.clone()),
            opt_text(e.from_status.map(|s| s.as_str())),
            opt_text(e.to_status.map(|s| s.as_str())),
            opt_text(e.detail.as_deref()),
            Value::Text(to_json(&e.changes)?),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn events(
    conn: &Connection,
    request: MediaRequestId,
) -> StorageResult<Vec<RequestEvent>> {
    let mut rows = conn
        .query(
            "SELECT at, actor, action, from_status, to_status, detail, changes_json \
             FROM media_request_events \
             WHERE request_id = ?1 ORDER BY seq",
            vec![blob(request.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let v = |i: usize| row.get_value(i).map_err(map_turso);
        out.push(RequestEvent {
            request_id: request,
            at: text_to_dt(col_text(&v(0)?)?)?,
            actor: opt_uuid(&v(1)?)?.map(UserId::from_uuid),
            action: col_text(&v(2)?)?.to_string(),
            from_status: col_text_opt(&v(3)?)?
                .map(|s| s.parse().map_err(backend_msg))
                .transpose()?,
            to_status: col_text_opt(&v(4)?)?
                .map(|s| s.parse().map_err(backend_msg))
                .transpose()?,
            detail: col_text_opt(&v(5)?)?,
            changes: parse_json(col_text(&v(6)?)?)?,
        });
    }
    Ok(out)
}

pub(crate) async fn policy(
    conn: &Connection,
    user: UserId,
) -> StorageResult<Option<RequestPolicyOverride>> {
    let mut rows = conn
        .query(
            "SELECT policy_json FROM user_request_policies WHERE user_id = ?1",
            vec![blob(user.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    match rows.next().await.map_err(map_turso)? {
        Some(row) => Ok(Some(parse_json(col_text(
            &row.get_value(0).map_err(map_turso)?,
        )?)?)),
        None => Ok(None),
    }
}

pub(crate) async fn set_policy(
    conn: &Connection,
    user: UserId,
    policy: Option<&RequestPolicyOverride>,
) -> StorageResult<()> {
    match policy {
        Some(policy) => conn
            .execute(
                "INSERT INTO user_request_policies (user_id, policy_json, updated_at) \
                 VALUES (?1, ?2, ?3) ON CONFLICT(user_id) DO UPDATE SET \
                 policy_json = excluded.policy_json, updated_at = excluded.updated_at",
                vec![
                    blob(user.into_uuid()),
                    Value::Text(to_json(policy)?),
                    Value::Text(dt_to_text(OffsetDateTime::now_utc())?),
                ],
            )
            .await
            .map_err(map_turso)?,
        None => conn
            .execute(
                "DELETE FROM user_request_policies WHERE user_id = ?1",
                vec![blob(user.into_uuid())],
            )
            .await
            .map_err(map_turso)?,
    };
    Ok(())
}

pub(crate) async fn insert_notification(conn: &Connection, n: &Notification) -> StorageResult<()> {
    conn.execute(
        "INSERT INTO notifications \
         (id, user_id, kind, title, body, request_id, report_id, work_id, created_at, read_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        vec![
            blob(n.id.into_uuid()),
            blob(n.user_id.into_uuid()),
            Value::Text(n.kind.as_str().into()),
            Value::Text(n.title.clone()),
            opt_text(n.body.as_deref()),
            opt_blob(n.request_id.map(MediaRequestId::into_uuid)),
            opt_blob(n.report_id.map(ProblemReportId::into_uuid)),
            opt_blob(n.work_id.map(WorkId::into_uuid)),
            Value::Text(dt_to_text(n.created_at)?),
            opt_dt(n.read_at)?,
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn notifications(
    conn: &Connection,
    user: UserId,
    unread_only: bool,
    limit: u32,
    cursor: Option<&PageCursor>,
) -> StorageResult<Page<Notification>> {
    let limit = limit.clamp(1, 200);
    let mut sql =
        "SELECT id, kind, title, body, request_id, work_id, created_at, read_at, report_id \
                   FROM notifications WHERE user_id = ?1"
            .to_string();
    let mut params = vec![blob(user.into_uuid())];
    if unread_only {
        sql.push_str(" AND read_at IS NULL");
    }
    if let Some(after) = cursor_id(cursor)? {
        params.push(blob(after));
        sql.push_str(&format!(" AND id < ?{}", params.len()));
    }
    params.push(Value::Integer(i64::from(limit) + 1));
    sql.push_str(&format!(" ORDER BY id DESC LIMIT ?{}", params.len()));
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut items = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let v = |i: usize| row.get_value(i).map_err(map_turso);
        items.push(Notification {
            id: NotificationId::from_uuid(blob_to_uuid(col_blob(&v(0)?)?)?),
            user_id: user,
            kind: col_text(&v(1)?)?.parse().map_err(backend_msg)?,
            title: col_text(&v(2)?)?.to_string(),
            body: col_text_opt(&v(3)?)?,
            request_id: opt_uuid(&v(4)?)?.map(MediaRequestId::from_uuid),
            work_id: opt_uuid(&v(5)?)?.map(WorkId::from_uuid),
            created_at: text_to_dt(col_text(&v(6)?)?)?,
            read_at: opt_dt_col(&v(7)?)?,
            report_id: opt_uuid(&v(8)?)?.map(ProblemReportId::from_uuid),
        });
    }
    let next_cursor = if items.len() > limit as usize {
        items.truncate(limit as usize);
        items.last().map(|n| PageCursor(n.id.to_string()))
    } else {
        None
    };
    Ok(Page { items, next_cursor })
}

pub(crate) async fn unread_count(conn: &Connection, user: UserId) -> StorageResult<u32> {
    let mut rows = conn
        .query(
            "SELECT COUNT(*) FROM notifications WHERE user_id = ?1 AND read_at IS NULL",
            vec![blob(user.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let count = match rows.next().await.map_err(map_turso)? {
        Some(row) => col_int(&row.get_value(0).map_err(map_turso)?)?,
        None => 0,
    };
    Ok(u32::try_from(count).unwrap_or(u32::MAX))
}

pub(crate) async fn mark_read(
    conn: &Connection,
    user: UserId,
    ids: &[NotificationId],
) -> StorageResult<u64> {
    let now = Value::Text(dt_to_text(OffsetDateTime::now_utc())?);
    if ids.is_empty() {
        return conn
            .execute(
                "UPDATE notifications SET read_at = ?2 WHERE user_id = ?1 AND read_at IS NULL",
                vec![blob(user.into_uuid()), now],
            )
            .await
            .map_err(map_turso);
    }
    let mut changed = 0;
    for id in ids {
        changed += conn
            .execute(
                "UPDATE notifications SET read_at = ?3 WHERE user_id = ?1 AND id = ?2 \
                 AND read_at IS NULL",
                vec![blob(user.into_uuid()), blob(id.into_uuid()), now.clone()],
            )
            .await
            .map_err(map_turso)?;
    }
    Ok(changed)
}

pub(crate) async fn upsert_watchlist(conn: &Connection, item: &WatchlistItem) -> StorageResult<()> {
    let user = blob(item.user_id.into_uuid());
    conn.execute(
        "INSERT INTO watchlist_items \
         (user_id, key, kind, title, year, external_ids_json, poster, added_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT(user_id, key) DO UPDATE SET \
         title = excluded.title, year = excluded.year, \
         external_ids_json = excluded.external_ids_json, poster = excluded.poster",
        vec![
            user.clone(),
            Value::Text(item.key.clone()),
            Value::Text(work_kind_to_text(item.kind).into()),
            Value::Text(item.title.clone()),
            item.year
                .map_or(Value::Null, |y| Value::Integer(i64::from(y))),
            Value::Text(to_json(&item.external_ids)?),
            opt_text(item.poster.as_deref()),
            Value::Text(dt_to_text(item.added_at)?),
        ],
    )
    .await
    .map_err(map_turso)?;
    conn.execute(
        "DELETE FROM watchlist_item_ids WHERE user_id = ?1 AND key = ?2",
        vec![user.clone(), Value::Text(item.key.clone())],
    )
    .await
    .map_err(map_turso)?;
    for id in &item.external_ids {
        conn.execute(
            "INSERT OR IGNORE INTO watchlist_item_ids (user_id, key, namespace, value) \
             VALUES (?1, ?2, ?3, ?4)",
            vec![
                user.clone(),
                Value::Text(item.key.clone()),
                Value::Text(id.namespace.clone()),
                Value::Text(id.value.clone()),
            ],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(())
}

const WATCHLIST_COLUMNS: &str = "key, kind, title, year, external_ids_json, poster, added_at";

fn row_to_watchlist(user: UserId, row: &Row) -> StorageResult<WatchlistItem> {
    let v = |i: usize| row.get_value(i).map_err(map_turso);
    Ok(WatchlistItem {
        user_id: user,
        key: col_text(&v(0)?)?.to_string(),
        kind: text_to_work_kind(col_text(&v(1)?)?)?,
        title: col_text(&v(2)?)?.to_string(),
        year: col_int_opt(&v(3)?)?.and_then(|y| i32::try_from(y).ok()),
        external_ids: parse_external_ids(col_text(&v(4)?)?),
        poster: col_text_opt(&v(5)?)?,
        added_at: text_to_dt(col_text(&v(6)?)?)?,
    })
}

async fn watchlist_item(
    conn: &Connection,
    user: UserId,
    key: &str,
) -> StorageResult<Option<WatchlistItem>> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT {WATCHLIST_COLUMNS} FROM watchlist_items WHERE user_id = ?1 AND key = ?2"
            ),
            vec![blob(user.into_uuid()), Value::Text(key.into())],
        )
        .await
        .map_err(map_turso)?;
    match rows.next().await.map_err(map_turso)? {
        Some(row) => Ok(Some(row_to_watchlist(user, &row)?)),
        None => Ok(None),
    }
}

pub(crate) async fn watchlist_matching(
    conn: &Connection,
    user: UserId,
    kind: WorkKind,
    ids: &[ExternalId],
) -> StorageResult<Option<WatchlistItem>> {
    let keys = carrying(
        conn,
        "SELECT key FROM watchlist_item_ids WHERE user_id = ?1 AND namespace = ?2 AND value = ?3",
        &[blob(user.into_uuid())],
        ids,
    )
    .await?;
    for key in keys {
        if let Some(item) = watchlist_item(conn, user, col_text(&key)?).await?
            && item.kind == kind
        {
            return Ok(Some(item));
        }
    }
    Ok(None)
}

/// Whether each title is on the viewer's watchlist.
pub(crate) async fn watchlisted_titles(
    conn: &Connection,
    user: UserId,
    titles: &[TitleMatch],
) -> StorageResult<Vec<bool>> {
    let mut out = vec![false; titles.len()];
    for (cte, params) in title_matches::batches(titles, &[blob(user.into_uuid())]) {
        let sql = format!(
            "{cte} SELECT DISTINCT t.slot FROM wanted t \
             CROSS JOIN watchlist_item_ids x INDEXED BY sqlite_autoindex_watchlist_item_ids_1 \
                 ON x.user_id = ?1 AND x.namespace = t.namespace AND x.value = t.value \
             CROSS JOIN watchlist_items i ON i.user_id = x.user_id AND i.key = x.key \
                 AND i.kind = t.kind"
        );
        let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            let slot = title_matches::position(col_int(&row.get_value(0).map_err(map_turso)?)?)?;
            out[slot] = true;
        }
    }
    Ok(out)
}

pub(crate) async fn remove_watchlist(
    conn: &Connection,
    user: UserId,
    key: &str,
) -> StorageResult<Option<WatchlistItem>> {
    let Some(item) = watchlist_item(conn, user, key).await? else {
        return Ok(None);
    };
    conn.execute(
        "DELETE FROM watchlist_items WHERE user_id = ?1 AND key = ?2",
        vec![blob(user.into_uuid()), Value::Text(key.into())],
    )
    .await
    .map_err(map_turso)?;
    Ok(Some(item))
}

pub(crate) async fn watchlist(
    conn: &Connection,
    user: UserId,
) -> StorageResult<Vec<WatchlistItem>> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT {WATCHLIST_COLUMNS} FROM watchlist_items WHERE user_id = ?1 \
                 ORDER BY added_at DESC"
            ),
            vec![blob(user.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(row_to_watchlist(user, &row)?);
    }
    Ok(out)
}
