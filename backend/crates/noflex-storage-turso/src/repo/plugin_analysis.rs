// SPDX-License-Identifier: AGPL-3.0-only

use noflex_storage::{
    StorageError, StorageResult,
    canonical::media_source_fingerprint,
    plugin_analysis::{AnalysisJob, AnalysisJobId, AnalysisState},
};
use time::{Duration, OffsetDateTime};
use turso::{Connection, Row};
use uuid::Uuid;

use crate::{
    convert::{dt_to_text, text_to_dt, uuid_to_blob},
    error::{backend, map_turso},
};

const MAX_JOBS: i64 = 4096;
const MAX_USER_JOBS: i64 = 128;
const MAX_SERVICE_JOBS: i64 = 512;
const MAX_JOB_BYTES: usize = 96 * 1024;
const PRUNE_BATCH: i64 = 256;

/// Read a job by its host-issued id; the caller still has to authorize it.
pub(crate) async fn get(
    conn: &Connection,
    id: AnalysisJobId,
) -> StorageResult<Option<AnalysisJob>> {
    Ok(load(conn, id, &dt_to_text(OffsetDateTime::now_utc())?)
        .await?
        .map(|(job, _)| job))
}

/// Read the next due job or freshness check, without consuming its checkpoint.
pub(crate) async fn next(conn: &Connection) -> StorageResult<Option<AnalysisJob>> {
    let mut rows = conn
        .query(
            "SELECT state_json FROM plugin_analysis_jobs \
             WHERE due_at <= ?1 AND expires_at > ?1 ORDER BY due_at, id LIMIT 1",
            [dt_to_text(OffsetDateTime::now_utc())?],
        )
        .await
        .map_err(map_turso)?;
    rows.next()
        .await
        .map_err(map_turso)?
        .map(decode)
        .transpose()
}

/// Remove one expiry-ordered batch in the serial lane.
pub(crate) async fn prune(conn: &Connection, now: OffsetDateTime) -> StorageResult<u64> {
    conn.execute(
        "DELETE FROM plugin_analysis_jobs WHERE id IN (SELECT id FROM plugin_analysis_jobs \
         WHERE expires_at <= ?1 ORDER BY expires_at, id LIMIT ?2)",
        (dt_to_text(now)?, PRUNE_BATCH),
    )
    .await
    .map_err(map_turso)
}

async fn load(
    conn: &Connection,
    id: AnalysisJobId,
    now: &str,
) -> StorageResult<Option<(AnalysisJob, String)>> {
    let mut rows = conn.query(
        "SELECT state_json, expires_at FROM plugin_analysis_jobs WHERE id = ?1 AND expires_at > ?2",
        (uuid_to_blob(id.0), now),
    ).await.map_err(map_turso)?;
    rows.next()
        .await
        .map_err(map_turso)?
        .map(|row| {
            let expires = row.get(1).map_err(map_turso)?;
            Ok((decode(row)?, expires))
        })
        .transpose()
}

