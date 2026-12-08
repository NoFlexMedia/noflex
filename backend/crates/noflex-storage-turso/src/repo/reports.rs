// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{EditionId, MediaFileId, ProblemReportId, UserId, WorkId};
use noflex_storage::{
    StorageError,
    error::StorageResult,
    query::{Page, PageCursor},
    reports::{
        FiledReport, ProblemCategory, ProblemReport, ReportEntry, ReportEntryKind, ReportFilter,
        ReportStatus,
    },
};
use time::OffsetDateTime;
use turso::{Connection, Row, Value};
use uuid::Uuid;

use crate::{
    convert::{
        blob_to_uuid, col_blob, col_blob_opt, col_int, col_text, col_text_opt, dt_to_text,
        parse_json, text_to_dt, to_json, uuid_to_blob,
    },
    error::{backend_msg, map_turso},
    repo::restrictions::accessible_work_predicate,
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

const COLUMNS: &str = "r.id, r.category, r.status, r.work_id, r.edition_id, r.media_file_id, \
    r.file_signature, r.reported_by, r.description, r.playback_json, r.client, r.device, \
    r.created_at, r.updated_at, r.resolved_at, r.resolved_by, r.resolution_note";

fn row_to_report(row: &Row) -> StorageResult<ProblemReport> {
    let v = |i: usize| row.get_value(i).map_err(map_turso);
    Ok(ProblemReport {
        id: ProblemReportId::from_uuid(blob_to_uuid(col_blob(&v(0)?)?)?),
        category: col_text(&v(1)?)?.parse().map_err(backend_msg)?,
        status: col_text(&v(2)?)?.parse().map_err(backend_msg)?,
        work_id: WorkId::from_uuid(blob_to_uuid(col_blob(&v(3)?)?)?),
        edition_id: opt_uuid(&v(4)?)?.map(EditionId::from_uuid),
        media_file_id: opt_uuid(&v(5)?)?.map(MediaFileId::from_uuid),
        file_signature: col_text_opt(&v(6)?)?,
        reported_by: opt_uuid(&v(7)?)?.map(UserId::from_uuid),
        description: col_text_opt(&v(8)?)?,
        playback: col_text_opt(&v(9)?)?.map(|s| parse_json(&s)).transpose()?,
        client: col_text_opt(&v(10)?)?,
        device: col_text_opt(&v(11)?)?,
        created_at: text_to_dt(col_text(&v(12)?)?)?,
        updated_at: text_to_dt(col_text(&v(13)?)?)?,
        resolved_at: col_text_opt(&v(14)?)?.map(|s| text_to_dt(&s)).transpose()?,
        resolved_by: opt_uuid(&v(15)?)?.map(UserId::from_uuid),
        resolution_note: col_text_opt(&v(16)?)?,
    })
}

async fn query_reports(
    conn: &Connection,
    sql: &str,
    params: Vec<Value>,
) -> StorageResult<Vec<ProblemReport>> {
    let mut rows = conn.query(sql, params).await.map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(row_to_report(&row)?);
    }
    Ok(out)
}

/// `col = excluded.col` for every column but the id, so writing a report
/// again updates it in place rather than deleting it and its thread.
fn update_all() -> String {
    COLUMNS
        .split(',')
        .map(|c| c.trim().trim_start_matches("r."))
        .filter(|c| *c != "id")
        .map(|c| format!("{c} = excluded.{c}"))
        .collect::<Vec<_>>()
        .join(", ")
}