/// Update only the named job version. Uses the serial lane for the source,
/// association, user access, and quota checks.
pub(crate) async fn put(
    conn: &Connection,
    job: &AnalysisJob,
    expected: Option<Uuid>,
    verify_scan: bool,
) -> StorageResult<bool> {
    let now = OffsetDateTime::now_utc();
    let cutoff = dt_to_text(now)?;
    let previous = load(conn, job.id, &cutoff).await?;
    if previous.as_ref().map(|(job, _)| job.revision) != expected {
        return Ok(false);
    }
    if let Some((old, _)) = &previous {
        if old.target != job.target
            || old.owner != job.owner
            || old.provider != job.provider
            || old.contract != job.contract
            || old.version != job.version
        {
            return Ok(false);
        }
        if !verify_scan
            && (old.input != job.input
                || (old.state != job.state
                    && !matches!(
                        (&old.state, &job.state),
                        (AnalysisState::Queued { .. }, AnalysisState::Cancelled)
                    )))
        {
            return Ok(false);
        }
    }
    if (verify_scan || expected.is_none()) && !current(conn, job).await? {
        return Ok(false);
    }
    let expires = match &previous {
        // A provider that is unavailable must not keep a job alive forever.
        Some((old, expires)) if old.input == job.input && old.state == job.state => expires.clone(),
        _ => dt_to_text(
            now + match job.state {
                AnalysisState::Queued { .. } => Duration::days(7),
                AnalysisState::Complete(_) => Duration::days(30),
                AnalysisState::Failed => Duration::days(7),
                AnalysisState::Cancelled => Duration::days(1),
            },
        )?,
    };
    let json = serde_json::to_string(job).map_err(backend)?;
    if json.len() > MAX_JOB_BYTES {
        return Err(StorageError::InvalidInput(
            "analysis job is too large".into(),
        ));
    }
    let id = uuid_to_blob(job.id.0);
    let revision = uuid_to_blob(job.revision);
    let due = (!matches!(job.state, AnalysisState::Cancelled))
        .then(|| dt_to_text(job.due_at))
        .transpose()?;
    let changed = if let Some(expected) = expected {
        conn.execute(
            "UPDATE plugin_analysis_jobs SET revision = ?2, due_at = ?3, state_json = ?4, expires_at = ?5 \
             WHERE id = ?1 AND revision = ?6",
            (id, revision, due, json, expires, uuid_to_blob(expected)),
        )
        .await
    } else {
        prune(conn, now).await?;
        conn.execute("DELETE FROM plugin_analysis_jobs WHERE id = ?1 AND expires_at <= ?2",
            (id.as_slice(), cutoff)).await.map_err(map_turso)?;
        let user = job.owner.user.map(|id| uuid_to_blob(id.into_uuid()));
        let user_limit = if user.is_some() { MAX_USER_JOBS } else { MAX_SERVICE_JOBS };
        let mut rows = conn.query(
            "SELECT EXISTS(SELECT 1 FROM plugin_analysis_jobs LIMIT 1 OFFSET ?1) \
             OR EXISTS(SELECT 1 FROM plugin_analysis_jobs WHERE user_id IS ?2 LIMIT 1 OFFSET ?3)",
            (MAX_JOBS - 1, user.clone(), user_limit - 1),
        ).await.map_err(map_turso)?;
        let full = rows.next().await.map_err(map_turso)?.map(|r| r.get::<i64>(0)).transpose().map_err(map_turso)?;
        if full != Some(0) {
            return Err(StorageError::Constraint("analysis job capacity reached".into()));
        }
        conn.execute(
            "INSERT INTO plugin_analysis_jobs \
             (id, revision, due_at, expires_at, state_json, user_id, work_id, edition_id, file_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) ON CONFLICT (id) DO NOTHING",
            turso::params![
                id,
                revision,
                due,
                expires,
                json,
                user,
                uuid_to_blob(job.target.work.into_uuid()),
                uuid_to_blob(job.target.edition.into_uuid()),
                uuid_to_blob(job.target.file.into_uuid()),
            ],
        )
        .await
    }
    .map_err(map_turso)?;
    Ok(changed == 1)
}

async fn current(conn: &Connection, job: &AnalysisJob) -> StorageResult<bool> {
    let visibility = job
        .owner
        .user
        .map(|_| super::restrictions::accessible_work_predicate("w", 5));
    let mut sql = String::from(
        "SELECT m.path, m.size_bytes, m.mtime FROM media_files m \
         JOIN editions e ON e.id = m.edition_id JOIN works w ON w.id = e.work_id \
         JOIN libraries l ON l.id = w.library_id \
         WHERE m.id = ?1 AND e.id = ?2 AND w.id = ?3 AND l.id = ?4 \
           AND l.kind <> 'photos' AND w.kind <> 'photo' \
           AND NOT EXISTS (SELECT 1 FROM photo_libraries pl WHERE pl.library_id = l.id) \
           AND NOT EXISTS (SELECT 1 FROM photo_assets pa WHERE pa.work_id = w.id)",
    );
    let mut args: Vec<turso::Value> = vec![
        uuid_to_blob(job.target.file.into_uuid()).into(),
        uuid_to_blob(job.target.edition.into_uuid()).into(),
        uuid_to_blob(job.target.work.into_uuid()).into(),
        uuid_to_blob(job.input.library.into_uuid()).into(),
    ];
    if let Some((visibility, user)) = visibility.zip(job.owner.user) {
        sql.push_str(" AND (");
        sql.push_str(&visibility);
        sql.push(')');
        args.push(uuid_to_blob(user.into_uuid()).into());
    }
    let mut rows = conn.query(&sql, args).await.map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(false);
    };
    let path: String = row.get(0).map_err(map_turso)?;
    let size: i64 = row.get(1).map_err(map_turso)?;
    let mtime: String = row.get(2).map_err(map_turso)?;
    let Ok(size) = u64::try_from(size) else {
        return Ok(false);
    };
    Ok(media_source_fingerprint(&path, size, text_to_dt(&mtime)?) == job.input.scan)
}

fn decode(row: Row) -> StorageResult<AnalysisJob> {
    serde_json::from_str(&row.get::<String>(0).map_err(map_turso)?).map_err(backend)
}