async fn upsert(conn: &Connection, r: &ProblemReport) -> StorageResult<()> {
    let columns = COLUMNS.replace("r.", "");
    conn.execute(
        &format!(
            "INSERT INTO problem_reports ({columns}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, \
             ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17) ON CONFLICT(id) DO UPDATE SET {}",
            update_all()
        ),
        vec![
            blob(r.id.into_uuid()),
            Value::Text(r.category.as_str().into()),
            Value::Text(r.status.as_str().into()),
            blob(r.work_id.into_uuid()),
            opt_blob(r.edition_id.map(EditionId::into_uuid)),
            opt_blob(r.media_file_id.map(MediaFileId::into_uuid)),
            opt_text(r.file_signature.as_deref()),
            opt_blob(r.reported_by.map(UserId::into_uuid)),
            opt_text(r.description.as_deref()),
            r.playback
                .as_ref()
                .map(to_json)
                .transpose()?
                .map_or(Value::Null, Value::Text),
            opt_text(r.client.as_deref()),
            opt_text(r.device.as_deref()),
            Value::Text(dt_to_text(r.created_at)?),
            Value::Text(dt_to_text(r.updated_at)?),
            opt_dt(r.resolved_at)?,
            opt_blob(r.resolved_by.map(UserId::into_uuid)),
            opt_text(r.resolution_note.as_deref()),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn get(
    conn: &Connection,
    id: ProblemReportId,
) -> StorageResult<Option<ProblemReport>> {
    Ok(query_reports(
        conn,
        &format!("SELECT {COLUMNS} FROM problem_reports r WHERE r.id = ?1"),
        vec![blob(id.into_uuid())],
    )
    .await?
    .into_iter()
    .next())
}

/// The open report of `category` about `work`, other than `except`.
pub(crate) async fn open_for(
    conn: &Connection,
    work: WorkId,
    category: ProblemCategory,
    except: Option<ProblemReportId>,
) -> StorageResult<Option<ProblemReport>> {
    Ok(query_reports(
        conn,
        &format!(
            "SELECT {COLUMNS} FROM problem_reports r WHERE r.work_id = ?1 AND r.category = ?2 \
             AND r.status = 'open' AND r.id != ?3 ORDER BY r.id LIMIT 1"
        ),
        vec![
            blob(work.into_uuid()),
            Value::Text(category.as_str().into()),
            blob(except.map_or(Uuid::nil(), ProblemReportId::into_uuid)),
        ],
    )
    .await?
    .into_iter()
    .next())
}

pub(crate) async fn file(conn: &Connection, report: &ProblemReport) -> StorageResult<FiledReport> {
    let reporter = report.reported_by;
    let entry = |id, kind| ReportEntry {
        report_id: id,
        at: report.created_at,
        actor: reporter,
        kind,
        body: report.description.clone(),
    };
    if let Some(existing) = open_for(conn, report.work_id, report.category, None).await? {
        let added = match reporter {
            Some(user) if existing.reported_by != Some(user) => {
                conn.execute(
                    "INSERT OR IGNORE INTO problem_report_watchers (report_id, user_id, added_at) \
                     VALUES (?1, ?2, ?3)",
                    vec![
                        blob(existing.id.into_uuid()),
                        blob(user.into_uuid()),
                        Value::Text(dt_to_text(report.created_at)?),
                    ],
                )
                .await
                .map_err(map_turso)?
                    > 0
            }
            _ => false,
        };
        if added {
            append_entry(conn, &entry(existing.id, ReportEntryKind::Joined)).await?;
        }
        return Ok(FiledReport::Joined {
            report: existing,
            added,
        });
    }
    upsert(conn, report).await?;
    append_entry(conn, &entry(report.id, ReportEntryKind::Created)).await?;
    Ok(FiledReport::Created(report.clone()))
}

pub(crate) async fn update(
    conn: &Connection,
    report: &ProblemReport,
    entry: &ReportEntry,
) -> StorageResult<()> {
    if report.status == ReportStatus::Open
        && open_for(conn, report.work_id, report.category, Some(report.id))
            .await?
            .is_some()
    {
        return Err(StorageError::Conflict(
            "another report of this problem is open".into(),
        ));
    }
    upsert(conn, report).await?;
    append_entry(conn, entry).await
}

/// The `FROM … WHERE` of a listing: reports on works the viewer (parameter
/// 1) can see, narrowed by the filter, with its parameters after.
fn filtered(f: &ReportFilter) -> StorageResult<(String, Vec<Value>)> {
    let mut params = vec![blob(f.viewer.into_uuid())];
    let mut clauses = vec![accessible_work_predicate("w", 1)];
    if let Some(user) = f.user {
        params.push(blob(user.into_uuid()));
        let n = params.len();
        clauses.push(format!(
            "(r.reported_by = ?{n} OR r.id IN (SELECT report_id FROM problem_report_watchers \
             WHERE user_id = ?{n}))"
        ));
    }
    if let Some(status) = f.status {
        params.push(Value::Text(status.as_str().into()));
        clauses.push(format!("r.status = ?{}", params.len()));
    }
    if let Some(category) = f.category {
        params.push(Value::Text(category.as_str().into()));
        clauses.push(format!("r.category = ?{}", params.len()));
    }
    if let Some(library) = f.library {
        params.push(blob(library.into_uuid()));
        clauses.push(format!("w.library_id = ?{}", params.len()));
    }
    if let Some(cursor) = &f.cursor {
        let after = Uuid::parse_str(&cursor.0).map_err(|_| backend_msg("malformed cursor"))?;
        params.push(blob(after));
        clauses.push(format!("r.id < ?{}", params.len()));
    }
    Ok((
        format!(
            "FROM problem_reports r JOIN works w ON w.id = r.work_id WHERE {}",
            clauses.join(" AND ")
        ),
        params,
    ))
}

pub(crate) async fn list(
    conn: &Connection,
    f: &ReportFilter,
) -> StorageResult<Page<ProblemReport>> {
    let (from, mut params) = filtered(f)?;
    let limit = f.limit.clamp(1, 200);
    params.push(Value::Integer(i64::from(limit) + 1));
    let mut items = query_reports(
        conn,
        &format!(
            "SELECT {COLUMNS} {from} ORDER BY r.id DESC LIMIT ?{}",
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

pub(crate) async fn count_open(conn: &Connection, viewer: UserId) -> StorageResult<u32> {
    let (from, params) = filtered(&ReportFilter {
        status: Some(ReportStatus::Open),
        ..ReportFilter::new(viewer)
    })?;
    let mut rows = conn
        .query(&format!("SELECT COUNT(*) {from}"), params)
        .await
        .map_err(map_turso)?;
    let count = match rows.next().await.map_err(map_turso)? {
        Some(row) => col_int(&row.get_value(0).map_err(map_turso)?)?,
        None => 0,
    };
    Ok(u32::try_from(count).unwrap_or(u32::MAX))
}

pub(crate) async fn watchers(
    conn: &Connection,
    report: ProblemReportId,
) -> StorageResult<Vec<UserId>> {
    let mut rows = conn
        .query(
            "SELECT user_id FROM problem_report_watchers WHERE report_id = ?1 ORDER BY added_at",
            vec![blob(report.into_uuid())],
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

pub(crate) async fn append_entry(conn: &Connection, e: &ReportEntry) -> StorageResult<()> {
    conn.execute(
        "INSERT INTO problem_report_entries (report_id, seq, at, actor, kind, body) \
         VALUES (?1, (SELECT COALESCE(MAX(seq), 0) + 1 FROM problem_report_entries \
         WHERE report_id = ?1), ?2, ?3, ?4, ?5)",
        vec![
            blob(e.report_id.into_uuid()),
            Value::Text(dt_to_text(e.at)?),
            opt_blob(e.actor.map(UserId::into_uuid)),
            Value::Text(e.kind.as_str().into()),
            opt_text(e.body.as_deref()),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn entries(
    conn: &Connection,
    report: ProblemReportId,
) -> StorageResult<Vec<ReportEntry>> {
    let mut rows = conn
        .query(
            "SELECT at, actor, kind, body FROM problem_report_entries WHERE report_id = ?1 \
             ORDER BY seq",
            vec![blob(report.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let v = |i: usize| row.get_value(i).map_err(map_turso);
        out.push(ReportEntry {
            report_id: report,
            at: text_to_dt(col_text(&v(0)?)?)?,
            actor: opt_uuid(&v(1)?)?.map(UserId::from_uuid),
            kind: col_text(&v(2)?)?.parse().map_err(backend_msg)?,
            body: col_text_opt(&v(3)?)?,
        });
    }
    Ok(out)
}
